//! Draft images stay on the desktop until explicit submission. The source's
//! existing paste store supplies the paths that go into the terminal.
use super::*;
use crate::terminal::PastedFile;
use crate::workspace::file_transfer::StoreTarget;
use gpui_kit::base::input::{InlineToken, InputContent};
use gpui_kit::PathPromptOptions;
use image::{ImageFormat, ImageReader, Limits};
use std::io::{Cursor, Read};

pub(super) const MAX_COUNT: usize = 4;
const MAX_BYTES: usize = 10 * 1024 * 1024;
pub(super) const TOO_LARGE: &str = "Use up to 4 images, 10 MiB total.";
const INVALID: &str = "Choose a valid PNG, JPEG or WebP image up to 8192 × 8192.";
const UNAVAILABLE: &str = "Could not read the selected image.";

#[derive(Clone)]
pub(super) struct Preview {
    pub key: String,
    pub image: Arc<gpui_kit::RenderImage>,
    pub width: u32,
    pub height: u32,
    /// Size of the picture itself, if known.
    pub full: Option<(u32, u32)>,
}

pub(super) struct Photo {
    pub preview: Preview,
    mark: Mark,
    bytes: Vec<u8>,
    extension: &'static str,
}

/// Whether the text of the draft names a picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mark {
    /// It goes in front of the text.
    #[default]
    None,
    Set,
    /// The user has deleted the mark and with it the picture. It is kept for
    /// undo and for a mark that is cut and pasted.
    Deleted,
    /// Deleted and no longer kept. Its number stays taken, because undo and the
    /// clipboard can still name it.
    Lost,
}

impl Photo {
    /// Whether it goes with the message.
    fn goes(&self) -> bool {
        matches!(self.mark, Mark::None | Mark::Set)
    }
}

struct Sent {
    address: Address,
    attempt: String,
    entry: Option<String>,
    /// Pictures without a place in the text, as the message lists them.
    suffix: String,
    paths: Vec<String>,
    previews: Vec<Preview>,
}

#[derive(Default)]
pub(super) struct Media {
    drafts: HashMap<Address, Vec<Photo>>,
    sent: std::collections::VecDeque<Sent>,
    pub reading: bool,
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(80 * 1024 * 1024);
    limits
}

fn textured(mut rgba: image::RgbaImage) -> Arc<gpui_kit::RenderImage> {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(gpui_kit::RenderImage::new(vec![image::Frame::new(rgba)]))
}

/// A whole picture from the draft or from the agent's host.
pub(super) fn full(bytes: &[u8]) -> Option<Arc<gpui_kit::RenderImage>> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
    ) {
        return None;
    }
    reader.limits(limits());
    Some(textured(reader.decode().ok()?.to_rgba8()))
}

/// A screenshot in small, for a question about it. No larger than this: what
/// draws it would leave out lines of a much larger one.
pub(in crate::workspace) fn reduced(
    png: &[u8],
    (width, height): (u32, u32),
) -> Option<Arc<gpui_kit::RenderImage>> {
    let image = image::load_from_memory_with_format(png, ImageFormat::Png).ok()?;
    let small = image.thumbnail(image.width().min(width), image.height().min(height));
    Some(textured(small.to_rgba8()))
}

/// A picture that is no draft: a message has it from the beginning.
pub(super) fn photo(png: Vec<u8>) -> Result<Photo, &'static str> {
    let (bytes, extension) = (png, "png");
    decode(PastedFile::Image { bytes, extension }, MAX_BYTES)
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
    reader.limits(limits());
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
    let small = image.thumbnail(image.width().min(720), image.height().min(480));
    Ok(Photo {
        mark: Mark::None,
        preview: Preview {
            key: Uuid::new_v4().to_string(),
            width: small.width(),
            height: small.height(),
            full: Some((image.width(), image.height())),
            image: textured(small.to_rgba8()),
        },
        bytes,
        extension,
    })
}

/// Stands for a picture of the draft in its text. The CLIs use the same mark.
pub(super) fn mark(number: usize) -> String {
    format!("[Image #{number}]")
}

/// The mark as one unit of the text field, which cannot lose a part of it. The
/// ID is the number: the pictures can change places.
fn token(number: usize) -> InlineToken {
    InlineToken::new(number.to_string(), mark(number)).with_label(format!("Image #{number}"))
}

/// A draft of `count` pictures for the text field.
pub(super) fn content(text: &str, count: usize) -> InputContent {
    let mut content = InputContent::new(text.to_owned());
    let mut at = 0;
    for piece in pieces(text, count) {
        let end = at
            + match piece {
                Piece::Text(text) => text.len(),
                Piece::Image(i) => mark(i + 1).len(),
            };
        if let Piece::Image(i) = piece {
            // Beside a combining sign a mark stays plain text.
            if let Ok(marked) = content.clone().with_token(at..end, token(i + 1)) {
                content = marked;
            }
        }
        at = end;
    }
    content
}

/// A piece of a text, or the index of the picture marked there.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Piece<'a> {
    Text(&'a str),
    Image(usize),
}

/// The numbers a CLI gave to `count` pictures of a message. It counts through
/// the whole conversation. Empty if the text does not name each of them once.
pub(super) fn numbers(text: &str, count: usize) -> Vec<u32> {
    let mut numbers = text
        .split("[Image #")
        .skip(1)
        .filter_map(|rest| rest.split_once(']')?.0.parse().ok())
        .collect::<Vec<u32>>();
    numbers.sort_unstable();
    numbers.dedup();
    if numbers.len() != count {
        numbers.clear();
    }
    numbers
}

/// Take a text apart at the marks of its `count` pictures.
pub(super) fn pieces(text: &str, count: usize) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let (mut start, mut from) = (0, 0);
    while let Some(at) = text[from..].find("[Image #").map(|at| from + at) {
        from = at + 1;
        let Some(i) = (0..count).find(|i| text[at..].starts_with(&mark(i + 1))) else {
            continue;
        };
        pieces.push(Piece::Text(&text[start..at]));
        pieces.push(Piece::Image(i));
        from = at + mark(i + 1).len();
        start = from;
    }
    pieces.push(Piece::Text(&text[start..]));
    pieces.retain(|p| *p != Piece::Text(""));
    pieces
}

/// Number the marks of `count` pictures anew. `None` takes a mark out.
pub(super) fn renumber(text: &str, count: usize, new: impl Fn(usize) -> Option<usize>) -> String {
    let mut result = String::new();
    let mut taken = false;
    for piece in pieces(text, count) {
        match piece {
            Piece::Text(text) if taken => result.push_str(text.strip_prefix(' ').unwrap_or(text)),
            Piece::Text(text) => result.push_str(text),
            Piece::Image(i) => {
                let number = new(i + 1);
                taken = number.is_none();
                result.extend(number.map(mark));
                continue;
            }
        }
        taken = false;
    }
    result
}

/// The pictures in the order in which a CLI receives and numbers them: those
/// without a mark, then the others as the text names them.
fn order(text: &str, count: usize) -> Vec<usize> {
    let mut placed = Vec::new();
    for piece in pieces(text, count) {
        if let Piece::Image(i) = piece {
            if !placed.contains(&i) {
                placed.push(i);
            }
        }
    }
    let mut order = (0..count)
        .filter(|i| !placed.contains(i))
        .collect::<Vec<_>>();
    order.append(&mut placed);
    order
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

pub(super) fn unplaced(text: &str, paths: &[String]) -> Vec<String> {
    let pieces = pieces(text, paths.len());
    let paths = paths.iter().enumerate();
    paths
        .filter(|(i, _)| !pieces.contains(&Piece::Image(*i)))
        .map(|(_, path)| path.clone())
        .collect()
}

impl Media {
    pub fn busy(&self) -> bool {
        self.reading
    }

    /// Pictures of a message that did not get through, before newer ones.
    pub fn restore(&mut self, address: &Address, photos: Vec<Photo>) {
        if !photos.is_empty() {
            let draft = self.drafts.entry(address.clone()).or_default();
            draft.splice(0..0, photos);
        }
    }

    pub fn has_drafts(&self) -> bool {
        let mut photos = self.drafts.values().flatten();
        photos.any(|p| p.goes())
    }

    /// Deleted pictures wait for undo only within the room of one draft.
    fn limit_deleted(&mut self, address: &Address) {
        let photos = self.drafts.get_mut(address).into_iter().flatten();
        let deleted = photos.filter(|p| p.mark == Mark::Deleted);
        let (mut count, mut bytes) = (0, 0);
        // The oldest go first.
        for photo in deleted.collect::<Vec<_>>().into_iter().rev() {
            count += 1;
            bytes += photo.bytes.len();
            if count > MAX_COUNT || bytes > MAX_BYTES {
                photo.mark = Mark::Lost;
                photo.bytes = Vec::new();
                photo.preview.image = textured(image::RgbaImage::new(1, 1));
            }
        }
    }

    /// Forget the deleted pictures of a draft. Returns its `text` with new
    /// numbers. Until then a number stays with its picture. The text has to be
    /// set anew then, so that undo cannot bring an old number back.
    pub fn settle(&mut self, address: &Address, text: &str) -> String {
        let Some(photos) = self.drafts.get_mut(address) else {
            return text.to_owned();
        };
        let mut left = 0;
        let numbers = photos.iter().map(|photo| {
            let stays = photo.goes();
            left += usize::from(stays);
            stays.then_some(left)
        });
        let numbers = numbers.collect::<Vec<_>>();
        photos.retain(|photo| photo.goes());
        renumber(text, numbers.len(), |n| numbers[n - 1])
    }

    /// The draft reads `text` now. Only what the user has `edited` deletes a
    /// picture, not a text that Splitty puts there.
    pub fn marked(&mut self, address: &Address, text: &str, edited: bool) {
        let Some(photos) = self.drafts.get_mut(address) else {
            return;
        };
        let pieces = pieces(text, photos.len());
        for (i, photo) in photos.iter_mut().enumerate() {
            photo.mark = match photo.mark {
                Mark::Lost => Mark::Lost,
                Mark::Deleted if !edited => Mark::Deleted,
                _ if pieces.contains(&Piece::Image(i)) => Mark::Set,
                Mark::Deleted => Mark::Deleted,
                Mark::Set if edited => Mark::Deleted,
                Mark::Set | Mark::None => Mark::None,
            };
        }
    }

    pub fn count(&self, address: &Address) -> usize {
        self.drafts.get(address).map_or(0, Vec::len)
    }

    /// The pictures of the draft go with the message `id`.
    pub fn submitted(&mut self, address: &Address, id: &str) -> Vec<Photo> {
        let photos = self.drafts.remove(address).unwrap_or_default();
        self.goes(address, id, &photos);
        photos
    }

    /// These pictures go with the message `id`.
    pub fn goes(&mut self, address: &Address, id: &str, photos: &[Photo]) {
        if !photos.is_empty() {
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
                suffix: String::new(),
                paths: Vec::new(),
                previews: photos.iter().map(|p| p.preview.clone()).collect(),
            });
        }
    }

    /// The pictures of the message `id` have these paths on its host.
    pub fn stored(&mut self, id: &str, text: &str, paths: &[String]) {
        for sent in self.sent.iter_mut().filter(|s| s.attempt == id) {
            sent.suffix = with_paths("", &unplaced(text, paths));
            sent.paths = paths.to_vec();
        }
    }

    /// The history shows the message `id` as `entry` from now on.
    pub fn recorded(&mut self, id: &str, entry: &str) {
        for sent in self.sent.iter_mut().filter(|s| s.attempt == id) {
            sent.entry = Some(entry.to_owned());
        }
    }

    /// The pictures of a draft go along to another conversation.
    pub fn carry(&mut self, old: &Address, new: &Address) {
        if let Some(photos) = self.drafts.remove(old) {
            self.drafts.entry(new.clone()).or_default().extend(photos);
        }
    }

    /// The new conversation, whose messages have pictures, has got its name.
    pub fn rename(&mut self, old: &Address, new: &Address) {
        for sent in self.sent.iter_mut().filter(|s| s.address == *old) {
            sent.address = new.clone();
        }
    }

    pub fn message<'a>(&'a self, e: &'a Entry) -> (std::borrow::Cow<'a, str>, &'a [Preview]) {
        let Some(sent) = self.sent.iter().rev().find(|sent| {
            e.is_user_input()
                && e.session == sent.address
                && (sent.attempt == e.id || sent.entry.as_ref() == Some(&e.id))
        }) else {
            return (e.text.as_str().into(), &[]);
        };
        let text = e
            .text
            .strip_suffix(&sent.suffix)
            .unwrap_or(&e.text)
            .trim_end();
        // Where the CLI takes no attachment, the path stands in the text.
        let mut text = std::borrow::Cow::from(text);
        for (i, path) in sent.paths.iter().enumerate() {
            if text.contains(path) {
                text = text.replace(path, &mark(i + 1)).into();
            }
        }
        (text, &sent.previews)
    }
}

impl Panel {
    pub(super) fn follow_draft_resize(&self) {
        if !self.prompts && !self.searching && at_chat_end(&self.scroll) {
            self.scroll.scroll_to_bottom();
        }
    }

    pub(super) fn too_many_images(&self) -> bool {
        let images = self.draft_images();
        let bytes = images.iter().map(|(_, p)| p.bytes.len()).sum::<usize>();
        images.len() > MAX_COUNT || bytes > MAX_BYTES
    }

    /// The pictures that go with the draft, each with its number.
    pub(super) fn draft_images(&self) -> Vec<(usize, &Photo)> {
        let photos = self
            .draft_for
            .as_ref()
            .and_then(|a| self.media.drafts.get(a));
        let photos = photos.into_iter().flatten().enumerate();
        photos
            .filter(|(_, p)| p.goes())
            .map(|(i, p)| (i + 1, p))
            .collect()
    }

    pub(super) fn draft_file(&self, key: &str) -> Option<Vec<u8>> {
        let photos = self.draft_images();
        let (_, photo) = photos.iter().find(|(_, p)| p.preview.key == key)?;
        Some(photo.bytes.clone())
    }

    pub(super) fn remove_image(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.media.busy() {
            return;
        }
        self.follow_draft_resize();
        let Some(photos) = self
            .draft_for
            .as_ref()
            .and_then(|a| self.media.drafts.get_mut(a))
        else {
            return;
        };
        let count = photos.len();
        if let Some(gone) = photos.iter().position(|p| p.preview.key == key) {
            photos[gone].mark = Mark::Deleted;
            let text = self.draft.read(cx).value();
            let next = renumber(&text, count, |n| (n != gone + 1).then_some(n));
            if next != *text {
                self.set_draft(next.into(), window, cx);
            }
        }
        self.problem = None;
        cx.notify();
    }

    pub(super) fn pick_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(addr) = self.draft_for.clone() else {
            return;
        };
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach images".into()),
        });
        cx.spawn_in(window, async move |panel, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = panel.update_in(cx, |panel, window, cx| {
                    if panel.draft_for.as_ref() == Some(&addr) {
                        let files = paths.into_iter().map(PastedFile::Path).collect();
                        panel.stage_images(files, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn stage_images(
        &mut self,
        files: Vec<PastedFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(addr) = self.draft_for.clone() else {
            return;
        };
        if files.is_empty() || self.media.busy() || self.stage() != Stage::Chat {
            return;
        }
        self.media.limit_deleted(&addr);
        let current = self.draft_images();
        if current.len() + files.len() > MAX_COUNT {
            self.problem = Some(TOO_LARGE.into());
            return cx.notify();
        }
        let all = self.media.drafts.values().flatten();
        let all = all.filter(|p| p.goes());
        let (count, total) = all.fold((0, 0), |(n, sum), p| (n + 1, sum + p.bytes.len()));
        if count + files.len() > 12 {
            self.problem = Some("Remove images from other drafts in this pane first.".into());
            return cx.notify();
        }
        // A returned message can have added more than one draft may have.
        let mut available =
            MAX_BYTES.saturating_sub(current.iter().map(|(_, p)| p.bytes.len()).sum::<usize>());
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
        cx.spawn_in(window, async move |panel, cx| {
            let result = read.await;
            let _ = panel.update_in(cx, |this, window, cx| {
                this.media.reading = false;
                if this.draft_for.as_ref() == Some(&addr) {
                    match result {
                        Ok(photos) => {
                            this.follow_draft_resize();
                            let first = this.media.count(&addr) + 1;
                            let numbers = first..first + photos.len();
                            this.media.drafts.entry(addr).or_default().extend(photos);
                            this.draft.update(cx, |draft, cx| {
                                for n in numbers {
                                    let at = draft.cursor();
                                    let token = token(n);
                                    let placed =
                                        draft.replace_range_with_token(at..at, token, window, cx);
                                    if placed.is_err() {
                                        draft.insert(mark(n), window, cx);
                                    }
                                    draft.insert(" ", window, cx);
                                }
                            });
                        }
                        Err(error) => this.problem = Some(error.into()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Number the pictures as the CLI will, without the deleted ones.
    pub(super) fn arrange_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.draft_for.clone() else {
            return;
        };
        let held = self.media.count(&place);
        let text = self.draft.read(cx).value();
        let text = self.media.settle(&place, &text);
        let count = self.media.count(&place);
        let order = order(&text, count);
        if held == count && order.is_sorted() {
            return;
        }
        let number = |n| order.iter().position(|i| i + 1 == n).map(|at| at + 1);
        let text = renumber(&text, count, number);
        if let Some(photos) = self.media.drafts.get_mut(&place) {
            let mut old = std::mem::take(photos)
                .into_iter()
                .map(Some)
                .collect::<Vec<_>>();
            photos.extend(order.iter().filter_map(|i| old[*i].take()));
        }
        self.set_draft(text.into(), window, cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn draft_numbers(&self) -> Vec<usize> {
        self.draft_images().iter().map(|(n, _)| *n).collect()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn draft_keys(&self) -> Vec<String> {
        let photos = self.draft_images().into_iter();
        photos.map(|(_, p)| p.preview.key.clone()).collect()
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(in crate::workspace) fn arrange_fixture(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.arrange_images(window, cx);
    }

    /// Bring the pictures of a message to the agent's host. The answer has
    /// their paths there, in the same order.
    pub(super) fn store_images(
        &self,
        photos: &[Photo],
        cx: &mut Context<Self>,
    ) -> impl std::future::Future<Output = Result<Vec<String>, SharedString>> + 'static {
        let (files, count) = (files(photos), photos.len());
        let (reply, result) = tokio::sync::oneshot::channel();
        let route = self.route.clone();
        if let Some(owner) = self.owner.upgrade().filter(|_| count > 0) {
            owner.update(cx, |workspace, cx| {
                workspace.store_pasted_files(
                    route.source_token(),
                    files,
                    StoreTarget::Agent { route, reply },
                    cx,
                )
            });
        }
        stored(count, result)
    }
}

pub(super) fn files(photos: &[Photo]) -> Vec<PastedFile> {
    let files = photos.iter().map(|photo| PastedFile::Image {
        extension: photo.extension,
        bytes: photo.bytes.clone(),
    });
    files.collect()
}

/// The paths of so many pictures on the agent's host.
pub(super) async fn stored(
    count: usize,
    result: tokio::sync::oneshot::Receiver<Result<Vec<String>, String>>,
) -> Result<Vec<String>, SharedString> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let paths = match result.await {
        Ok(Err(detail)) => return Err(format!("Images not sent. {detail}").into()),
        Ok(Ok(paths)) => paths,
        Err(_) => Vec::new(),
    };
    let usable = |path: &String| path.starts_with('/') && !path.chars().any(char::is_control);
    if paths.len() != count || !paths.iter().all(usable) {
        return Err("Images could not be stored. Message not sent.".into());
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::{
        decode, numbers, order, pieces, renumber, unplaced, with_paths, Cursor, ImageFormat,
        PastedFile, Piece, MAX_BYTES,
    };

    #[test]
    fn marks_give_pictures_their_place() {
        let text = "a [Image #2] b [Image #1][Image #3] [Image #2]";
        let (one, two) = (Piece::Image(0), Piece::Image(1));
        assert_eq!(
            pieces(text, 2),
            [
                Piece::Text("a "),
                two,
                Piece::Text(" b "),
                one,
                Piece::Text("[Image #3] "),
                Piece::Image(1)
            ]
        );
        assert_eq!(pieces("[Image #1]", 0), [Piece::Text("[Image #1]")]);
        let draft = super::content(text, 2);
        assert_eq!(draft.text().as_ref(), text);
        let marks = draft.tokens().iter().map(|t| &text[t.range()]);
        let expected = ["[Image #2]", "[Image #1]", "[Image #2]"];
        assert_eq!(marks.collect::<Vec<_>>(), expected);
        let less = |n| (n != 1).then(|| n - 1);
        assert_eq!(
            renumber("x [Image #1] y [Image #2] z", 2, less),
            "x y [Image #1] z"
        );
        // Every mark of a picture goes with it.
        assert_eq!(
            renumber("A [Image #1] again [Image #1] B [Image #2]", 2, less),
            "A again B [Image #1]"
        );
        assert_eq!(order("[Image #3] and [Image #1] [Image #3]", 3), [1, 2, 0]);
        assert_eq!(numbers("compare [Image #2] to [Image #3]", 2), [2, 3]);
        assert_eq!(numbers("[Image #1] to [Image #3]", 1), [0; 0]);
        let shift = |n| Some(n + 2);
        assert_eq!(
            renumber("[Image #1] [Image #9]", 1, shift),
            "[Image #3] [Image #9]"
        );
        let paths = ["/a".to_owned(), "/b".to_owned()];
        assert_eq!(unplaced("see [Image #2]", &paths), ["/a"]);
    }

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
