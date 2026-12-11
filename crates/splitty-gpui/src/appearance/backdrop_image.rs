//! Bounded local background image loading, downscaling and blur for
//! [`super::WindowBackdrop::Image`].
//!
//! Images are read off the UI thread with strict file-size and pixel-dimension
//! caps, downscaled to a bounded working size, blurred with a linear-time
//! 3-pass separable box blur, and converted to opaque BGRA for GPUI's
//! [`RenderImage`].

use super::BackgroundBlur;
use gpui_kit::RenderImage;
use image::{imageops::FilterType, ImageReader, Limits, RgbaImage};
use std::io::{Cursor, Read as _};
use std::path::Path;
use std::sync::Arc;

/// Maximum encoded file size read from disk (32 MiB).
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum accepted source width or height before downscaling.
const MAX_SOURCE_DIMENSION: u32 = 8192;
/// Maximum decoded pixel allocation permitted inside the image decoder.
const MAX_DECODE_ALLOC: u64 = 256 * 1024 * 1024;
/// Longest edge of the working buffer used for blur and GPU upload.
const MAX_WORK_DIMENSION: u32 = 1920;

/// Loads, validates, optionally blurs, and prepares `path` as an opaque GPU
/// background image.
pub fn load(path: &Path, blur: BackgroundBlur) -> Result<Arc<RenderImage>, String> {
    let meta = std::fs::metadata(path).map_err(|_| "Background image file could not be read.")?;
    if !meta.is_file() {
        return Err("Background image must be a regular file.".into());
    }
    if meta.len() == 0 {
        return Err("Background image file is empty.".into());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err("Background image exceeds the 32 MiB size limit.".into());
    }

    let file =
        std::fs::File::open(path).map_err(|_| "Background image file could not be opened.")?;
    let mut bytes = Vec::with_capacity(meta.len().min(MAX_FILE_BYTES) as usize);
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Background image file could not be read.")?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("Background image exceeds the 32 MiB size limit.".into());
    }

    let mut rgba = decode_and_blur(&bytes, blur)?;
    // RenderImage expects BGRA pixel layout with opaque alpha.
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
        pixel.0[3] = 255;
    }
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
}

/// Decodes `bytes` (PNG, JPEG or WebP), clamps dimensions, applies `blur`, and
/// returns an opaque RGBA buffer.
fn decode_and_blur(bytes: &[u8], blur: BackgroundBlur) -> Result<RgbaImage, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "Background image format could not be read.")?;
    if reader.format().is_none() {
        return Err("Unsupported background image format (use PNG, JPEG or WebP).".into());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_DIMENSION);
    limits.max_image_height = Some(MAX_SOURCE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);

    let decoded = reader
        .decode()
        .map_err(|_| "Background image could not be decoded (use PNG, JPEG or WebP).")?;
    let mut rgba = decoded.into_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err("Background image has empty dimensions.".into());
    }
    let longest = width.max(height);
    if longest > MAX_WORK_DIMENSION {
        let scale = MAX_WORK_DIMENSION as f32 / longest as f32;
        let next_w = ((width as f32 * scale).round() as u32).max(1);
        let next_h = ((height as f32 * scale).round() as u32).max(1);
        rgba = image::imageops::resize(&rgba, next_w, next_h, FilterType::Triangle);
    }

    // Flatten transparent pixels over black before blurring so hidden RGB values do not bleed.
    for pixel in rgba.pixels_mut() {
        let alpha = u16::from(pixel.0[3]);
        if alpha < 255 {
            pixel.0[0] = ((u16::from(pixel.0[0]) * alpha) / 255) as u8;
            pixel.0[1] = ((u16::from(pixel.0[1]) * alpha) / 255) as u8;
            pixel.0[2] = ((u16::from(pixel.0[2]) * alpha) / 255) as u8;
            pixel.0[3] = 255;
        }
    }

    let base_radius = blur.radius();
    if base_radius > 0 {
        let work_longest = rgba.width().max(rgba.height()) as f32;
        let scaled = ((base_radius as f32 * (work_longest / MAX_WORK_DIMENSION as f32)).round()
            as u32)
            .max(1);
        box_blur_3pass(&mut rgba, scaled);
    }

    for pixel in rgba.pixels_mut() {
        pixel.0[3] = 255;
    }
    Ok(rgba)
}

/// Linear-time 3-pass separable box blur approximating a smooth Gaussian blur
/// with clamped edge sampling.
fn box_blur_3pass(image: &mut RgbaImage, radius: u32) {
    let w = image.width() as usize;
    let h = image.height() as usize;
    if w <= 1 && h <= 1 {
        return;
    }
    let r = (radius as usize).min(w.max(h));
    if r == 0 {
        return;
    }
    let mut scratch = vec![0u8; w * h * 4];
    let buf = image.as_mut();
    for _ in 0..3 {
        blur_horizontal(buf, &mut scratch, w, h, r);
        blur_vertical(&scratch, buf, w, h, r);
    }
}

fn blur_horizontal(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let window = (2 * r + 1) as u32;
    let half = window / 2;
    let last_x = w - 1;
    for y in 0..h {
        let row = y * w * 4;
        let mut sr: u32 = 0;
        let mut sg: u32 = 0;
        let mut sb: u32 = 0;
        // Seed sliding window centered at x = 0 with clamped left edge.
        let first = row;
        let left_count = (r + 1) as u32;
        sr += u32::from(src[first]) * left_count;
        sg += u32::from(src[first + 1]) * left_count;
        sb += u32::from(src[first + 2]) * left_count;
        for dx in 1..=r {
            let sx = row + dx.min(last_x) * 4;
            sr += u32::from(src[sx]);
            sg += u32::from(src[sx + 1]);
            sb += u32::from(src[sx + 2]);
        }
        for x in 0..w {
            let out = row + x * 4;
            dst[out] = ((sr + half) / window) as u8;
            dst[out + 1] = ((sg + half) / window) as u8;
            dst[out + 2] = ((sb + half) / window) as u8;
            dst[out + 3] = 255;

            let leave = row + x.saturating_sub(r) * 4;
            let enter = row + (x + r + 1).min(last_x) * 4;
            sr = sr + u32::from(src[enter]) - u32::from(src[leave]);
            sg = sg + u32::from(src[enter + 1]) - u32::from(src[leave + 1]);
            sb = sb + u32::from(src[enter + 2]) - u32::from(src[leave + 2]);
        }
    }
}

fn blur_vertical(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let window = (2 * r + 1) as u32;
    let half = window / 2;
    let stride = w * 4;
    let last_y = h - 1;
    for x in 0..w {
        let col = x * 4;
        let mut sr: u32 = 0;
        let mut sg: u32 = 0;
        let mut sb: u32 = 0;
        let top_count = (r + 1) as u32;
        sr += u32::from(src[col]) * top_count;
        sg += u32::from(src[col + 1]) * top_count;
        sb += u32::from(src[col + 2]) * top_count;
        for dy in 1..=r {
            let sy = dy.min(last_y) * stride + col;
            sr += u32::from(src[sy]);
            sg += u32::from(src[sy + 1]);
            sb += u32::from(src[sy + 2]);
        }
        for y in 0..h {
            let out = y * stride + col;
            dst[out] = ((sr + half) / window) as u8;
            dst[out + 1] = ((sg + half) / window) as u8;
            dst[out + 2] = ((sb + half) / window) as u8;
            dst[out + 3] = 255;

            let leave = y.saturating_sub(r) * stride + col;
            let enter = (y + r + 1).min(last_y) * stride + col;
            sr = sr + u32::from(src[enter]) - u32::from(src[leave]);
            sg = sg + u32::from(src[enter + 1]) - u32::from(src[leave + 1]);
            sb = sb + u32::from(src[enter + 2]) - u32::from(src[leave + 2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};

    fn sample_png(width: u32, height: u32) -> Vec<u8> {
        let mut img = RgbaImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let value = if x < width / 2 { 240 } else { 20 };
                img.put_pixel(x, y, Rgba([value, 80, 140, 128]));
            }
        }
        let mut bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn decode_and_blur_flattens_alpha_and_softens_sharp_edges() {
        let png = sample_png(128, 64);
        let sharp = decode_and_blur(&png, BackgroundBlur::None).unwrap();
        assert_eq!(sharp.dimensions(), (128, 64));
        // Semi-transparent pixels (alpha 128) flatten over black: 240 -> 120, 20 -> 10.
        assert_eq!(sharp.get_pixel(10, 32)[0], 120);
        assert_eq!(sharp.get_pixel(10, 32)[3], 255);
        assert_eq!(sharp.get_pixel(110, 32)[0], 10);

        let blurred = decode_and_blur(&png, BackgroundBlur::High).unwrap();
        assert_eq!(blurred.dimensions(), (128, 64));
        assert_eq!(blurred.get_pixel(64, 32)[3], 255);
        // Seam at x = 64 blends smoothly between 120 and 10.
        let seam = blurred.get_pixel(64, 32)[0];
        assert!(
            (35..=95).contains(&seam),
            "expected softened seam pixel, got {seam}"
        );
    }

    #[test]
    fn oversized_images_downscale_to_bounded_working_size() {
        let png = sample_png(2400, 1200);
        let result = decode_and_blur(&png, BackgroundBlur::Low).unwrap();
        assert_eq!(result.dimensions(), (1920, 960));
    }

    #[test]
    fn invalid_or_missing_images_return_clean_errors() {
        assert!(decode_and_blur(b"not an image", BackgroundBlur::Medium).is_err());
        let missing = Path::new("/nonexistent-splitty-background-image.png");
        assert!(load(missing, BackgroundBlur::Medium).is_err());
    }
}
