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

/// The picture behind a thumbnail. The file stays as it is where it fits.
pub(super) fn full(
    items: Vec<(String, String, Option<u32>)>,
    entry: &str,
    key: &str,
    carrier: bool,
) -> Option<Picture> {
    let limit = if carrier { MAX_CARRIED } else { MAX_BYTES };
    let bytes = items
        .into_iter()
        .filter(|(id, ..)| id == entry)
        .filter_map(|(_, source, _)| source_bytes(&source))
        .find(|bytes| key.split('-').next() == Some(&*format!("{:x}", Sha256::digest(bytes))))?;
    let image = decode(&bytes)?;
    if bytes.len() <= limit {
        return Some(Picture::new(&bytes));
    }
    [2560, 1920, 1280, 960].into_iter().find_map(|side| {
        let mut small = Cursor::new(Vec::new());
        let copy = image.thumbnail(side.min(image.width()), side.min(image.height()));
        // JPEG has no transparency.
        image::DynamicImage::from(copy.to_rgb8())
            .write_to(&mut small, ImageFormat::Jpeg)
            .ok()?;
        let small = small.into_inner();
        (small.len() <= limit).then(|| Picture::new(&small))
    })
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
) -> Option<Thumbnail> {
    let image = decode(bytes)?;
    let mut rgba = image
        .thumbnail(bounds.0.min(image.width()), bounds.1.min(image.height()))
        .to_rgba8();
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Thumbnail {
        paste_number,
        entry,
        key,
        width: rgba.width(),
        height: rgba.height(),
        full: Some((image.width(), image.height())),
        pixels: STANDARD.encode(rgba.as_raw()),
    })
}

pub(super) fn render(
    items: Vec<(String, String, Option<u32>)>,
    cached: &[Arc<Thumbnail>],
    carrier: bool,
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
    let (bounds, mut budget) = if carrier {
        ((bounds.0 / 2, bounds.1 / 2), 1024 * 1024)
    } else {
        (bounds, 4 * 1024 * 1024)
    };
    let mut result = Vec::new();
    for (entry, source, paste_number) in items.into_iter().rev().take(8) {
        let Some(bytes) = source_bytes(&source) else {
            continue;
        };
        let key = format!("{:x}-{}", Sha256::digest(&bytes), bounds.0);
        let image = cached
            .iter()
            .find(|t| t.entry == entry && t.key == key && t.paste_number == paste_number)
            .cloned()
            .or_else(|| thumbnail(entry, key, paste_number, &bytes, bounds).map(Arc::new));
        if let Some(image) = image.filter(|t| t.pixels.len() <= budget) {
            budget -= image.pixels.len();
            result.push(image);
        }
    }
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
            assert!(render(vec![("a".into(), s.into(), None)], &[], false).is_empty());
        }
        let mut bytes = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(800, 200, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        let data = format!(
            "data:image/png;base64,{}",
            STANDARD.encode(bytes.into_inner())
        );
        let t = render(vec![("prompt".into(), data.clone(), None)], &[], false);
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
        );
        let remote = render(
            (0..8)
                .map(|i| ("prompt".into(), data.clone(), Some(i)))
                .collect(),
            &t,
            true,
        );
        assert_eq!(remote.len(), 8);
        assert_eq!(remote[7].paste_number, Some(7));
        assert!(remote.iter().map(|t| t.pixels.len()).sum::<usize>() <= 1024 * 1024);
        assert_eq!(batch.len(), 8);
        assert!(batch.iter().map(|t| t.pixels.len()).sum::<usize>() <= 4 * 1024 * 1024);
        let reused = render(vec![("prompt".into(), data, None)], &t, false);
        assert!(Arc::ptr_eq(&t[0], &reused[0]));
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
