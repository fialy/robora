//! Pictures decoded for a PNG (`?as=png` on both hubs) have a size limit:
//! a small file can say it's a huge raster, and decoding it whole took
//! up to the image crate's own limit, 512 MiB, per request.

use learning_skills_pictures::{MAX_PIXELS, decode_limited};
use std::io::Write;
use std::time::{Duration, Instant};

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc = flate2::Crc::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.sum().to_be_bytes());
}

/// A real RGB PNG of `w` × `h` black pixels: some hundreds of KB on
/// disk however big its raster. `rows`: how many rows its data has
/// (fewer than `h`: a file that says more than it holds).
fn black_png(w: u32, h: u32, rows: u32) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let row = vec![0u8; 1 + 3 * w as usize];
    for _ in 0..rows {
        z.write_all(&row).unwrap();
    }
    chunk(&mut out, b"IDAT", &z.finish().unwrap());
    chunk(&mut out, b"IEND", &[]);
    out
}

/// 30000 × 30000 (900 megapixels) in a few bytes: refused from its
/// header, at once.
#[test]
fn a_png_declaring_30000_by_30000_is_refused_from_its_header() {
    let bomb = black_png(30_000, 30_000, 0);
    assert!(bomb.len() < 1000, "{}", bomb.len());
    let t = Instant::now();
    let Err(e) = decode_limited(&bomb) else { panic!("decoded whole") };
    assert!(e.contains("too large to draw"), "{e}");
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
}

/// 7000 × 7000 (49 megapixels, 147 MB decoded) in some 150 KB: under the
/// image crate's own limit, so it used to be decoded whole. Now refused,
/// before any of it is.
#[test]
fn a_small_file_that_decodes_past_40_megapixels_is_refused() {
    let bomb = black_png(7000, 7000, 7000);
    assert!(bomb.len() < 1 << 20, "{}", bomb.len());
    let Err(e) = decode_limited(&bomb) else { panic!("decoded whole") };
    assert!(e.contains("too large to draw"), "{e}");
    assert!(e.contains("7000 × 7000"), "{e}");
}

/// At the limit or under it, a picture is decoded as before.
#[test]
fn a_picture_up_to_40_megapixels_is_decoded() {
    assert_eq!(MAX_PIXELS, 40_000_000);
    let img = decode_limited(&black_png(200, 100, 100)).unwrap();
    assert_eq!((img.width(), img.height()), (200, 100));
    let img = decode_limited(&black_png(8000, 5000, 5000)).unwrap();
    assert_eq!((img.width(), img.height()), (8000, 5000));
}

/// Not a picture: refused as before, with the decoder's reason.
#[test]
fn not_a_picture_is_still_refused() {
    assert!(decode_limited(b"not a picture").is_err(), "a picture?");
}
