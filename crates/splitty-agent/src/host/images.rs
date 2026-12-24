//! Native raster data and private Codex user clipboard attachments. Never resolve a path from transcript text.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader, Limits};
use rustix::fs::{open, Mode, OFlags};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Cursor, Read},
    os::unix::fs::MetadataExt,
};

const MAX_BYTES: usize = 8 * 1024 * 1024;
/// An SSH event holds 2 MiB, and Base64 adds a third.
const MAX_CARRIED: usize = 1_400_000;
/// Not worth the work of making it smaller.
const SMALL: usize = 64 * 1024;

fn source_bytes(source: &str) -> Option<Vec<u8>> {
    if let Some((
        "data:image/png;base64" | "data:image/jpeg;base64" | "data:image/webp;base64",
        data,
    )) = source.split_once(',')
    {
        if data.len() > MAX_BYTES.div_ceil(3) * 4 {
            return None;
        }
        return STANDARD.decode(data).ok().filter(|v| v.len() <= MAX_BYTES);
    }
    if !libagentctl::NativeImages::is_codex_clipboard_png(source) {
        return None;
    }
    let file = File::from(
        open(
            source,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .ok()?,
    );
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.nlink() != 1
        || meta.mode() & 0o077 != 0
        || meta.len() > MAX_BYTES as u64
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_BYTES).then_some(bytes)
}

/// What a panel keeps of the pictures on display.
#[derive(Default)]
pub(super) struct Shelf {
    /// The desktop takes files instead of pixels.
    pub files: bool,
    /// Entry, digest and file. A click then needs no look into the history.
    sources: Vec<(String, String, Arc<Vec<u8>>)>,
}

/// Files on a shelf in total.
const SHELF: usize = 24 * 1024 * 1024;

impl Shelf {
    /// The file behind a thumbnail, by its entry and key.
    pub fn find(&self, entry: &str, key: &str) -> Option<Arc<Vec<u8>>> {
        let digest = key.split('-').next()?;
        let mut sources = self.sources.iter();
        let found = sources.find(|(id, own, _)| id == entry && own == digest)?;
        Some(found.2.clone())
    }
}

/// The picture behind a thumbnail.
pub(super) fn full(
    items: Vec<(String, String, Option<u32>)>,
    entry: &str,
    key: &str,
    carrier: bool,
) -> Option<Picture> {
    let bytes = items
        .into_iter()
        .filter(|(id, ..)| id == entry)
        .filter_map(|(_, source, _)| source_bytes(&source))
        .find(|bytes| key.split('-').next() == Some(&*format!("{:x}", Sha256::digest(bytes))))?;
    fitting(&bytes, carrier)
}

/// The file as it is, or what travels faster and looks the same.
pub(super) fn fitting(bytes: &[u8], carrier: bool) -> Option<Picture> {
    let image = decode(bytes)?;
    if !carrier {
        return Some(Picture::new(bytes));
    }
    // A screenshot in PNG loses a third and more without any loss.
    let webp = (bytes.len() > SMALL).then(|| webp(&image)).flatten();
    let webp = webp.filter(|webp| webp.len() < bytes.len());
    let exact = webp.as_deref().unwrap_or(bytes);
    if exact.len() <= MAX_CARRIED {
        return Some(Picture::new(exact));
    }
    if let Some(whole) = jpeg(&image).filter(|whole| whole.len() <= MAX_CARRIED) {
        return Some(Picture::new(&whole));
    }
    [2560, 1920, 1280, 960].into_iter().find_map(|side| {
        let copy = image.thumbnail(side.min(image.width()), side.min(image.height()));
        let small = jpeg(&copy)?;
        (small.len() <= MAX_CARRIED).then(|| Picture::new(&small))
    })
}

fn webp(image: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut file = Cursor::new(Vec::new());
    let plain = match image.color().has_alpha() {
        true => image::DynamicImage::from(image.to_rgba8()),
        false => image::DynamicImage::from(image.to_rgb8()),
    };
    plain.write_to(&mut file, ImageFormat::WebP).ok()?;
    Some(file.into_inner())
}

/// Small text stays legible. JPEG has no transparency.
fn jpeg(image: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut file = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 86)
        .encode_image(&image.to_rgb8())
        .ok()?;
    Some(file)
}

fn decode(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
    ) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(80 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

fn thumbnail(
    entry: String,
    key: String,
    paste_number: Option<u32>,
    bytes: &[u8],
    bounds: (u32, u32),
    as_file: bool,
) -> Option<Thumbnail> {
    let image = decode(bytes)?;
    let small = image.thumbnail(bounds.0.min(image.width()), bounds.1.min(image.height()));
    let mut rgba = small.to_rgba8();
    let (mut pixels, mut file) = (String::new(), None);
    if as_file {
        let encoded = if rgba.pixels().all(|pixel| pixel.0[3] == 255) {
            jpeg(&small)?
        } else {
            let mut png = Cursor::new(Vec::new());
            rgba.write_to(&mut png, ImageFormat::Png).ok()?;
            png.into_inner()
        };
        file = Some(Picture::new(&encoded));
    } else {
        for pixel in rgba.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        pixels = STANDARD.encode(rgba.as_raw());
    }
    Some(Thumbnail {
        paste_number,
        entry,
        key,
        width: rgba.width(),
        height: rgba.height(),
        full: Some((image.width(), image.height())),
        pixels,
        file,
    })
}

pub(super) fn render(
    items: Vec<(String, String, Option<u32>)>,
    cached: &[Arc<Thumbnail>],
    carrier: bool,
    shelf: &mut Shelf,
) -> Vec<Arc<Thumbnail>> {
    // Eight full BGRA previews would exceed the bridge budget. Size each
    // batch to fit, so newer screenshots don't silently evict earlier ones.
    let bounds = match items.len() {
        0..=2 => (720, 480),
        3..=4 => (536, 358),
        5..=6 => (440, 294),
        _ => (384, 254),
    };
    // An SSH event has a 2 MiB limit including text and tools. Size
    // previews before encoding rather than losing all photos to reduction.
    let (bounds, mut budget) = if carrier && !shelf.files {
        ((bounds.0 / 2, bounds.1 / 2), 1024 * 1024)
    } else if carrier {
        (bounds, 1024 * 1024)
    } else {
        (bounds, 4 * 1024 * 1024)
    };
    let mut result = Vec::new();
    let (mut sources, mut room) = (Vec::new(), SHELF);
    let kind = if shelf.files { "f" } else { "" };
    for (entry, source, paste_number) in items.into_iter().rev().take(8) {
        let Some(bytes) = source_bytes(&source) else {
            continue;
        };
        let digest = format!("{:x}", Sha256::digest(&bytes));
        let key = format!("{digest}-{}{kind}", bounds.0);
        let id = entry.clone();
        let image = cached
            .iter()
            .find(|t| t.entry == entry && t.key == key && t.paste_number == paste_number)
            .cloned()
            .or_else(|| {
                thumbnail(entry, key, paste_number, &bytes, bounds, shelf.files).map(Arc::new)
            });
        if let Some(image) = image.filter(|t| t.weight() <= budget) {
            budget -= image.weight();
            result.push(image);
            if let Some(rest) = room.checked_sub(bytes.len()) {
                room = rest;
                sources.push((id, digest, Arc::new(bytes)));
            }
        }
    }
    shelf.sources = sources;
    result.reverse();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_typed_clipboard_names_in_the_owning_temp_dir_are_accepted() {
        let eligible = libagentctl::NativeImages::is_codex_clipboard_png;
        assert!(eligible("/tmp/codex-clipboard-abcdef.png"));
        for path in [
            "/tmp/../tmp/codex-clipboard-abcdef.png",
            "/tmp/codex-clipboard-abcdef.png/",
            "/tmp/codex-clipboard-abc.png",
            "/tmp/codex-clipboard-abcdef.jpg",
            "/private/var/folders/other/T/codex-clipboard-abcdef.png",
            "codex-clipboard-abcdef.png",
        ] {
            assert!(!eligible(path));
        }
        #[cfg(target_os = "macos")]
        {
            assert!(eligible("/private/tmp/codex-clipboard-abcdef.png"));
            assert!(!eligible("/private/tmp/../tmp/codex-clipboard-abcdef.png"));
            let path = std::env::temp_dir();
            let relative = path
                .strip_prefix("/private")
                .or_else(|_| path.strip_prefix("/"))
                .unwrap();
            if relative.starts_with("var/folders") {
                for base in ["/", "/private"] {
                    let file = std::path::Path::new(base)
                        .join(relative)
                        .join("codex-clipboard-abcdef.png");
                    assert!(eligible(file.to_str().unwrap()));
                }
            }
        }
    }

    #[test]
    fn only_native_bounded_rasters_can_reach_the_desktop() {
        for s in [
            "https://example.invalid/a.png",
            "[Image #1]",
            "/etc/passwd",
            "/tmp/codex-clipboard-../foo.png",
            "data:image/svg+xml;base64,AAAA",
            "data:image/png;base64,AAAA",
        ] {
            assert!(render(
                vec![("a".into(), s.into(), None)],
                &[],
                false,
                &mut Shelf::default()
            )
            .is_empty());
        }
        let mut bytes = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(800, 200, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        let data = format!(
            "data:image/png;base64,{}",
            STANDARD.encode(bytes.into_inner())
        );
        let t = render(
            vec![("prompt".into(), data.clone(), None)],
            &[],
            false,
            &mut Shelf::default(),
        );
        assert_eq!((t[0].width, t[0].height), (720, 180));
        assert_eq!(&t[0].bgra().unwrap()[..4], &[3, 2, 1, 255]);
        let named = vec![("prompt".into(), data.clone(), None)];
        let full = |entry: &str, key: &str| super::full(named.clone(), entry, key, false);
        let original = full("prompt", &t[0].key).unwrap().bytes().unwrap();
        assert_eq!(decode(&original).unwrap().width(), 800);
        assert!(full("other", &t[0].key).is_none());
        assert!(full("prompt", "0000-720").is_none());
        let batch = render(
            (0..8)
                .map(|i| (i.to_string(), data.clone(), None))
                .collect(),
            &t,
            false,
            &mut Shelf::default(),
        );
        let remote = render(
            (0..8)
                .map(|i| ("prompt".into(), data.clone(), Some(i)))
                .collect(),
            &t,
            true,
            &mut Shelf::default(),
        );
        assert_eq!(remote.len(), 8);
        assert_eq!(remote[7].paste_number, Some(7));
        assert!(remote.iter().map(|t| t.pixels.len()).sum::<usize>() <= 1024 * 1024);
        assert_eq!(batch.len(), 8);
        assert!(batch.iter().map(|t| t.pixels.len()).sum::<usize>() <= 4 * 1024 * 1024);
        let reused = render(
            vec![("prompt".into(), data, None)],
            &t,
            false,
            &mut Shelf::default(),
        );
        assert!(Arc::ptr_eq(&t[0], &reused[0]));
    }

    #[test]
    fn a_desktop_that_reads_files_gets_sharper_thumbnails_for_less() {
        // Lines of text are the usual content.
        let page = image::RgbImage::from_fn(1280, 820, |x, y| {
            let ink = y % 20 < 11 && (x * 7 + y * 3) % 13 < 6 && x % 400 < 320;
            image::Rgb(if ink { [210, 210, 215] } else { [20, 22, 28] })
        });
        let mut png = Cursor::new(Vec::new());
        page.write_to(&mut png, ImageFormat::Png).unwrap();
        let png = png.into_inner();
        let source = format!("data:image/png;base64,{}", STANDARD.encode(&png));
        let items = (0..8).map(|i| (i.to_string(), source.clone(), None));
        let items = items.collect::<Vec<_>>();
        let mut shelf = Shelf::default();
        let pixels = render(items.clone(), &[], true, &mut shelf);
        shelf.files = true;
        let files = render(items, &pixels, true, &mut shelf);
        assert_eq!((pixels.len(), files.len()), (8, 8));
        assert_eq!(files[0].width, 2 * pixels[0].width);
        let weight = |all: &[Arc<Thumbnail>]| all.iter().map(|t| t.weight()).sum::<usize>();
        assert!(weight(&files) < weight(&pixels), "{}", weight(&files));
        let shown = decode(&files[0].file().unwrap()).unwrap();
        assert_eq!(
            (shown.width(), shown.height()),
            (files[0].width, files[0].height)
        );
        assert!(files[0].bgra().is_none());

        // Nothing of it is lost on the way.
        let sent = fitting(&png, true).unwrap().bytes().unwrap();
        assert!(sent.len() <= png.len());
        assert_eq!(decode(&sent).unwrap().to_rgb8(), page);

        // The file behind it is at hand.
        assert_eq!(*shelf.find("3", &files[3].key).unwrap(), png);
        assert!(shelf.find("9", &files[3].key).is_none());
        assert!(shelf.find("3", "0000-384f").is_none());
    }

    #[test]
    fn a_picture_too_large_for_the_carrier_arrives_smaller() {
        // Noise does not compress.
        let mut seed = 1u32;
        let noise = image::RgbImage::from_fn(1500, 1000, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [a, b, c, _] = seed.to_be_bytes();
            image::Rgb([a, b, c])
        });
        let mut bytes = Cursor::new(Vec::new());
        noise.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let bytes = bytes.into_inner();
        assert!(bytes.len() > MAX_CARRIED);
        let key = format!("{:x}-720", Sha256::digest(&bytes));
        let source = format!("data:image/png;base64,{}", STANDARD.encode(&bytes));
        let items = vec![("e".to_owned(), source, None)];
        let near = full(items.clone(), "e", &key, false).unwrap();
        assert_eq!(near.bytes().unwrap(), bytes);
        let far = full(items, "e", &key, true).unwrap().bytes().unwrap();
        assert!(far.len() <= MAX_CARRIED);
        assert!(decode(&far).unwrap().width() >= 900);
    }
}
