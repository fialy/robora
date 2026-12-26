//! The web view a saved page runs in (see lib.rs). Its window is the
//! caller's.

use crate::asker::{LONGEST, Refusal};
use crate::rules::{self, Frame, Go};
use crate::{Keeping, Saved};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSWorkspace, NSWindow};
use objc2_foundation::{NSData, NSDictionary, NSError, NSHTTPURLResponse, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL, NSURLRequest};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKContentWorld, WKFrameInfo, WKMediaCaptureType, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationType, WKPermissionDecision, WKPreferences, WKScriptMessage,
    WKScriptMessageHandler, WKScriptMessageHandlerWithReply, WKSecurityOrigin, WKUIDelegate, WKURLSchemeHandler, WKURLSchemeTask, WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataStore,
};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The name of the one thing the page can call.
const ASK: &str = "ask";
/// What `restore.js` says a pressed link with, in its own world.
const PRESSED: &str = "pressed";

/// The world `restore.js` and `read.js` run in, out of the page's sight.
fn our_world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    unsafe { WKContentWorld::worldWithName(&NSString::from_str("robora"), mtm) }
}

type Reply = block2::RcBlock<dyn Fn(*mut AnyObject, *mut NSString)>;

/// A question from the page. Dropped, it's refused.
pub struct Ask {
    pub prompt: String,
    reply: Option<Reply>,
}

impl Ask {
    /// The answer as one JSON value, or why there's none. It goes to the
    /// page as data, never as script.
    pub fn answer(mut self, r: Result<serde_json::Value, Refusal>) {
        self.send(r);
    }

    fn send(&mut self, r: Result<serde_json::Value, Refusal>) {
        let Some(reply) = self.reply.take() else { return };
        let (key, text) = match r {
            Ok(v) => ("json", v.to_string()),
            Err(why) => ("code", why.code().to_string()),
        };
        let d = NSDictionary::from_slices(&[&*NSString::from_str(key)], &[&*NSString::from_str(&text)]);
        reply.call((Retained::as_ptr(&d).cast_mut().cast(), std::ptr::null_mut()));
    }
}

impl Drop for Ask {
    fn drop(&mut self) {
        self.send(Err(Refusal::Failed));
    }
}

/// What was kept, and how that goes.
struct Keeper {
    saved: Saved,
    last: RefCell<Option<String>>,
    state: Cell<Keeping>,
    /// What was kept is back in the page: not a second time (`restore.js`).
    restored: Cell<bool>,
    /// `keep` waits for the page's answer.
    asking: Cell<bool>,
    /// Not asked before this: a page that keeps much is asked less often.
    next: Cell<Option<Instant>>,
}

struct Ivars {
    keeper: Rc<Keeper>,
    on_ask: Box<dyn Fn(Ask)>,
    open: Rc<dyn Fn(&NSURL)>,
    /// The link the person pressed last, and when.
    pressed: RefCell<Option<(String, Instant)>>,
    /// WebKit's rules are in place (`rules::RULES`): nothing loads before.
    ruled: Cell<bool>,
    /// The page has loaded.
    up: Rc<Cell<bool>>,
    /// WebKit's process for the page is gone, and the page with it.
    died: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LskLessonDelegate"]
    #[ivars = Ivars]
    struct Guard;

    unsafe impl NSObjectProtocol for Guard {}

    unsafe impl WKNavigationDelegate for Guard {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(&self, w: &WKWebView, a: &WKNavigationAction, h: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            let url = unsafe { a.request() }.URL();
            let address = url.as_ref().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
            let frame = match unsafe { a.targetFrame() } {
                None => Frame::New,
                Some(f) if unsafe { f.isMainFrame() } => Frame::Main,
                Some(_) => Frame::Inner,
            };
            let link = unsafe { a.navigationType() } == WKNavigationType::LinkActivated;
            let pressed = link && self.ivars().pressed.borrow_mut().take_if(|(to, _)| *to == address).is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(1)) && self.ivars().keeper.saved.names(&address);
            let go = rules::decide(&address, frame, link, pressed);
            if let (Go::Browser, Some(url)) = (go, &url) {
                let open = self.ivars().open.clone();
                if !self.ivars().keeper.saved.made() {
                    open(url);
                } else if let Some(window) = w.window().filter(|w| w.attachedSheet().is_none()) {
                    // Its author may have read the notes, and an address can
                    // carry them: he sees it first.
                    let url = url.clone();
                    let more = address.chars().count().saturating_sub(SHOWN);
                    let mut shown: String = address.chars().take(SHOWN).collect();
                    if more > 0 {
                        shown.push_str(&format!("\u{2026} (and {more} more characters)"));
                    }
                    sheet(self.mtm(), &window, "Open this link in your browser?", &shown, "Don\u{2019}t Open", "Open Link", move |yes| if yes { open(&url) });
                }
            }
            h.call((if go == Go::Here { WKNavigationActionPolicy::Allow } else { WKNavigationActionPolicy::Cancel },));
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn loaded(&self, _w: &WKWebView, _n: Option<&WKNavigation>) {
            self.ivars().up.set(true);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn page_died(&self, _w: &WKWebView) {
            self.ivars().died.set(true);
        }
    }

    // No windows, alerts or file pickers: nothing else of this is here.
    unsafe impl WKUIDelegate for Guard {
        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn no_camera_or_microphone(&self, _w: &WKWebView, _o: &WKSecurityOrigin, _f: &WKFrameInfo, _t: WKMediaCaptureType, h: &block2::DynBlock<dyn Fn(WKPermissionDecision)>) {
            h.call((WKPermissionDecision::Deny,));
        }
    }

    unsafe impl WKURLSchemeHandler for Guard {
        #[unsafe(method(webView:startURLSchemeTask:))]
        fn start(&self, _w: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>) {
            let Some(url) = unsafe { task.request() }.URL() else { return };
            let address = url.absoluteString().map(|s| s.to_string()).unwrap_or_default();
            let keeper = &self.ivars().keeper;
            let (kind, body) = match address.as_str() {
                rules::ADDRESS => ("text/html; charset=utf-8", keeper.saved.html()),
                rules::SAVED if keeper.restored.get() => ("text/plain", Ok(Vec::new())),
                rules::SAVED => ("application/json; charset=utf-8", keeper.saved.written()),
                _ => ("text/plain", Err(std::io::ErrorKind::NotFound.into())),
            };
            let (status, body) = body.map_or((404, Vec::new()), |b| (if b.is_empty() && address == rules::SAVED { 204 } else { 200 }, b));
            let headers = [("Content-Type", kind), ("Content-Security-Policy", rules::CSP), ("Referrer-Policy", "no-referrer"), ("X-Content-Type-Options", "nosniff"), ("Cache-Control", "no-store")];
            let names: Vec<_> = headers.iter().map(|(n, _)| NSString::from_str(n)).collect();
            let values: Vec<_> = headers.iter().map(|(_, v)| NSString::from_str(v)).collect();
            let fields = NSDictionary::from_slices(&names.iter().map(|n| &**n).collect::<Vec<_>>(), &values.iter().map(|v| &**v).collect::<Vec<_>>());
            let response = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(NSHTTPURLResponse::alloc(), &url, status, Some(&NSString::from_str("HTTP/1.1")), Some(&fields));
            let Some(response) = response else { return };
            unsafe {
                task.didReceiveResponse(&response);
                task.didReceiveData(&NSData::with_bytes(&body));
                task.didFinish();
            }
        }

        // Answered whole in `start`: nothing is left to stop.
        #[unsafe(method(webView:stopURLSchemeTask:))]
        fn stop(&self, _w: &WKWebView, _t: &ProtocolObject<dyn WKURLSchemeTask>) {}
    }

    unsafe impl WKScriptMessageHandler for Guard {
        /// Only from our own world, in the main frame (`restore.js`).
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn pressed(&self, _c: &WKUserContentController, m: &WKScriptMessage) {
            if let Some(to) = unsafe { m.body() }.downcast_ref::<NSString>() {
                *self.ivars().pressed.borrow_mut() = Some((to.to_string(), Instant::now()));
            }
        }
    }

    unsafe impl WKScriptMessageHandlerWithReply for Guard {
        #[unsafe(method(userContentController:didReceiveScriptMessage:replyHandler:))]
        fn asked(&self, _c: &WKUserContentController, m: &WKScriptMessage, reply: &block2::DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>) {
            let ask = |prompt: String| Ask { prompt, reply: Some(reply.copy()) };
            let ours = unsafe {
                let f = m.frameInfo();
                let o = f.securityOrigin();
                f.isMainFrame() && o.protocol().to_string() == rules::SCHEME && o.host().to_string() == rules::HOST
            };
            let body = unsafe { m.body() };
            match body.downcast_ref::<NSString>() {
                // Not even copied when it's too long (UTF-16 here).
                Some(prompt) if ours && prompt.length() > LONGEST => ask(String::new()).answer(Err(Refusal::TooLarge)),
                Some(prompt) if ours => (self.ivars().on_ask)(ask(prompt.to_string())),
                _ => ask(String::new()).answer(Err(Refusal::Invalid)),
            }
        }
    }
);

/// WebRTC off in WebKit itself: it sends past every policy, and a frame
/// whose first document runs no script of ours (a lazy one) has it still.
/// Not WebKit's public API: `None` where it's missing, and no page opens.
fn no_peer_connections(p: &WKPreferences) -> Option<()> {
    let set = objc2::sel!(_setPeerConnectionEnabled:);
    if !p.respondsToSelector(set) {
        return None;
    }
    // SAFETY: it's there, and takes a BOOL.
    let _: () = unsafe { msg_send![p, _setPeerConnectionEnabled: false] };
    Some(())
}

fn load(web: &WKWebView) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(rules::ADDRESS)) {
        unsafe { web.loadRequest(&NSURLRequest::requestWithURL(&url)) };
    }
}

/// A saved page in a web view with no way into the app or its files.
/// WebKit keeps nothing of it on disk; `keep` does.
pub struct Page {
    web: Retained<WKWebView>,
    /// The web view holds it weakly as its delegate.
    guard: Retained<Guard>,
}

impl Page {
    /// `on_ask`: the page asks Claude something. `None` before macOS 14,
    /// which can't keep it off the network (`dead_end`).
    pub fn new(mtm: MainThreadMarker, saved: Saved, on_ask: impl Fn(Ask) + 'static) -> Option<Page> {
        Page::with_ways_out(mtm, saved, on_ask, crate::dead_end::PORT, |url| {
            NSWorkspace::sharedWorkspace().openURL(url);
        })
    }

    /// For the crate's own test: `port` hears what would have gone
    /// nowhere, `open` gets the links for the browser.
    #[doc(hidden)]
    pub fn with_ways_out(mtm: MainThreadMarker, saved: Saved, on_ask: impl Fn(Ask) + 'static, port: u16, open: impl Fn(&NSURL) + 'static) -> Option<Page> {
        let store = unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) };
        crate::dead_end::only_fonts(&store, port)?;
        let keeper = Rc::new(Keeper { saved, last: RefCell::default(), state: Cell::default(), restored: Cell::default(), asking: Cell::default(), next: Cell::default() });
        let guard = Guard::alloc(mtm).set_ivars(Ivars { keeper, on_ask: Box::new(on_ask), open: Rc::new(open), pressed: RefCell::default(), ruled: Cell::new(false), up: Rc::default(), died: Cell::new(false) });
        let guard: Retained<Guard> = unsafe { msg_send![super(guard), init] };
        let cfg = unsafe { WKWebViewConfiguration::new(mtm) };
        unsafe {
            cfg.setWebsiteDataStore(&store);
            cfg.preferences().setJavaScriptCanOpenWindowsAutomatically(false);
            no_peer_connections(&cfg.preferences())?;
            cfg.setURLSchemeHandler_forURLScheme(Some(ProtocolObject::from_ref(&*guard)), &NSString::from_str(rules::SCHEME));
            let (page, ours) = (WKContentWorld::pageWorld(mtm), our_world(mtm));
            let scripts = cfg.userContentController();
            for (js, main_only, world) in [(include_str!("strict.js"), false, &page), (include_str!("claude.js"), true, &page), (include_str!("restore.js"), true, &ours)] {
                scripts.addUserScript(&WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(js),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    main_only,
                    world,
                ));
            }
            scripts.addScriptMessageHandler_contentWorld_name(ProtocolObject::from_ref(&*guard), &ours, &NSString::from_str(PRESSED));
            scripts.addScriptMessageHandlerWithReply_contentWorld_name(ProtocolObject::from_ref(&*guard), &page, &NSString::from_str(ASK));
        }
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1100.0, 760.0));
        let web = unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &cfg) };
        unsafe {
            web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*guard)));
            web.setUIDelegate(Some(ProtocolObject::from_ref(&*guard)));
            web.setAllowsLinkPreview(false);
        }
        let p = Page { web, guard };
        p.rule(mtm);
        Some(p)
    }

    /// Puts WebKit's rules in place, then loads the page. Without them it
    /// never loads.
    fn rule(&self, mtm: MainThreadMarker) {
        // Their compiled form goes in the temporary folder, not WebKit's
        // own in ~/Library.
        let dir = std::env::temp_dir().join("lskills-lesson-rules");
        let store = unsafe { WKContentRuleListStore::storeWithURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(&dir.to_string_lossy()))), mtm) };
        let Some(store) = store else { return self.guard.ivars().died.set(true) };
        let (web, guard) = (self.web.clone(), self.guard.clone());
        let done = block2::RcBlock::new(move |list: *mut WKContentRuleList, _: *mut NSError| {
            // SAFETY: WebKit gives a list, or null.
            let Some(list) = (unsafe { list.as_ref() }) else { return guard.ivars().died.set(true) };
            unsafe { web.configuration().userContentController().addContentRuleList(list) };
            guard.ivars().ruled.set(true);
            load(&web);
        });
        unsafe {
            store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(Some(&NSString::from_str("lskills-lesson-only-fonts")), Some(&NSString::from_str(rules::RULES)), Some(&done));
        }
    }

    /// The `NSView`, alive as long as this is.
    pub fn view(&self) -> NonNull<c_void> {
        NonNull::from(&*self.web).cast()
    }

    /// Loads the page, with what was kept last.
    pub fn load(&self) {
        let v = self.guard.ivars();
        v.died.set(false);
        v.up.set(false);
        v.keeper.restored.set(false);
        v.keeper.state.set(Keeping::Starting);
        if v.ruled.get() { load(&self.web) } else { self.rule(self.guard.mtm()) }
    }

    /// Keeps what's typed in the page, if it changed: called often. It is
    /// on disk a moment later, also when this is dropped meanwhile.
    pub fn keep(&self) {
        // A page that's slow to answer isn't asked again meanwhile.
        let k = &self.guard.ivars().keeper;
        if !k.asking.get() && k.next.get().is_none_or(|t| Instant::now() >= t) {
            self.ask_what_is_typed();
        }
    }

    fn ask_what_is_typed(&self) {
        let v = self.guard.ivars();
        v.keeper.asking.set(true);
        // Asked before the page is up, it says nothing about it.
        let (keeper, web, up) = (v.keeper.clone(), self.web.clone(), v.up.get());
        let done = block2::RcBlock::new(move |r: *mut AnyObject, _: *mut NSError| {
            let _alive = &web;
            keeper.asking.set(false);
            // SAFETY: WebKit gives an object, or null.
            let list = unsafe { r.as_ref() }.and_then(|r| r.downcast_ref::<NSString>()).map(|s| s.to_string());
            // A megabyte: a second.
            keeper.next.set(list.as_ref().map(|l| Instant::now() + Duration::from_micros(l.len() as u64)));
            match list {
                Some(list) if keeper.last.borrow().as_ref() == Some(&list) => {
                    keeper.restored.set(true);
                    keeper.state.set(Keeping::Yes);
                }
                Some(list) => {
                    keeper.restored.set(true);
                    let kept = keeper.saved.write(&list).is_ok();
                    keeper.state.set(if kept { Keeping::Yes } else { Keeping::No });
                    // One that failed is tried again the next time.
                    *keeper.last.borrow_mut() = kept.then_some(list);
                }
                None if up => keeper.state.set(Keeping::No),
                None => {}
            }
        });
        let world = our_world(self.guard.mtm());
        unsafe { self.web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(&NSString::from_str(include_str!("read.js")), None, &world, Some(&done)) };
    }

    pub fn keeping(&self) -> Keeping {
        self.guard.ivars().keeper.state.get()
    }

    /// Its page is gone (WebKit's process ended): `load` brings it back.
    pub fn died(&self) -> bool {
        self.guard.ivars().died.get()
    }
}

impl Page {
    /// Asks the person, in a sheet on the page's window: whether they
    /// pressed `yes`. Return and Space are `no`: a key meant for the page
    /// never says yes. Not answered: `done` is dropped.
    pub fn confirm(&self, title: &str, detail: &str, no: &str, yes: &str, done: impl FnOnce(bool) + 'static) {
        let Some(window) = self.web.window() else { return };
        sheet(self.guard.mtm(), &window, title, detail, no, yes, done);
    }
}

/// How much of a link's address is shown, in characters.
const SHOWN: usize = 300;

fn sheet(mtm: MainThreadMarker, window: &NSWindow, title: &str, detail: &str, no: &str, yes: &str, done: impl FnOnce(bool) + 'static) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(detail));
    let first = alert.addButtonWithTitle(&NSString::from_str(no));
    // The first one's, and kept there: without it AppKit gives Return to
    // the other.
    first.setKeyEquivalent(&NSString::from_str("\r"));
    alert.addButtonWithTitle(&NSString::from_str(yes)).setKeyEquivalent(&NSString::new());
    alert.window().setInitialFirstResponder(Some(&first));
    let done = Cell::new(Some(done));
    let answered = block2::RcBlock::new(move |r| {
        if let Some(done) = done.take() {
            done(r == NSAlertSecondButtonReturn);
        }
    });
    alert.beginSheetModalForWindow_completionHandler(window, Some(&answered));
}

impl Drop for Page {
    fn drop(&mut self) {
        self.ask_what_is_typed();
        // A question still open goes with the page: no yes.
        if let Some(w) = self.web.window()
            && let Some(sheet) = w.attachedSheet()
        {
            w.endSheet(&sheet);
        }
        unsafe {
            self.web.setNavigationDelegate(None);
            self.web.setUIDelegate(None);
            self.web.configuration().userContentController().removeAllScriptMessageHandlers();
            self.web.setAllMediaPlaybackSuspended_completionHandler(true, None);
        }
    }
}
