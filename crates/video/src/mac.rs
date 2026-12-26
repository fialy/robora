//! The web view YouTube's player runs in (see lib.rs). Its window is the
//! caller's.

use crate::Video;
use crate::page::{self, By, Frame, Go};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSEventType, NSWorkspace};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL};
use objc2_web_kit::{
    WKAudiovisualMediaTypes, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationType, WKWebView, WKWebViewConfiguration,
    WKWebsiteDataStore,
};
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::NonNull;

#[derive(Default)]
struct Ivars {
    /// WebKit's process for the page is gone, and the page with it.
    died: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LskVideoDelegate"]
    #[ivars = Ivars]
    struct Nav;

    unsafe impl NSObjectProtocol for Nav {}

    unsafe impl WKNavigationDelegate for Nav {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(&self, _w: &WKWebView, a: &WKNavigationAction, h: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            let url = unsafe { a.request() }.URL();
            let address = url.as_ref().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
            let frame = match unsafe { a.targetFrame() } {
                None => Frame::New,
                Some(f) if unsafe { f.isMainFrame() } => Frame::Main,
                Some(_) => Frame::Inner,
            };
            let by = match unsafe { a.navigationType() } {
                WKNavigationType::LinkActivated => By::Click,
                WKNavigationType::Other => By::Other,
                _ => By::Page,
            };
            let go = page::decide(&address, frame, by);
            if let (Go::Browser, Some(url)) = (go, &url) {
                NSWorkspace::sharedWorkspace().openURL(url);
            }
            h.call((if go == Go::Here { WKNavigationActionPolicy::Allow } else { WKNavigationActionPolicy::Cancel },));
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn page_died(&self, _w: &WKWebView) {
            self.ivars().died.set(true);
        }
    }
);

impl Nav {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars::default());
        unsafe { msg_send![super(this), init] }
    }
}

/// YouTube's player in a web view with no way into the app or its files,
/// and nothing kept on disk: its cookies and caches go with it. Dropped,
/// it is silent.
pub struct Player {
    web: Retained<WKWebView>,
    /// The web view holds it weakly.
    nav: Retained<Nav>,
}

impl Player {
    pub fn new(mtm: MainThreadMarker) -> Player {
        let cfg = unsafe { WKWebViewConfiguration::new(mtm) };
        unsafe {
            cfg.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            // The click on the link was the click to play.
            cfg.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::None);
            cfg.preferences().setJavaScriptCanOpenWindowsAutomatically(false);
        }
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(480.0, 270.0));
        let web = unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &cfg) };
        let nav = Nav::new(mtm);
        unsafe { web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*nav))) };
        Player { web, nav }
    }

    /// The `NSView`, alive as long as this is.
    pub fn view(&self) -> NonNull<c_void> {
        NonNull::from(&*self.web).cast()
    }

    /// Plays `v` from its start time, in place of what was there.
    pub fn load(&self, v: &Video) {
        self.nav.ivars().died.set(false);
        let base = NSURL::URLWithString(&NSString::from_str(&page::address()));
        unsafe { self.web.loadHTMLString_baseURL(&NSString::from_str(&page::html(v)), base.as_deref()) };
    }

    pub fn play(&self) {
        self.run("control('playVideo')");
    }

    /// Through YouTube's player, and by WebKit for whatever else sounds
    /// (an ad, a player not ready to be told).
    pub fn pause(&self) {
        self.run("control('pauseVideo')");
        unsafe { self.web.pauseAllMediaPlaybackWithCompletionHandler(None) };
    }

    /// To `s` seconds in, playing or not as it was.
    pub fn seek(&self, s: f32) {
        if s.is_finite() {
            self.run(&format!("seek({:.2})", s.max(0.)));
        }
    }

    /// Whether it plays, and the seconds it's in, as the page last said (a
    /// moment behind).
    pub fn now(&self) -> (bool, f32) {
        let title = unsafe { self.web.title() }.map(|t| t.to_string()).unwrap_or_default();
        let (playing, at) = page::told(&title);
        (playing && !self.died(), at)
    }

    /// Whether what's typed goes into a text field in the page. (WebKit
    /// has an input context only then.)
    pub fn typing(&self) -> bool {
        let Some(first) = self.web.window().and_then(|w| w.firstResponder()) else { return false };
        if !std::ptr::eq(Retained::as_ptr(&first).cast::<c_void>(), Retained::as_ptr(&self.web).cast()) {
            return false;
        }
        let context: Option<Retained<NSObject>> = unsafe { msg_send![&*self.web, inputContext] };
        context.is_some()
    }

    /// Its page is gone (WebKit's process ended): only `load` brings it back.
    pub fn died(&self) -> bool {
        self.nav.ivars().died.get()
    }

    /// One of this file's own lines (a number in it at most), never text
    /// from outside.
    fn run(&self, js: &str) {
        unsafe { self.web.evaluateJavaScript_completionHandler(&NSString::from_str(js), None) };
    }
}

/// Whether the key being handled is one held down, sent again.
pub fn key_is_held(mtm: MainThreadMarker) -> bool {
    NSApplication::sharedApplication(mtm).currentEvent().is_some_and(|e| e.r#type() == NSEventType::KeyDown && e.isARepeat())
}

impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            self.web.setNavigationDelegate(None);
            self.web.stopLoading();
            // Silent at once, however long WebKit takes to let the page go.
            self.web.setAllMediaPlaybackSuspended_completionHandler(true, None);
            self.web.closeAllMediaPresentationsWithCompletionHandler(None);
        }
    }
}
