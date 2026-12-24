//! The WebKit side (see lib.rs).

use crate::{Paper, RULES, Step};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSPrintInfo, NSPrintJobSavingURL, NSPrintOperation, NSPrintSaveJob, NSPrintingPaginationMode,
    NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSError, NSLocale, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The longest a step may take before the job gives up.
const STEP_LIMIT: Duration = Duration::from_secs(30);
/// 2 cm, in points.
const MARGIN: f64 = 56.7;

/// The paper this Mac's region uses: Letter in the US and Canada (and
/// wherever the region measures in inches), else A4.
pub fn paper_here() -> Paper {
    let l = NSLocale::currentLocale();
    let region = l.regionCode().map(|c| c.to_string()).unwrap_or_default();
    if matches!(region.as_str(), "US" | "CA" | "MX" | "PH" | "CL" | "CO" | "VE" | "PR") || !l.usesMetricSystem() {
        Paper::Letter
    } else {
        Paper::A4
    }
}

#[derive(Default)]
pub struct NavIvars {
    loaded: Cell<bool>,
    failed: RefCell<Option<String>>,
    printed: Cell<Option<bool>>,
    /// Loads refused (tests read it).
    refused: Cell<usize>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LskPdfJobDelegate"]
    #[ivars = NavIvars]
    struct Nav;

    unsafe impl NSObjectProtocol for Nav {}

    unsafe impl WKNavigationDelegate for Nav {
        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, _w: &WKWebView, _n: Option<&WKNavigation>) {
            self.ivars().loaded.set(true);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(&self, _w: &WKWebView, _n: Option<&WKNavigation>, e: &NSError) {
            self.ivars().failed.replace(Some(format!("the page didn't load (code {})", e.code())));
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_early(&self, _w: &WKWebView, _n: Option<&WKNavigation>, e: &NSError) {
            self.ivars().failed.replace(Some(format!("the page didn't load (code {})", e.code())));
        }

        /// Only the page itself: no link followed, no frame, no redirect.
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(
            &self,
            _w: &WKWebView,
            a: &WKNavigationAction,
            h: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let url = unsafe { a.request() }.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string());
            if url.as_deref() == Some("about:blank") {
                h.call((WKNavigationActionPolicy::Allow,));
            } else {
                self.ivars().refused.set(self.ivars().refused.get() + 1);
                h.call((WKNavigationActionPolicy::Cancel,));
            }
        }
    }

    impl Nav {
        #[unsafe(method(printOperationDidRun:success:contextInfo:))]
        fn print_ran(&self, _op: &NSPrintOperation, ok: Bool, _ctx: *mut std::ffi::c_void) {
            self.ivars().printed.set(Some(ok.as_bool()));
        }
    }
);

impl Nav {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(NavIvars::default());
        unsafe { msg_send![super(this), init] }
    }
}

type Compiled = Rc<RefCell<Option<Result<Retained<WKContentRuleList>, String>>>>;

enum State {
    Compiling(Compiled),
    Loading,
    Printing,
    Over(Step),
}

/// One page printed to one file (see lib.rs).
pub struct Job {
    mtm: MainThreadMarker,
    html: String,
    out: PathBuf,
    paper: Paper,
    state: State,
    since: Instant,
    nav: Retained<Nav>,
    web: Option<Retained<WKWebView>>,
    win: Option<Retained<NSWindow>>,
    /// Kept alive while WebKit may still print.
    op: Option<Retained<NSPrintOperation>>,
    /// Tests only: no content rule list (to show the other layers alone).
    pub without_rules: bool,
    /// The page's title once loaded (tests: a script that ran changes it).
    title: Option<String>,
}

impl Job {
    /// Starts printing `html` into `out` (written by WebKit; the caller
    /// picks a temporary name and renames it when the job is done).
    pub fn start(mtm: MainThreadMarker, html: &str, out: &Path, paper: Paper) -> Job {
        Self::start_with(mtm, html, out, paper, false)
    }

    #[doc(hidden)]
    pub fn start_with(mtm: MainThreadMarker, html: &str, out: &Path, paper: Paper, without_rules: bool) -> Job {
        let compiled: Compiled = Rc::new(RefCell::new(None));
        let mut job = Job {
            mtm,
            html: html.to_string(),
            out: out.to_path_buf(),
            paper,
            state: State::Compiling(compiled.clone()),
            since: Instant::now(),
            nav: Nav::new(mtm),
            web: None,
            win: None,
            op: None,
            without_rules,
            title: None,
        };
        if without_rules {
            job.state = State::Compiling(Rc::new(RefCell::new(Some(Err(String::new())))));
            return job;
        }
        // The rule list's compiled form goes in a store of its own in the
        // temporary folder, not WebKit's default one in ~/Library.
        let dir = std::env::temp_dir().join("lskills-pdf-rules");
        let store = unsafe { WKContentRuleListStore::storeWithURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(&dir.to_string_lossy()))), mtm) };
        let Some(store) = store else {
            job.state = State::Over(Step::Failed("WebKit's rule store couldn't be made".into()));
            return job;
        };
        let done = compiled.clone();
        let block = RcBlock::new(move |list: *mut WKContentRuleList, err: *mut NSError| {
            let r = match unsafe { Retained::retain(list) } {
                Some(l) => Ok(l),
                None => Err(unsafe { err.as_ref() }.map(|e| format!("the rules didn't compile (code {})", e.code())).unwrap_or_default()),
            };
            done.replace(Some(r));
        });
        unsafe {
            store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(&NSString::from_str("lskills-pdf-nothing-outside")),
                Some(&NSString::from_str(RULES)),
                Some(&block),
            )
        };
        job
    }

    /// Moves the job on; call it from the main thread every few tens of
    /// milliseconds until it isn't `Working`.
    pub fn poll(&mut self) -> Step {
        let step = match &self.state {
            State::Over(s) => return s.clone(),
            State::Compiling(c) => {
                let got = c.borrow_mut().take();
                match got {
                    None => self.waited("the rules"),
                    Some(Ok(list)) => self.load(Some(&list)),
                    Some(Err(e)) if self.without_rules && e.is_empty() => self.load(None),
                    Some(Err(e)) => Some(Step::Failed(e)),
                }
            }
            State::Loading => {
                if let Some(e) = self.nav.ivars().failed.take() {
                    Some(Step::Failed(e))
                } else if self.nav.ivars().loaded.get() {
                    self.print()
                } else {
                    self.waited("the page")
                }
            }
            State::Printing => match self.nav.ivars().printed.get() {
                Some(true) if self.out.exists() => Some(Step::Done),
                Some(_) => Some(Step::Failed("the pages weren't written".into())),
                None => self.waited("the printing"),
            },
        };
        match step {
            Some(s @ (Step::Done | Step::Failed(_))) => {
                self.finish();
                self.state = State::Over(s.clone());
                s
            }
            _ => Step::Working,
        }
    }

    /// Loads refused by the navigation delegate (for tests).
    pub fn refused(&self) -> usize {
        self.nav.ivars().refused.get()
    }

    /// The page's title as WebKit saw it once loaded (for tests: a script
    /// that ran would have changed it).
    pub fn page_title(&self) -> Option<String> {
        self.title.clone()
    }

    fn waited(&self, what: &str) -> Option<Step> {
        (self.since.elapsed() > STEP_LIMIT).then(|| Step::Failed(format!("{what} took too long")))
    }

    fn load(&mut self, rules: Option<&WKContentRuleList>) -> Option<Step> {
        let mtm = self.mtm;
        let cfg = unsafe { WKWebViewConfiguration::new(mtm) };
        unsafe { cfg.defaultWebpagePreferences().setAllowsContentJavaScript(false) };
        // Nothing kept on disk for a page of note text: no caches or
        // storage in ~/Library/WebKit.
        unsafe { cfg.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm)) };
        if let Some(r) = rules {
            unsafe { cfg.userContentController().addContentRuleList(r) };
        }
        let (w, h) = self.paper.size();
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w - 2.0 * MARGIN, h - 2.0 * MARGIN));
        let web = unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &cfg) };
        unsafe { web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*self.nav))) };
        // Printing wants the view in a window: one that's never shown.
        let win = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { win.setReleasedWhenClosed(false) };
        win.setContentView(Some(&web));
        unsafe { web.loadHTMLString_baseURL(&NSString::from_str(&self.html), None) };
        self.web = Some(web);
        self.win = Some(win);
        self.state = State::Loading;
        self.since = Instant::now();
        None
    }

    fn print(&mut self) -> Option<Step> {
        let (Some(web), Some(win)) = (&self.web, &self.win) else {
            return Some(Step::Failed("no page to print".into()));
        };
        self.title = unsafe { web.title() }.map(|t| t.to_string());
        let shared = NSPrintInfo::sharedPrintInfo();
        let info: Retained<NSPrintInfo> = unsafe { msg_send![&*shared, copy] };
        let (w, h) = self.paper.size();
        info.setPaperSize(NSSize::new(w, h));
        info.setJobDisposition(unsafe { NSPrintSaveJob });
        let url = NSURL::fileURLWithPath(&NSString::from_str(&self.out.to_string_lossy()));
        let url: &AnyObject = &url;
        unsafe { info.dictionary().insert(NSPrintJobSavingURL, url) };
        info.setHorizontalPagination(NSPrintingPaginationMode::Fit);
        info.setVerticalPagination(NSPrintingPaginationMode::Automatic);
        info.setTopMargin(MARGIN);
        info.setBottomMargin(MARGIN);
        info.setLeftMargin(MARGIN);
        info.setRightMargin(MARGIN);
        let op = unsafe { web.printOperationWithPrintInfo(&info) };
        op.setShowsPrintPanel(false);
        op.setShowsProgressPanel(false);
        // WebKit's print view needs a size, or the pages come out blank.
        if let Some(v) = op.view() {
            v.setFrame(web.frame());
        }
        let sel: Sel = sel!(printOperationDidRun:success:contextInfo:);
        let nav: &AnyObject = &self.nav;
        unsafe { op.runOperationModalForWindow_delegate_didRunSelector_contextInfo(win, Some(nav), Some(sel), std::ptr::null_mut()) };
        self.op = Some(op);
        self.state = State::Printing;
        self.since = Instant::now();
        None
    }

    fn finish(&mut self) {
        if let Some(web) = &self.web {
            unsafe { web.setNavigationDelegate(None) };
        }
        if let Some(win) = self.win.take() {
            win.setContentView(None);
            win.close();
        }
        self.web = None;
        self.op = None;
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.finish();
    }
}
