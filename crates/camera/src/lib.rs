//! The camera, for taking a picture into a note. macOS only (AVFoundation);
//! elsewhere `Camera::start` reports `CameraError::Unsupported`.
//!
//! `Camera::start` opens the default camera (an iPhone through Continuity
//! Camera counts) on a thread of its own and sends `Event`s: `Started` once
//! frames will come, then a `Frame` per video frame, or `Failed`. Dropping
//! the `Camera` stops it and turns the camera's light off.
//!
//! The host must run as a `.app` whose Info.plist has
//! `NSCameraUsageDescription` (`scripts/bundle.sh`): without it macOS kills
//! the process on the first camera access, so `start` checks first.

use async_channel::Sender;
use std::sync::Arc;

/// One video frame: BGRA, 4 bytes a pixel, rows packed (`width * 4`).
/// BGRA is also the order GPUI draws in.
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraError {
    /// Not macOS.
    Unsupported,
    /// No `NSCameraUsageDescription` in Info.plist: not run as the .app.
    NoUsageKey,
    /// The person said no (now or earlier, in System Settings), or a
    /// policy forbids it.
    NotAuthorized,
    /// No camera attached.
    NoCamera,
    Backend(String),
}

impl std::fmt::Display for CameraError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => write!(f, "The camera works on macOS only."),
            Self::NoUsageKey => write!(
                f,
                "The camera needs the app bundle: run scripts/bundle.sh, then open the .app."
            ),
            Self::NotAuthorized => write!(
                f,
                "No camera access. Allow it in System Settings → Privacy & Security → Camera."
            ),
            Self::NoCamera => write!(f, "No camera found."),
            Self::Backend(e) => write!(f, "Camera: {e}"),
        }
    }
}

pub enum Event {
    /// Running; frames follow. The camera's name, as macOS gives it.
    Started { name: String },
    Frame(Frame),
    Failed(CameraError),
}

#[cfg(target_os = "macos")]
mod mac;

/// A running camera. Drop it to stop.
pub struct Camera {
    #[cfg(target_os = "macos")]
    _backend: mac::Backend,
}

impl Camera {
    /// Start the default camera. Never blocks: setting up (and asking for
    /// permission the first time) happens on the camera's own thread, and
    /// the outcome arrives as `Started` or `Failed`. Frames that `events`
    /// has no room for are dropped, so a bounded channel keeps only fresh
    /// ones.
    pub fn start(events: Sender<Event>) -> Self {
        #[cfg(target_os = "macos")]
        {
            Self { _backend: mac::Backend::start(events) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = events.try_send(Event::Failed(CameraError::Unsupported));
            Self {}
        }
    }
}

/// `frame` as a JPEG at `quality` (1–100), the way it should be saved:
/// not mirrored.
pub fn encode_jpeg(frame: &Frame, quality: u8) -> Result<Vec<u8>, String> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if frame.bgra.len() != w * h * 4 || w == 0 || h == 0 {
        return Err(format!("frame of {w}×{h} has {} bytes", frame.bgra.len()));
    }
    let mut rgb = Vec::with_capacity(w * h * 3);
    for px in frame.bgra.as_chunks::<4>().0 {
        rgb.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100))
        .encode(&rgb, frame.width, frame.height, image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// `frame` mirrored left to right, as a preview should show it (like a
/// mirror, the way FaceTime does).
pub fn mirrored(frame: &Frame) -> Vec<u8> {
    let w = frame.width as usize;
    let mut out = Vec::with_capacity(frame.bgra.len());
    for row in frame.bgra.chunks_exact(w * 4) {
        for px in row.as_chunks::<4>().0.iter().rev() {
            out.extend_from_slice(px);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32, bgra: Vec<u8>) -> Frame {
        Frame { width: w, height: h, bgra: Arc::new(bgra) }
    }

    #[test]
    fn mirrored_reverses_each_row() {
        // 2×2: row 0 = A B, row 1 = C D  →  B A, D C.
        let f = frame(2, 2, [[1u8; 4], [2; 4], [3; 4], [4; 4]].concat());
        assert_eq!(mirrored(&f), [[2u8; 4], [1; 4], [4; 4], [3; 4]].concat());
    }

    #[test]
    fn jpeg_round_trips_colours() {
        // A pure red frame (BGRA 0,0,255) must decode red, not blue.
        let f = frame(16, 8, [0u8, 0, 255, 255].repeat(16 * 8));
        let jpg = encode_jpeg(&f, 95).unwrap();
        assert_eq!(&jpg[..2], &[0xFF, 0xD8]);
        let img = image::load_from_memory(&jpg).unwrap().to_rgb8();
        assert_eq!((img.width(), img.height()), (16, 8));
        let p = img.get_pixel(8, 4).0;
        assert!(p[0] > 240 && p[1] < 15 && p[2] < 15, "{p:?}");
    }

    #[test]
    fn jpeg_rejects_a_short_buffer() {
        assert!(encode_jpeg(&frame(4, 4, vec![0; 10]), 90).is_err());
    }
}
