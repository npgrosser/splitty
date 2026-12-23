//! Draft images stay on the desktop until explicit submission. The source's
//! existing paste store supplies the paths that go into the terminal.
use super::*;
use crate::terminal::PastedFile;
use crate::workspace::file_transfer::StoreTarget;
use gpui_kit::PathPromptOptions;
use image::{ImageFormat, ImageReader, Limits};
use std::io::{Cursor, Read};

pub(super) const MAX_COUNT: usize = 4;
const MAX_BYTES: usize = 10 * 1024 * 1024;
const TOO_LARGE: &str = "Use up to 4 images, 10 MiB total.";
const INVALID: &str = "Choose a valid PNG, JPEG or WebP image up to 8192 × 8192.";
const UNAVAILABLE: &str = "Could not read the selected image.";

#[derive(Clone)]
pub(super) struct Preview {
    pub key: String,
    pub image: Arc<gpui_kit::RenderImage>,
    pub width: u32,
    pub height: u32,
}

pub(super) struct Photo {
    pub preview: Preview,
    bytes: Vec<u8>,
    extension: &'static str,
}

struct Sent {
    address: Address,
    attempt: String,
    entry: Option<String>,
    suffix: String,
    previews: Vec<Preview>,
}

#[derive(Default)]
pub(super) struct Media {
    drafts: HashMap<Address, Vec<Photo>>,
    sent: std::collections::VecDeque<Sent>,
    revision: u64,
    pub reading: bool,
    pub uploading: bool,
}

fn decode(file: PastedFile, available: usize) -> Result<Photo, &'static str> {
    let (mut bytes, clipboard) = match file {
        PastedFile::Image { bytes, extension } => (bytes, Some(extension)),
        PastedFile::Path(path) => {
            if !path.is_absolute() || !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Err(UNAVAILABLE);
            }
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .map_err(|_| UNAVAILABLE)?
                .take(available as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| UNAVAILABLE)?;
            (bytes, None)
        }
    };
    let mut reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| INVALID)?;
    // Only genuine clipboard bitmaps may use the larger input budget.
    // GPUI can supply Windows CF_DIB as BMP and macOS pasteboard data as TIFF.
    let (extension, convert) = match (reader.format(), clipboard) {
        (Some(ImageFormat::Bmp), Some("bmp")) | (Some(ImageFormat::Tiff), Some("tiff")) => {
            ("png", true)
        }
        (Some(ImageFormat::Png), _) => ("png", false),
        (Some(ImageFormat::Jpeg), _) => ("jpg", false),
        (Some(ImageFormat::WebP), _) => ("webp", false),
        _ => return Err(INVALID),
    };
    if bytes.len() > if convert { 48 * 1024 * 1024 } else { available } {
        return Err(TOO_LARGE);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(80 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| INVALID)?;
    if convert {
        bytes.clear();
        image
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .map_err(|_| INVALID)?;
        if bytes.len() > available {
            return Err(TOO_LARGE);
        }
        bytes.shrink_to_fit();
    }
    let mut rgba = image
        .thumbnail(image.width().min(720), image.height().min(480))
        .to_rgba8();
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Photo {
        preview: Preview {
            key: Uuid::new_v4().to_string(),
            width: rgba.width(),
            height: rgba.height(),
            image: Arc::new(gpui_kit::RenderImage::new(vec![image::Frame::new(rgba)])),
        },
        bytes,
        extension,
    })
}

pub(super) fn with_paths(text: &str, paths: &[String]) -> String {
    if paths.is_empty() {
        return text.to_owned();
    }
    let separator = if text.is_empty() { "" } else { "\n\n" };
    format!(
        "{text}{separator}Attached images on this host\n{}",
        paths.join("\n")
    )
}

impl Media {
    pub fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn busy(&self) -> bool {
        self.reading || self.uploading
    }

    /// Pictures of a message that did not get through, before newer ones.
    pub fn restore(&mut self, address: &Address, photos: Vec<Photo>) {
        if !photos.is_empty() {
            let draft = self.drafts.entry(address.clone()).or_default();
            draft.splice(0..0, photos);
        }
    }

    pub fn submitted(&mut self, address: &Address, id: &str, paths: &[String]) -> Vec<Photo> {
        let photos = self.drafts.remove(address).unwrap_or_default();
        if !paths.is_empty() {
            // Retain thumbnails only. A path seen in message text is never
            // permission to load another file.
            let mut count = self.sent.iter().map(|s| s.previews.len()).sum::<usize>();
            while count + photos.len() > 12 {
                let Some(old) = self.sent.pop_front() else {
                    break;
                };
                count -= old.previews.len();
            }
            self.sent.push_back(Sent {
                address: address.clone(),
                attempt: id.to_owned(),
                entry: None,
                suffix: with_paths("", paths),
                previews: photos.iter().map(|p| p.preview.clone()).collect(),
            });
        }
        photos
    }

    /// The history shows the message `id` as `entry` from now on.
    pub fn recorded(&mut self, id: &str, entry: &str) {
        for sent in self.sent.iter_mut().filter(|s| s.attempt == id) {
            sent.entry = Some(entry.to_owned());
        }
    }

    pub fn rename(&mut self, old: &Address, new: &Address) {
        if let Some(photos) = self.drafts.remove(old) {
            self.drafts.entry(new.clone()).or_default().extend(photos);
        }
        for sent in self.sent.iter_mut().filter(|s| s.address == *old) {
            sent.address = new.clone();
        }
    }

    pub fn message<'a>(&'a self, e: &'a Entry) -> (&'a str, &'a [Preview]) {
        let Some(sent) = self.sent.iter().rev().find(|sent| {
            e.is_user_input()
                && e.session == sent.address
                && (sent.attempt == e.id || sent.entry.as_ref() == Some(&e.id))
        }) else {
            return (&e.text, &[]);
        };
        let text = e
            .text
            .strip_suffix(&sent.suffix)
            .unwrap_or(&e.text)
            .trim_end();
        (text, &sent.previews)
    }
}

impl Panel {
    pub(super) fn follow_draft_resize(&self) {
        if !self.prompts && !self.searching && at_chat_end(&self.scroll) {
            self.scroll.scroll_to_bottom();
        }
    }

    pub(super) fn draft_images(&self) -> &[Photo] {
        self.draft_for
            .as_ref()
            .and_then(|a| self.media.drafts.get(a))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(super) fn remove_image(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.media.busy() {
            return;
        }
        self.follow_draft_resize();
        self.large_images.remove(key);
        if let Some(photos) = self
            .draft_for
            .as_ref()
            .and_then(|a| self.media.drafts.get_mut(a))
        {
            photos.retain(|p| p.preview.key != key);
            self.media.changed();
            self.problem = None;
            cx.notify();
        }
    }

    pub(super) fn pick_images(&mut self, cx: &mut Context<Self>) {
        let Some(addr) = self.draft_for.clone() else {
            return;
        };
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach images".into()),
        });
        cx.spawn(async move |panel, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = panel.update(cx, |panel, cx| {
                    if panel.draft_for.as_ref() == Some(&addr) {
                        panel.stage_images(paths.into_iter().map(PastedFile::Path).collect(), cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn stage_images(&mut self, files: Vec<PastedFile>, cx: &mut Context<Self>) {
        let Some(addr) = self.draft_for.clone() else {
            return;
        };
        if files.is_empty() || self.media.busy() || self.stage() != Stage::Chat {
            return;
        }
        let current = self.draft_images();
        if current.len() + files.len() > MAX_COUNT {
            self.problem = Some(TOO_LARGE.into());
            return cx.notify();
        }
        if self.media.drafts.values().map(Vec::len).sum::<usize>() + files.len() > 12 {
            self.problem = Some("Remove images from other drafts in this pane first.".into());
            return cx.notify();
        }
        let total: usize = self
            .media
            .drafts
            .values()
            .flatten()
            .map(|p| p.bytes.len())
            .sum();
        // A returned message can have added more than one draft may have.
        let mut available =
            MAX_BYTES.saturating_sub(current.iter().map(|p| p.bytes.len()).sum::<usize>());
        available = available.min((3 * MAX_BYTES).saturating_sub(total));
        self.media.reading = true;
        self.problem = None;
        cx.notify();
        let read = cx.background_spawn(async move {
            let mut photos = Vec::new();
            for file in files {
                let photo = decode(file, available)?;
                available -= photo.bytes.len();
                photos.push(photo);
            }
            Ok::<_, &'static str>(photos)
        });
        cx.spawn(async move |panel, cx| {
            let result = read.await;
            let _ = panel.update(cx, |this, cx| {
                this.media.reading = false;
                if this.draft_for.as_ref() == Some(&addr) {
                    match result {
                        Ok(photos) => {
                            this.follow_draft_resize();
                            this.media.drafts.entry(addr).or_default().extend(photos);
                            this.media.changed();
                        }
                        Err(error) => this.problem = Some(error.into()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn store_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let files = self
            .draft_images()
            .iter()
            .map(|photo| PastedFile::Image {
                extension: photo.extension,
                bytes: photo.bytes.clone(),
            })
            .collect::<Vec<_>>();
        let count = files.len();
        let (reply, result) = tokio::sync::oneshot::channel();
        let route = self.route.clone();
        let revision = self.media.revision;
        let place = self.draft_for.clone();
        self.media.uploading = true;
        self.problem = None;
        owner.update(cx, |workspace, cx| {
            workspace.store_pasted_files(
                route.source_token(),
                files,
                StoreTarget::Agent { route, reply },
                cx,
            )
        });
        cx.notify();
        cx.spawn_in(window, async move |panel, cx| {
            let paths = result.await.ok();
            let _ = panel.update_in(cx, |this, window, cx| {
                this.media.uploading = false;
                cx.notify();
                if this.draft_for != place
                    || this.media.revision != revision
                    || this.stage() != Stage::Chat
                {
                    this.problem = Some("Message not sent. The draft or session changed.".into());
                    return;
                }
                if let Some(Err(detail)) = paths {
                    this.problem = Some(format!("Images not sent. {detail}").into());
                    return;
                }
                let Some(paths) = paths.and_then(Result::ok).filter(|v| {
                    v.len() == count
                        && v.iter()
                            .all(|p| p.starts_with('/') && !p.chars().any(char::is_control))
                }) else {
                    this.problem = Some("Images could not be stored. Message not sent.".into());
                    return;
                };
                this.submit(Some(paths), window, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, with_paths, Cursor, ImageFormat, PastedFile, MAX_BYTES};
    #[test]
    fn rejects_bad_images_and_constrains_selected_files() {
        let file = |bytes| PastedFile::Image {
            extension: "png",
            bytes,
        };
        assert!(decode(file(b"<svg/>".to_vec()), MAX_BYTES).is_err());
        assert!(decode(file(vec![0; 4]), 3).is_err());
        assert!(decode(PastedFile::Path("relative.png".into()), MAX_BYTES).is_err());
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(800, 200, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        // A clipboard label cannot grant a PNG the larger raw bitmap budget.
        assert!(decode(
            PastedFile::Image {
                extension: "bmp",
                bytes: png.get_ref().clone()
            },
            1,
        )
        .is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.png");
        std::fs::write(&path, png.into_inner()).unwrap();
        let photo = decode(PastedFile::Path(path), MAX_BYTES).unwrap();
        assert_eq!((photo.preview.width, photo.preview.height), (720, 180));
        assert_eq!(photo.extension, "png");
        let mut tiff = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(32, 24, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut tiff, ImageFormat::Tiff)
            .unwrap();
        let clipboard = || PastedFile::Image {
            extension: "tiff",
            bytes: tiff.get_ref().clone(),
        };
        let photo = decode(clipboard(), MAX_BYTES).unwrap();
        assert_eq!(photo.extension, "png");
        assert_eq!(image::guess_format(&photo.bytes).unwrap(), ImageFormat::Png);
        assert!(decode(clipboard(), photo.bytes.len() - 1).is_err());
        let path = dir.path().join("photo.tiff");
        std::fs::write(&path, tiff.into_inner()).unwrap();
        assert!(decode(PastedFile::Path(path), MAX_BYTES).is_err());
        assert_eq!(with_paths("Hello", &[]), "Hello");
    }
}
