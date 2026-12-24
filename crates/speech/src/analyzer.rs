//! SpeechAnalyzer (macOS 26+), through `swift/Analyzer.swift`, built by
//! build.rs when swiftc is there (cfg `lsk_analyzer`). Each call answers
//! through a callback with a boxed sender: the Swift side ends each
//! session exactly once, and the box is freed then.

use crate::{DownloadEvent, ModelStatus, Transcript};
use async_channel::Sender;
use std::ffi::{CStr, CString, c_char, c_void};

type StatusCb = extern "C" fn(*mut c_void, i32);
type TextCb = extern "C" fn(*mut c_void, *const c_char, i32);
type ProgressCb = extern "C" fn(*mut c_void, f64, i32, *const c_char);

unsafe extern "C" {
    fn lsk_analyzer_status(locale: *const c_char, ctx: *mut c_void, cb: StatusCb);
    fn lsk_analyzer_start(locale: *const c_char, ctx: *mut c_void, cb: TextCb) -> *mut c_void;
    fn lsk_analyzer_stop(h: *mut c_void);
    fn lsk_analyzer_level(h: *mut c_void) -> f32;
    fn lsk_analyzer_release(h: *mut c_void);
    fn lsk_model_download(locale: *const c_char, ctx: *mut c_void, cb: ProgressCb) -> *mut c_void;
    fn lsk_model_cancel(h: *mut c_void);
    fn lsk_model_release(h: *mut c_void);
}

fn tag(locale: &str) -> CString {
    CString::new(locale.replace('\0', "")).unwrap_or_default()
}

fn text(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

extern "C" fn on_status(ctx: *mut c_void, s: i32) {
    // SAFETY: the box made in `status`, called once.
    let tx = unsafe { Box::from_raw(ctx as *mut Sender<ModelStatus>) };
    let _ = tx.try_send(match s {
        1 => ModelStatus::NotInstalled,
        2 => ModelStatus::Downloading,
        3 => ModelStatus::Installed,
        _ => ModelStatus::Unavailable,
    });
}

/// The model's state for `locale`, answered once on the channel.
pub fn status(locale: &str, tx: Sender<ModelStatus>) {
    let ctx = Box::into_raw(Box::new(tx)) as *mut c_void;
    unsafe { lsk_analyzer_status(tag(locale).as_ptr(), ctx, on_status) };
}

extern "C" fn on_text(ctx: *mut c_void, t: *const c_char, kind: i32) {
    let sender = ctx as *mut Sender<Transcript>;
    let t = Transcript { text: text(t), is_final: kind != 0 };
    if kind == 0 {
        // SAFETY: the box stays until the end (kind 1 or 2) frees it.
        let _ = unsafe { &*sender }.try_send(t);
    } else {
        // SAFETY: the end comes once; nothing is called after it.
        let tx = unsafe { Box::from_raw(sender) };
        let _ = tx.try_send(t);
    }
}

/// A listening session; dropping it stops it.
pub struct Session(*mut c_void);

impl Session {
    /// None before macOS 26 (then nothing was started).
    pub fn start(locale: &str, tx: Sender<Transcript>) -> Option<Self> {
        let ctx = Box::into_raw(Box::new(tx)) as *mut c_void;
        let h = unsafe { lsk_analyzer_start(tag(locale).as_ptr(), ctx, on_text) };
        if h.is_null() {
            // SAFETY: not started: nothing holds the box.
            drop(unsafe { Box::from_raw(ctx as *mut Sender<Transcript>) });
            return None;
        }
        Some(Self(h))
    }

    /// The audio stops; the last words, then the final text, still come.
    pub fn stop(&self) {
        unsafe { lsk_analyzer_stop(self.0) };
    }

    /// The mic's loudness now, in dB; `None` before any audio.
    pub fn level(&self) -> Option<f32> {
        let db = unsafe { lsk_analyzer_level(self.0) };
        (!db.is_nan()).then_some(db)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { lsk_analyzer_release(self.0) };
    }
}

extern "C" fn on_progress(ctx: *mut c_void, fraction: f64, state: i32, why: *const c_char) {
    let sender = ctx as *mut Sender<DownloadEvent>;
    let e = match state {
        0 => DownloadEvent::Progress(fraction.clamp(0.0, 1.0)),
        1 => DownloadEvent::Done,
        3 => DownloadEvent::Cancelled,
        _ => DownloadEvent::Failed(text(why)),
    };
    if state == 0 {
        // SAFETY: the box stays until the end frees it.
        let _ = unsafe { &*sender }.try_send(e);
    } else {
        // SAFETY: the end comes once; nothing is called after it.
        let tx = unsafe { Box::from_raw(sender) };
        let _ = tx.try_send(e);
    }
}

/// A model download; dropping it lets it go on, `cancel` stops it.
pub struct Download(*mut c_void);

// SAFETY: the Swift object locks its own state; the handle is only an
// address.
unsafe impl Send for Download {}

impl Download {
    pub fn start(locale: &str, tx: Sender<DownloadEvent>) -> Option<Self> {
        let ctx = Box::into_raw(Box::new(tx)) as *mut c_void;
        let h = unsafe { lsk_model_download(tag(locale).as_ptr(), ctx, on_progress) };
        if h.is_null() {
            drop(unsafe { Box::from_raw(ctx as *mut Sender<DownloadEvent>) });
            return None;
        }
        Some(Self(h))
    }

    pub fn cancel(&self) {
        unsafe { lsk_model_cancel(self.0) };
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        unsafe { lsk_model_release(self.0) };
    }
}
