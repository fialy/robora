//! Scaling decoded pictures down to the width they're shown at, and
//! turning them into the BGRA GPUI draws. A crate of its own so it's
//! always built at full optimisation (see the workspace's profiles):
//! `fast_image_resize`'s resizer is generic, so its code is compiled in
//! the crate that calls it, and at our debug or `quick` level it ran at
//! half speed.

pub mod svg;
/// SVGs read and drawn in a process of their own (2c).
#[cfg(feature = "render")]
pub mod helper;

/// `img` scaled to `cap` pixels wide (the height in proportion, at least
/// one pixel), with fast_image_resize's SIMD Catmull-Rom. Alpha is
/// premultiplied only when the picture has an alpha channel.
pub fn scale_down(img: image::DynamicImage, cap: u32) -> Result<image::RgbaImage, String> {
    use fast_image_resize as fr;
    let alpha = img.color().has_alpha();
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("empty picture".into());
    }
    let dw = cap.min(w).max(1);
    let dh = ((h as u64 * dw as u64 + w as u64 / 2) / w as u64).max(1) as u32;
    let src = fr::images::Image::from_vec_u8(w, h, img.into_rgba8().into_raw(), fr::PixelType::U8x4).map_err(|e| e.to_string())?;
    let mut dst = fr::images::Image::new(dw, dh, fr::PixelType::U8x4);
    let opts = fr::ResizeOptions::new().resize_alg(fr::ResizeAlg::Convolution(fr::FilterType::CatmullRom)).use_alpha(alpha);
    fr::Resizer::new().resize(&src, &mut dst, &opts).map_err(|e| e.to_string())?;
    image::RgbaImage::from_raw(dw, dh, dst.into_vec()).ok_or_else(|| "resize: wrong buffer size".to_string())
}

/// RGBA to BGRA in place (GPUI's frame order).
pub fn to_bgra(buf: &mut [u8]) {
    for px in buf.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

/// The most pixels a picture decoded whole may have (40 megapixels).
pub const MAX_PIXELS: u64 = 40_000_000;

/// What the decoder may allocate: 40 megapixels at 4 bytes each, and
/// some room (a 16-bit picture past that is refused too).
const MAX_DECODE_ALLOC: u64 = 256 << 20;

/// `bytes` decoded whole (for a PNG of a picture, on both hubs), unless
/// its header says it's over `MAX_PIXELS`: a file of a few hundred KB
/// can say it's a 7000 × 7000 raster, and the image crate's own limit
/// let one such decode allocate up to 512 MiB. Refused before any of it
/// is decoded; the decoder's allocations are capped as well.
pub fn decode_limited(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    let reader = || image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string());
    let (w, h) = reader()?.into_dimensions().map_err(|e| e.to_string())?;
    if w as u64 * h as u64 > MAX_PIXELS {
        return Err(format!("too large to draw: {w} × {h} pixels, at most {} megapixels", MAX_PIXELS / 1_000_000));
    }
    let mut r = reader()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    r.limits(limits);
    r.decode().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_to_the_width_keeping_the_shape() {
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(3024, 1964, image::Rgba([10, 20, 30, 255])));
        let s = scale_down(img, 1600).unwrap();
        assert_eq!(s.dimensions(), (1600, 1039));
        assert_eq!(s.get_pixel(800, 500).0, [10, 20, 30, 255], "a flat colour stays the colour");
        let tiny = image::DynamicImage::ImageRgb8(image::RgbImage::new(10, 1));
        assert_eq!(scale_down(tiny, 4).unwrap().dimensions(), (4, 1), "never zero high");
    }

    #[test]
    fn bgra_swaps_red_and_blue() {
        let mut b = vec![1, 2, 3, 4, 5, 6, 7, 8];
        to_bgra(&mut b);
        assert_eq!(b, [3, 2, 1, 4, 7, 6, 5, 8]);
    }
}
