//! The system's web sign-in window (`ASWebAuthenticationSession`), for
//! Continue with Google (`google_sign_in`). It opens Google's page in the
//! browser's own session, and closes by itself when the page goes to our
//! return address, handing that address back.
//!
//! Behind `WebAuth`, so tests use a fake and never a browser. In a test
//! the real one is never used: without a fake set, it fails.

use gpui::{App, Global};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum WebAuthError {
    /// Closed by the person.
    Cancelled,
    Failed(String),
}

/// Called once, with the address the window came back to.
pub type Done = Box<dyn FnOnce(Result<String, WebAuthError>) + Send>;

pub trait WebAuth: Send + Sync {
    /// Open `url`; `done` gets the address once it's at `scheme`:… .
    /// On the main thread, and it doesn't wait.
    fn start(&self, url: &str, scheme: &str, done: Done);
}

struct Current(Arc<dyn WebAuth>);

impl Global for Current {}

/// Use `w` (tests).
#[cfg_attr(not(test), allow(dead_code))]
pub fn set(w: Arc<dyn WebAuth>, cx: &mut App) {
    cx.set_global(Current(w));
}

pub fn get(cx: &App) -> Arc<dyn WebAuth> {
    match cx.try_global::<Current>() {
        Some(c) => c.0.clone(),
        None if cfg!(test) => Arc::new(Never),
        None => Arc::new(System),
    }
}

/// Tests without a fake: never a real window.
struct Never;

impl WebAuth for Never {
    fn start(&self, _: &str, _: &str, done: Done) {
        done(Err(WebAuthError::Failed("no web sign-in in tests".into())));
    }
}

pub struct System;

#[cfg(not(target_os = "macos"))]
impl WebAuth for System {
    fn start(&self, _: &str, _: &str, done: Done) {
        done(Err(WebAuthError::Failed("only on macOS".into())));
    }
}

#[cfg(target_os = "macos")]
impl WebAuth for System {
    fn start(&self, url: &str, scheme: &str, done: Done) {
        mac::start(url, scheme, done);
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{Done, WebAuthError};
    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AnyThread, MainThreadOnly, define_class, msg_send};
    use objc2_app_kit::{NSApplication, NSWindow};
    use objc2_authentication_services::{ASPresentationAnchor, ASWebAuthenticationPresentationContextProviding, ASWebAuthenticationSession};
    use objc2_foundation::{MainThreadMarker, NSError, NSString, NSURL};
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    /// `ASWebAuthenticationSessionErrorCodeCanceledLogin`.
    const CANCELLED: isize = 1;

    define_class!(
        // SAFETY: NSObject has no subclassing requirements; Anchor has no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "LearningSkillsWebAuthAnchor"]
        #[ivars = ()]
        struct Anchor;

        unsafe impl NSObjectProtocol for Anchor {}

        unsafe impl ASWebAuthenticationPresentationContextProviding for Anchor {
            /// The window the sign-in sheet is in, or any of the app's.
            #[unsafe(method_id(presentationAnchorForWebAuthenticationSession:))]
            fn anchor(&self, _session: &ASWebAuthenticationSession) -> Retained<ASPresentationAnchor> {
                let mtm = self.mtm();
                let app = NSApplication::sharedApplication(mtm);
                let w: Retained<NSWindow> = app.keyWindow().or_else(|| app.mainWindow()).or_else(|| app.windows().firstObject()).unwrap_or_else(|| unsafe { NSWindow::new(mtm) });
                Retained::into_super(Retained::into_super(w))
            }
        }
    );

    impl Anchor {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(());
            unsafe { msg_send![super(this), init] }
        }
    }

    thread_local! {
        /// The window under way, and its anchor (the session keeps it
        /// weakly): kept until the next one starts.
        static OPEN: RefCell<Option<(Retained<ASWebAuthenticationSession>, Retained<Anchor>)>> = const { RefCell::new(None) };
    }

    /// `done` is answered exactly once, whichever way it goes.
    pub fn start(url: &str, scheme: &str, done: Done) {
        let fail = |done: Done, why: &str| done(Err(WebAuthError::Failed(why.into())));
        let Some(mtm) = MainThreadMarker::new() else { return fail(done, "not on the main thread") };
        let Some(nsurl) = NSURL::URLWithString(&NSString::from_str(url)) else { return fail(done, "not an address") };
        // One at a time: an earlier window still open is closed.
        OPEN.with(|o| {
            if let Some((s, _)) = o.borrow_mut().take() {
                unsafe { s.cancel() };
            }
        });
        let once = Arc::new(Mutex::new(Some(done)));
        let take = |o: &Mutex<Option<Done>>| o.lock().ok().and_then(|mut d| d.take());
        let slot = once.clone();
        let handler = block2::RcBlock::new(move |back: *mut NSURL, err: *mut NSError| {
            let Some(done) = take(&slot) else { return };
            // SAFETY: AppKit hands either a live URL or a live error.
            let r = if let Some(back) = unsafe { back.as_ref() } {
                back.absoluteString().map(|s| s.to_string()).ok_or_else(|| WebAuthError::Failed("no address".into()))
            } else if let Some(err) = unsafe { err.as_ref() } {
                if err.code() == CANCELLED { Err(WebAuthError::Cancelled) } else { Err(WebAuthError::Failed(err.localizedDescription().to_string())) }
            } else {
                Err(WebAuthError::Failed("no answer".into()))
            };
            done(r);
        });
        let anchor = Anchor::new(mtm);
        // SAFETY: on the main thread, with a live URL, scheme and block;
        // the session and its anchor are kept in `OPEN` while it runs.
        // The scheme form, not `initWithURL:callback:`, which needs macOS 14.4.
        #[allow(deprecated)]
        let session = unsafe {
            ASWebAuthenticationSession::initWithURL_callbackURLScheme_completionHandler(
                ASWebAuthenticationSession::alloc(),
                &nsurl,
                Some(&NSString::from_str(scheme)),
                block2::RcBlock::as_ptr(&handler),
            )
        };
        unsafe { session.setPresentationContextProvider(Some(ProtocolObject::from_ref(&*anchor))) };
        let started = unsafe { session.start() };
        OPEN.with(|o| *o.borrow_mut() = Some((session, anchor)));
        if !started && let Some(done) = take(&once) {
            // It didn't start, so the block never runs: answer here.
            fail(done, "the sign-in window didn't open");
        }
    }
}
