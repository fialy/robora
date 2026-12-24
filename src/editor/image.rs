//! Pictures in notes: storing them in the library's assets folder, their
//! pixel sizes, and decoding them off the main thread at the size they're
//! shown (a 4000-pixel photo shown 700 points wide is kept at ~1400 device
//! pixels, not at full resolution).
//!
//! Asset files are never deleted here: a deleted image block keeps its
//! file, so undo can bring it back.

use learning_skills_requests::Fetch as _;
use super::Editor;
use gpui::{App, Context, EntityId, RenderImage, Task, WeakEntity};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use learning_skills_pictures::helper::{HelperError, SvgPictures};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

// Naming, checking and storing pictures is the store's, shared with the
// phone and the hub (`learning_skills_store::assets`).
pub use learning_skills_store::assets::{
    ImageError, check_picture_as, is_picture_name, is_svg, max_bytes, store_file_in, store_image_in, store_svg_in,
};
#[cfg(test)]
use learning_skills_store::assets::{EXTS, MAX_BYTES, clean_name};

/// Check picture bytes and copy them into the library's assets folder.
/// `name` is the original file's name without its extension (a picked or
/// dropped file), `None` for a pasted screenshot. Returns the `src` to
/// store: the file's name, relative to the assets folder.
pub fn store_image(bytes: &[u8], ext: &str, name: Option<&str>) -> Result<String, ImageError> {
    store_image_in(&crate::persistence::assets_dir(), bytes, ext, name)
}

/// A picture file (picked, dropped or copied in the Finder), stored. The
/// size is checked before reading it.
pub fn store_file(path: &Path) -> Result<String, ImageError> {
    store_file_in(&crate::persistence::assets_dir(), path)
}

/// Where an image block's `src` is on disk: a plain picture name inside
/// the assets folder (`assets::path_in`), or an SVG a reply drew, in this
/// app's own folder for them (`reply_pictures::drawn_file`). Anything else a note may carry,
/// from a sync or pasted Markdown (an absolute path, folders, `..`, a link
/// in `assets/` leading out of it), is never read: it resolves to a name
/// no picture can have (a leading dot), so it draws as "not found".
pub fn resolve(src: &str) -> PathBuf {
    let assets = crate::persistence::assets_dir();
    learning_skills_store::assets::path_in(&assets, src)
        .or_else(|| crate::reply_pictures::drawn_file(src))
        .unwrap_or_else(|| assets.join(REFUSED))
}

/// What a refused `src` resolves to: inside `assets/`, never a file there
/// (`assets::valid_name` takes no leading dot).
const REFUSED: &str = ".not-a-picture";

/// The picture's own file, for the menu's Open, Copy, Save As and Show in
/// Finder: a web picture's downloaded copy, or a plain file name (one
/// path component, a picture's extension) that exists inside `assets/`.
/// Anything else in a note (a path with folders or `..`, an absolute path)
/// is no file of ours, so those rows are off.
pub fn file_of(src: &str) -> Option<PathBuf> {
    if is_remote(src) {
        return cached_in(&remote_dir(), src);
    }
    // The same rule as drawing it (`resolve`), and it must be there.
    let file = learning_skills_store::assets::path_in(&crate::persistence::assets_dir(), src)?;
    file.is_file().then_some(file)
}

#[cfg(test)]
thread_local! {
    /// What the menu would have opened (`open`) or shown in the Finder
    /// (`reveal`): tests launch nothing.
    pub static LAUNCHED: RefCell<Vec<(&'static str, PathBuf)>> = const { RefCell::new(Vec::new()) };
}

/// The file in its default app.
pub fn open_file(path: &Path) {
    launch("open", path);
}

/// The file, selected in a Finder window.
pub fn reveal(path: &Path) {
    launch("reveal", path);
}

fn launch(kind: &'static str, path: &Path) {
    #[cfg(test)]
    LAUNCHED.with(|l| l.borrow_mut().push((kind, path.to_path_buf())));
    #[cfg(not(test))]
    {
        let mut c = std::process::Command::new("/usr/bin/open");
        if kind == "reveal" {
            c.arg("-R");
        }
        // `--`: a name is never read as an option.
        if let Err(e) = c.arg("--").arg(path).spawn() {
            eprintln!("learning-skills-app: couldn't {kind} the picture: {e}");
        }
    }
}

/// The clipboard's kind for a picture file, by its extension.
pub fn clipboard_format(path: &Path) -> Option<gpui::ImageFormat> {
    use gpui::ImageFormat as F;
    Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => F::Png,
        "jpg" | "jpeg" => F::Jpeg,
        "gif" => F::Gif,
        "webp" => F::Webp,
        "svg" => F::Svg,
        "bmp" => F::Bmp,
        "tif" | "tiff" => F::Tiff,
        _ => return None,
    })
}

// ---- pictures on the web ----
//
// A block whose `src` is an http(s) URL keeps the URL; the picture is
// downloaded once, in the background, into `assets/remote/`, named by a
// hash of the URL. A cached file is used as it is.

/// Whether `src` is a picture on the web.
pub fn is_remote(src: &str) -> bool {
    let s = src.trim_start();
    let starts = |p: &str| s.len() > 8 && s.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p));
    starts("http://") || starts("https://")
}

/// The host of a web picture's URL, for the failed box.
pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host)
}

/// A hash of the URL that's the same in every build and on every run
/// (FNV-1a, 64 bits), for the cached file's name.
pub fn url_hash(url: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// The extension for a response's content type, if it's a taken one.
pub fn ext_for_content_type(ct: &str) -> Option<&'static str> {
    match ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "image/svg+xml" => Some("svg"),
        _ => None,
    }
}

pub(crate) fn remote_dir() -> PathBuf {
    crate::persistence::assets_dir().join("remote")
}

/// The downloaded copy of `url` in `dir`, if there is one.
pub fn cached_in(dir: &Path, url: &str) -> Option<PathBuf> {
    let h = url_hash(url);
    ["png", "jpg", "gif", "webp", "svg"].iter().map(|e| dir.join(format!("{h}.{e}"))).find(|p| p.is_file())
}

/// How long one download may take, connecting included.
const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Download `url` into `dir` as `<hash>.<ext>`: only png, jpeg, gif or
/// webp by its content type, at most `MAX_BYTES`, and the bytes checked
/// as `store_image` checks them. Written to a temporary name first, so a
/// broken download never looks cached.
pub fn download_into(dir: &Path, url: &str) -> Result<PathBuf, String> {
    let agent = ureq::AgentBuilder::new().timeout(FETCH_TIMEOUT).redirects(5).build();
    let resp = agent
        .get(url)
        // Who's asking, honestly: the app and its version, nothing more.
        .set("User-Agent", concat!("learning-skills-app/", env!("CARGO_PKG_VERSION")))
        .set("Accept", "image/png,image/jpeg,image/gif,image/webp,image/svg+xml")
        .fetch()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("the server answered {code}"),
            other => other.to_string(),
        })?;
    let ct = resp.header("Content-Type").unwrap_or("").to_string();
    let ext = ext_for_content_type(&ct).ok_or_else(|| format!("not a png, jpeg, gif, webp or svg ({ct})"))?;
    let max = max_bytes(ext);
    if let Some(n) = resp.header("Content-Length").and_then(|n| n.parse::<u64>().ok())
        && n > max
    {
        return Err(ImageError::TooBig(n, max).to_string());
    }
    let mut bytes = Vec::new();
    use std::io::Read;
    resp.into_reader().take(max + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max {
        return Err(ImageError::TooBig(bytes.len() as u64, max).to_string());
    }
    check_picture_as(&bytes, ext).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let dest = dir.join(format!("{}.{ext}", url_hash(url)));
    let tmp = dir.join(format!("{}.{}.part", url_hash(url), uuid::Uuid::new_v4().simple()));
    std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;
    Ok(dest)
}

/// A web picture, as the editor draws it.
pub enum Web {
    /// Downloaded: the file.
    Ready(PathBuf),
    Downloading,
    Failed,
    /// Not downloaded: "Load pictures from the web" is off.
    Off,
}

#[derive(Default)]
struct Fetch {
    failed: bool,
    waiters: Vec<WeakEntity<Editor>>,
}

thread_local! {
    /// Web pictures being downloaded, or that failed (until Retry or the
    /// next start). One entry, so one download, per URL.
    static FETCHES: RefCell<HashMap<String, Fetch>> = RefCell::new(HashMap::new());
    /// "Load pictures from the web" (Settings › Privacy). Set at start and
    /// when it's changed, on the app's thread.
    static WEB_PICTURES: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

pub fn set_web_pictures(on: bool) {
    WEB_PICTURES.with(|w| w.set(on));
}

pub fn web_pictures() -> bool {
    WEB_PICTURES.with(|w| w.get())
}

/// A download of `url` was started (or failed).
#[cfg(test)]
pub fn fetching(url: &str) -> bool {
    FETCHES.with(|f| f.borrow().contains_key(url))
}

/// The web picture `url`: its cached file, or a download started (at most
/// one per URL; the editor is notified when it ends), or a failure.
pub fn web(url: &str, cx: &mut Context<Editor>) -> Web {
    if let Some(p) = cached_in(&remote_dir(), url) {
        return Web::Ready(p);
    }
    if !web_pictures() {
        return Web::Off;
    }
    let me = cx.entity().downgrade();
    let start = FETCHES.with(|f| {
        let mut f = f.borrow_mut();
        match f.get_mut(url) {
            Some(e) if e.failed => None,
            Some(e) => {
                if !e.waiters.iter().any(|w| w == &me) {
                    e.waiters.push(me);
                }
                Some(false)
            }
            None => {
                f.insert(url.to_string(), Fetch { failed: false, waiters: vec![me] });
                Some(true)
            }
        }
    });
    match start {
        None => Web::Failed,
        Some(false) => Web::Downloading,
        Some(true) => {
            let url = url.to_string();
            cx.spawn(async move |_, cx| {
                let u = url.clone();
                let got = cx.background_executor().spawn(async move { download_into(&remote_dir(), &u) }).await;
                if let Err(e) = &got {
                    eprintln!("learning-skills-app: couldn't download {url}: {e}");
                }
                cx.update(|cx| {
                    let waiters = FETCHES.with(|f| {
                        let mut f = f.borrow_mut();
                        if got.is_ok() {
                            f.remove(&url).map(|e| e.waiters).unwrap_or_default()
                        } else {
                            f.get_mut(&url)
                                .map(|e| {
                                    e.failed = true;
                                    std::mem::take(&mut e.waiters)
                                })
                                .unwrap_or_default()
                        }
                    });
                    for w in waiters {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                });
            })
            .detach();
            Web::Downloading
        }
    }
}

/// Retry: forget `url`'s failure, so the next draw downloads it again.
pub fn retry(url: &str) {
    FETCHES.with(|f| {
        let mut f = f.borrow_mut();
        if f.get(url).is_some_and(|e| e.failed) {
            f.remove(url);
        }
    });
}

// ---- where pictures were drawn ----

/// Laid out each frame: every picture's box (for clicks, which land on the
/// whole picture, and for the drop line) and the text column's width (the
/// widest a picture is shown).
#[derive(Default)]
pub struct Geom {
    pub boxes: RefCell<HashMap<learning_skills_core::BlockId, gpui::Bounds<gpui::Pixels>>>,
    pub column: std::cell::Cell<f32>,
    /// A picture being resized and the width it has now (saved on release).
    pub live: std::cell::Cell<Option<(learning_skills_core::BlockId, f32)>>,
}

/// The narrowest a picture can be dragged to, in points.
pub const MIN_WIDTH: f32 = 80.;

/// A resize handle dragged from `from_x`: the width it started at and the
/// side (−1 left, 1 right). A centred picture grows on both sides, so the
/// width changes twice as fast as the pointer moves.
pub struct Resize {
    pub id: learning_skills_core::BlockId,
    pub from_x: f32,
    pub start: f32,
    pub dir: f32,
    pub max: f32,
}

impl Resize {
    /// The width with the pointer at `x`, between `MIN_WIDTH` and the
    /// column (or the column, if that's narrower than the minimum).
    pub fn width_at(&self, x: f32) -> f32 {
        let w = self.start + self.dir * (x - self.from_x) * 2.;
        w.clamp(MIN_WIDTH.min(self.max), self.max)
    }
}

pub type Geometry = std::rc::Rc<Geom>;

// ---- sizes ----

thread_local! {
    /// Pixel size per file, read once (again if the file changes).
    static DIMS: RefCell<HashMap<PathBuf, (SystemTime, Option<(u32, u32)>)>> = RefCell::new(HashMap::new());
    static PICS: RefCell<HashMap<PathBuf, Pic>> = RefCell::new(HashMap::new());
}

#[cfg(test)]
thread_local! {
    /// The files a size was read from on the main thread, and in the
    /// background.
    pub static MAIN_READS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    pub static BACKGROUND_READS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    /// Tests set how long sizes may be read for in a frame.
    pub static BUDGET: std::cell::Cell<Option<std::time::Duration>> = const { std::cell::Cell::new(None) };
    /// Tests: how long a background size read or decode takes, on the
    /// test clock (a slow disk, a large file), so they land mid-glide.
    pub static SLOW_READS: std::cell::Cell<Option<std::time::Duration>> = const { std::cell::Cell::new(None) };
    pub static SLOW_DECODES: std::cell::Cell<Option<std::time::Duration>> = const { std::cell::Cell::new(None) };
}

/// The file's change time, `None` if it's gone.
pub fn changed(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.modified().unwrap_or(SystemTime::UNIX_EPOCH))
}

/// `path`'s pixel size from its header, cached per path; `None` when it's
/// missing or unreadable.
pub fn dims(path: &Path) -> Option<(u32, u32)> {
    let Some(t) = changed(path) else {
        DIMS.with(|d| d.borrow_mut().remove(path));
        return None;
    };
    if let Some((at, size)) = known(path)
        && at == t
    {
        return size;
    }
    #[cfg(test)]
    MAIN_READS.with(|r| r.borrow_mut().push(path.to_path_buf()));
    // An SVG only from the helper: in the background, or `dims_within`.
    if is_svg(path) {
        return None;
    }
    let size = read_header(path);
    learn(path.to_path_buf(), t, size);
    size
}

/// What's known of `path`'s size, without looking at the file: its change
/// time then, and the size (`None`: no picture that can be read).
pub fn known(path: &Path) -> Option<(SystemTime, Option<(u32, u32)>)> {
    DIMS.with(|d| d.borrow().get(path).copied())
}

/// The file's there, and its size isn't known (or it changed since).
pub fn unread(path: &Path) -> bool {
    changed(path).is_some_and(|t| known(path).is_none_or(|(at, _)| at != t))
}

pub fn learn(path: PathBuf, t: SystemTime, size: Option<(u32, u32)>) {
    DIMS.with(|d| d.borrow_mut().insert(path, (t, size)));
}

/// `path`'s size from the file, off the main thread; `None` if it can't
/// be known now (the SVG helper is away), so nothing is learned.
pub fn read_size(path: &Path) -> Option<Option<(u32, u32)>> {
    #[cfg(test)]
    BACKGROUND_READS.with(|r| r.borrow_mut().push(path.to_path_buf()));
    if is_svg(path) {
        let t = changed(path)?;
        return svg_size(path, t, None).and_then(learned);
    }
    Some(read_header(path))
}

/// A picture's size from its header (never an SVG: those are measured by
/// the helper, `svg_size`).
fn read_header(path: &Path) -> Option<(u32, u32)> {
    image::ImageReader::open(path)
        .ok()
        .and_then(|r| r.with_guessed_format().ok())
        .and_then(|r| r.into_dimensions().ok())
        .filter(|&(w, h)| w > 0 && h > 0)
}

// ---- SVG sizes, from the SVG helper (2c) ----

type SvgAnswer = Result<(u32, u32), HelperError>;

/// One size being asked of the helper; whoever asks the same file at the
/// same change time waits for it instead of asking again.
#[derive(Default)]
struct Asked {
    answer: Mutex<Option<SvgAnswer>>,
    came: std::sync::Condvar,
}

/// The sizes being asked, or answered (a size or a bad file), by file and
/// change time.
type Asking = HashMap<(PathBuf, SystemTime), Arc<Asked>>;
static ASKING: Mutex<Option<Asking>> = Mutex::new(None);

/// The most answers ASKING keeps: past it, the answered ones go (a size
/// is learned by then, or asked again once), never one still being asked.
const ASKING_KEPT: usize = 4096;

/// One size for the sizes thread to ask: who asks, the file, and where
/// the answer goes.
type SizeAsk = (Arc<dyn SvgPictures>, PathBuf, Arc<Asked>);

/// The one thread that asks the helper for sizes, in turn. A slow file
/// (up to the helper's 10 s) holds up the sizes after it, never a frame.
static SIZER: std::sync::OnceLock<Mutex<std::sync::mpsc::Sender<SizeAsk>>> = std::sync::OnceLock::new();

fn sizer() -> std::sync::mpsc::Sender<SizeAsk> {
    SIZER
        .get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<SizeAsk>();
            std::thread::Builder::new()
                .name("svg-sizes".into())
                .spawn(move || {
                    for (pics, path, asked) in rx {
                        let answer = std::fs::read(&path).map_err(|e| HelperError::Bad(e.to_string())).and_then(|b| pics.size(&b));
                        *asked.answer.lock().unwrap_or_else(|e| e.into_inner()) = Some(answer);
                        asked.came.notify_all();
                    }
                })
                .expect("the SVG sizes thread");
            Mutex::new(tx)
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// The helper's answer for `path` as it was at `t`, waiting at most
/// `wait` (`None`: as long as it takes); `None` if it hasn't come yet.
/// One ask per file at a time; no lock is held while waiting but this
/// ask's own.
fn svg_size(path: &Path, t: SystemTime, wait: Option<Duration>) -> Option<SvgAnswer> {
    let key = (path.to_path_buf(), t);
    let (asked, new) = {
        let mut m = ASKING.lock().unwrap_or_else(|e| e.into_inner());
        let m = m.get_or_insert_with(HashMap::new);
        match m.get(&key) {
            Some(a) => (a.clone(), false),
            None => {
                if m.len() >= ASKING_KEPT {
                    m.retain(|_, a| a.answer.lock().unwrap_or_else(|e| e.into_inner()).is_none());
                }
                let a = Arc::new(Asked::default());
                m.insert(key.clone(), a.clone());
                (a, true)
            }
        }
    };
    if new && sizer().send((crate::svg::pictures(), path.to_path_buf(), asked.clone())).is_err() {
        ASKING.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(|m| m.remove(&key));
        return Some(Err(HelperError::Unavailable("the sizes thread is gone".into())));
    }
    let mut answer = asked.answer.lock().unwrap_or_else(|e| e.into_inner());
    let deadline = wait.map(|w| std::time::Instant::now() + w);
    while answer.is_none() {
        match deadline {
            None => answer = asked.came.wait(answer).unwrap_or_else(|e| e.into_inner()),
            Some(d) => {
                let left = d.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    return None;
                }
                answer = asked.came.wait_timeout(answer, left).unwrap_or_else(|e| e.into_inner()).0;
            }
        }
    }
    let got = answer.clone();
    drop(answer);
    // The helper away: the next ask is a new one. A size or a bad file
    // stays the answer for this file as it is (a few bytes each), so a
    // frame between this and its being learned doesn't ask again.
    if matches!(got, Some(Err(HelperError::Unavailable(_)))) {
        let mut m = ASKING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = m.as_mut()
            && m.get(&key).is_some_and(|a| Arc::ptr_eq(a, &asked))
        {
            m.remove(&key);
        }
    }
    got
}

/// What an answer teaches: the size, or no picture (a bad file); `None`
/// for the helper away, which says nothing about the file.
fn learned(a: SvgAnswer) -> Option<Option<(u32, u32)>> {
    match a {
        Ok(s) => Some(Some(s).filter(|&(w, h)| w > 0 && h > 0)),
        Err(HelperError::Bad(_)) => Some(None),
        Err(HelperError::Unavailable(_)) => None,
    }
}

/// On the main thread: `path`'s size known now, waiting for the SVG
/// helper at most `wait`. False if it isn't known yet (it's read in the
/// background then).
pub fn dims_within(path: &Path, wait: Duration) -> bool {
    if !is_svg(path) {
        dims(path);
        return true;
    }
    let Some(t) = changed(path) else {
        DIMS.with(|d| d.borrow_mut().remove(path));
        return true;
    };
    if known(path).is_some_and(|(at, _)| at == t) {
        return true;
    }
    #[cfg(test)]
    MAIN_READS.with(|r| r.borrow_mut().push(path.to_path_buf()));
    match svg_size(path, t, Some(wait)).and_then(learned) {
        Some(size) => {
            learn(path.to_path_buf(), t, size);
            true
        }
        None => false,
    }
}

// ---- decoding ----

/// One file's decoded picture: the one on screen (with the width it was
/// decoded at, the file's change time, and when it first appeared, for
/// the fade), the width being decoded, and a failure (for that change
/// time).
#[derive(Default)]
struct Pic {
    ready: Option<(u32, SystemTime, Arc<RenderImage>)>,
    appeared: Option<std::time::Instant>,
    loading: Option<u32>,
    failed: Option<SystemTime>,
    waiters: Vec<WeakEntity<Editor>>,
    /// When it was last shown or preloaded (`TICK`): the longest ago go
    /// first.
    wanted: u64,
    /// It was on screen once: coming back, it doesn't fade in again.
    seen: bool,
    /// Drawings tried in a row while the SVG helper was away.
    away: u32,
    /// The view whose width `ready` was decoded at, and the view the
    /// decode under way is for: another view showing it narrower draws
    /// that copy scaled down (a link preview over its note).
    ready_for: Option<EntityId>,
    loading_for: Option<EntityId>,
}

pub enum Shown {
    /// Decoded, and how far its fade-in is (0 to 1).
    Ready(Arc<RenderImage>, f32),
    /// Not decoded yet: draw the placeholder.
    Loading,
    /// It has a size but won't decode.
    Failed,
}

/// How long a picture takes to fade in when it first comes.
pub const FADE: std::time::Duration = std::time::Duration::from_millis(120);

/// Device pixels to decode a picture shown `points` wide at `scale`:
/// rounded up to a step (`thumbs::STEPS`), so resizing the window
/// re-decodes now and then, not every frame, and the thumbnails on disk
/// come in few widths.
pub fn cap(points: f32, scale: f32) -> u32 {
    let px = points * scale.max(1.);
    if !px.is_finite() || px <= 0. {
        return 0;
    }
    super::thumbs::step(px.ceil() as u32)
}

/// A decode waiting for its turn: visible pictures before preloads.
struct Job {
    path: PathBuf,
    cap: u32,
    t: SystemTime,
    /// The view it's decoded for.
    who: EntityId,
}

thread_local! {
    static VISIBLE: RefCell<std::collections::VecDeque<Job>> = RefCell::new(Default::default());
    static AHEAD: RefCell<std::collections::VecDeque<Job>> = RefCell::new(Default::default());
    static RUNNING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Decodes at once: one core fewer than there are, so the editor stays
/// smooth (at least one).
fn max_running() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get()).saturating_sub(1).max(1)
}

/// Start what waits, visible pictures first, as far as `max_running`.
fn pump(cx: &mut App) {
    while RUNNING.with(|r| r.get()) < max_running() {
        let job = VISIBLE.with(|q| q.borrow_mut().pop_front()).or_else(|| AHEAD.with(|q| q.borrow_mut().pop_front()));
        let Some(Job { path, cap, t, who }) = job else { return };
        #[cfg(test)]
        DECODES.with_borrow_mut(|d| *d.entry(path.clone()).or_default() += 1);
        crate::scroll_trace::decode_started();
        RUNNING.with(|r| r.set(r.get() + 1));
        let thumbs = super::thumbs::dir();
        cx.spawn(async move |cx| {
            let p = path.clone();
            #[cfg(test)]
            if let Some(d) = SLOW_DECODES.get() {
                cx.background_executor().timer(d).await;
            }
            let decoded = cx.background_executor().spawn(async move { decode(&p, cap, t, &thumbs) }).await;
            cx.update(|cx| {
                RUNNING.with(|r| r.set(r.get().saturating_sub(1)));
                finish(&path, cap, t, who, decoded, cx);
                pump(cx);
            });
        })
        .detach();
    }
}

/// Ask for `path` at `cap`: `true` if it's ready at that width (or
/// can't be). A visible picture jumps ahead of the preloads (and takes a
/// preload of itself with it).
///
/// Widths are device pixels (`cap`), so a narrower view on a 2× screen
/// isn't taken for a narrower picture. A copy at least as wide, decoded
/// for another view, serves `who` as it is; a view whose own picture got
/// narrower decodes the narrower width, which replaces it.
fn request(path: &Path, cap: u32, t: SystemTime, visible: bool, who: EntityId, waiter: Option<WeakEntity<Editor>>) -> bool {
    let start = PICS.with(|p| {
        let mut p = p.borrow_mut();
        let e = p.entry(path.to_path_buf()).or_default();
        if e.failed == Some(t) {
            return None;
        }
        let ok = e.ready.as_ref().is_some_and(|(c, at, _)| *at == t && (*c == cap || (*c > cap && e.ready_for != Some(who))));
        if ok {
            return None;
        }
        // A wider one on its way for another view: that one, then.
        if e.loading.is_some_and(|c| c > cap) && e.loading_for != Some(who) {
            if let Some(w) = waiter
                && !e.waiters.iter().any(|x| x == &w)
            {
                e.waiters.push(w);
            }
            return Some(false);
        }
        if let Some(w) = waiter
            && !e.waiters.iter().any(|x| x == &w)
        {
            e.waiters.push(w);
        }
        let start = e.loading != Some(cap);
        if start {
            e.loading = Some(cap);
            e.loading_for = Some(who);
        }
        Some(start)
    });
    match start {
        None => true,
        Some(true) => {
            let job = Job { path: path.to_path_buf(), cap, t, who };
            if visible { VISIBLE.with(|q| q.borrow_mut().push_back(job)) } else { AHEAD.with(|q| q.borrow_mut().push_back(job)) }
            false
        }
        Some(false) => {
            if visible {
                // waiting as a preload: now it's wanted on screen
                let moved = AHEAD.with(|q| {
                    let mut q = q.borrow_mut();
                    let i = q.iter().position(|j| j.path == path && j.cap == cap)?;
                    q.remove(i)
                });
                if let Some(j) = moved {
                    VISIBLE.with(|q| q.borrow_mut().push_front(j));
                }
            }
            false
        }
    }
}

/// The picture at `path` decoded `cap` device pixels wide (or less, if
/// it's smaller): ready, or being decoded in the background (the editor is
/// notified when it is). While another width decodes, the last one stays
/// on screen.
pub fn picture(path: &Path, cap: u32, cx: &mut Context<Editor>) -> Shown {
    let Some(t) = changed(path) else { return Shown::Failed };
    wanted(cx.entity_id(), path);
    let me = cx.entity().downgrade();
    request(path, cap, t, true, cx.entity_id(), Some(me));
    pump(cx);
    PICS.with(|p| {
        let p = p.borrow();
        let Some(e) = p.get(path) else { return Shown::Loading };
        match &e.ready {
            Some((_, _, img)) => {
                let fade = e.appeared.filter(|_| !crate::design::motion::reduced()).map_or(1., |at| (at.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.));
                Shown::Ready(img.clone(), fade)
            }
            None if e.failed == Some(t) => Shown::Failed,
            None => Shown::Loading,
        }
    })
}

/// Start decoding a picture about to scroll into view (no one waits for
/// it; it's ready when it gets there). Behind every visible one.
pub fn preload(path: &Path, cap: u32, editor: EntityId, cx: &mut App) {
    let Some(t) = changed(path) else { return };
    wanted(editor, path);
    request(path, cap, t, false, editor, None);
    pump(cx);
}

/// Another note: the preloads for the last one needn't happen.
pub fn forget_preloads() {
    AHEAD.with(|q| {
        for j in q.borrow_mut().drain(..) {
            PICS.with(|p| {
                if let Some(e) = p.borrow_mut().get_mut(&j.path)
                    && e.loading == Some(j.cap)
                {
                    e.loading = None;
                }
            });
        }
    });
}

/// The wait before a drawing is tried again after the SVG helper was
/// away `tries` times in a row: 2 s, 4 s, 8 s, 16 s, then 30 s.
fn away_wait(tries: u32) -> Duration {
    Duration::from_secs((1u64 << tries.clamp(1, 5)).min(30))
}

fn finish(path: &Path, cap: u32, t: SystemTime, who: EntityId, decoded: Result<RenderImage, Undrawn>, cx: &mut App) {
    let mut again = None;
    let (old, waiters, first) = PICS.with(|p| {
        let mut p = p.borrow_mut();
        let e = p.entry(path.to_path_buf()).or_default();
        if e.loading == Some(cap) {
            e.loading = None;
        }
        // Back after it was let go: there at once, no fade.
        let first = e.ready.is_none() && !e.seen;
        e.wanted = TICK.get();
        if e.loading.is_none() {
            e.loading_for = None;
        }
        // Narrower than a copy another view has: that copy stays.
        let narrower = e.ready.as_ref().is_some_and(|(c, at, _)| *at == t && *c > cap) && e.ready_for != Some(who);
        let old = match decoded {
            Ok(_) if narrower => None,
            Ok(img) => {
                if first {
                    e.appeared = Some(std::time::Instant::now());
                }
                e.seen = true;
                e.away = 0;
                e.ready_for = Some(who);
                e.ready.replace((cap, t, Arc::new(img))).map(|o| o.2)
            }
            Err(Undrawn::Bad) => {
                e.failed = Some(t);
                None
            }
            // The SVG helper away: not a broken picture. Asked again at
            // the next frame that wants it; no one is woken for it, so it
            // doesn't ask in a loop.
            Err(Undrawn::Away) => {
                e.away += 1;
                again = Some(away_wait(e.away));
                return (None, Vec::new(), false);
            }
        };
        (old, std::mem::take(&mut e.waiters), first)
    });
    // Tried again by itself, while it's still on screen, so it comes once
    // the helper is back.
    if let Some(wait) = again {
        let path = path.to_path_buf();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(wait).await;
            cx.update(|cx| {
                let shown = SHOWN.with_borrow(|s| s.values().any(|v| v.contains(&path)));
                let start = shown
                    && PICS.with_borrow_mut(|p| {
                        let e = p.entry(path.clone()).or_default();
                        let idle = e.ready.is_none() && e.failed != Some(t) && e.loading.is_none();
                        if idle {
                            e.loading = Some(cap);
                            e.loading_for = Some(who);
                        }
                        idle
                    });
                if start {
                    VISIBLE.with(|q| q.borrow_mut().push_back(Job { path, cap, t, who }));
                    pump(cx);
                }
            });
        })
        .detach();
    }
    // The texture of the size no longer shown is freed.
    if let Some(old) = old {
        cx.drop_image(old, None);
    }
    trim(limits().keep, cx);
    for w in &waiters {
        let _ = w.update(cx, |_, cx| cx.notify());
    }
    // A first appearance fades in: a frame now and then until it's done.
    if first && !waiters.is_empty() && !crate::design::motion::reduced() {
        cx.spawn(async move |cx| {
            let frame = std::time::Duration::from_millis(16);
            let mut left = FADE;
            while !left.is_zero() {
                cx.background_executor().timer(frame).await;
                left = left.saturating_sub(frame);
                let _ = cx.update(|cx| {
                    for w in &waiters {
                        let _ = w.update(cx, |_, cx| cx.notify());
                    }
                });
            }
        })
        .detach();
    }
}

// ---- letting go (picture-memory.md) ----

/// How much decoded pictures may hold: `keep` while any is on screen
/// (besides those in view and preloaded, which always stay), `idle` once
/// none has been for `after`.
#[derive(Clone, Copy)]
pub struct Limits {
    pub keep: u64,
    pub idle: u64,
    pub after: std::time::Duration,
}

const LIMITS: Limits = Limits { keep: 256 * 1024 * 1024, idle: 64 * 1024 * 1024, after: std::time::Duration::from_secs(10) };

#[cfg(test)]
thread_local! {
    /// Tests set smaller ones.
    pub static TEST_LIMITS: std::cell::Cell<Option<Limits>> = const { std::cell::Cell::new(None) };
    /// Decodes started, per file.
    pub static DECODES: RefCell<HashMap<PathBuf, usize>> = RefCell::new(HashMap::new());
}

fn limits() -> Limits {
    #[cfg(test)]
    if let Some(l) = TEST_LIMITS.get() {
        return l;
    }
    LIMITS
}

thread_local! {
    /// Each editor's pictures of its last frame: on screen and preloaded.
    /// An idle window draws nothing, so its pictures stay listed.
    static SHOWN: RefCell<HashMap<EntityId, std::collections::HashSet<PathBuf>>> = RefCell::new(HashMap::new());
    /// Counts frames, for `Pic::wanted`.
    static TICK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// No picture on screen: the timer to `Limits::idle`, then done until
    /// one is shown again.
    static IDLE: RefCell<Idle> = const { RefCell::new(Idle::Shown) };
}

enum Idle {
    Shown,
    Waiting(#[allow(dead_code)] Task<()>),
    Trimmed,
}

/// Editor `editor` draws a frame: the pictures it shows from now on.
pub fn frame_begins(editor: EntityId) {
    TICK.set(TICK.get() + 1);
    SHOWN.with_borrow_mut(|s| s.entry(editor).or_default().clear());
}

fn wanted(editor: EntityId, path: &Path) {
    SHOWN.with_borrow_mut(|s| s.entry(editor).or_default().insert(path.to_path_buf()));
    PICS.with_borrow_mut(|p| p.entry(path.to_path_buf()).or_default().wanted = TICK.get());
}

/// An editor is gone (its pane, tab or window closed): its pictures
/// aren't kept for it.
pub fn editor_gone(editor: EntityId, cx: &mut App) {
    SHOWN.with_borrow_mut(|s| s.remove(&editor));
    frame_done(cx);
}

fn any_shown() -> bool {
    SHOWN.with_borrow(|s| s.values().any(|v| !v.is_empty()))
}

/// After a frame: with no picture shown in any window, one timer; when it
/// ends (and still none is), down to `Limits::idle`. A picture shown
/// meanwhile stops it.
pub fn frame_done(cx: &mut App) {
    if any_shown() {
        IDLE.set(Idle::Shown);
        return;
    }
    if !IDLE.with_borrow(|i| matches!(i, Idle::Shown)) || held_bytes() <= limits().idle {
        return;
    }
    let after = limits().after;
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(after).await;
        cx.update(|cx| {
            if !any_shown() {
                trim(limits().idle, cx);
                IDLE.set(Idle::Trimmed);
            }
        });
    });
    IDLE.set(Idle::Waiting(task));
}

/// The files held decoded (tests).
#[cfg(test)]
pub fn held_paths() -> Vec<PathBuf> {
    PICS.with_borrow(|p| p.iter().filter(|(_, e)| e.ready.is_some()).map(|(k, _)| k.clone()).collect())
}

/// `path`'s drawing as held, its pixels as drawn (BGRA; tests).
#[cfg(test)]
pub fn ready_bytes_for_tests(path: &Path) -> Option<Vec<u8>> {
    PICS.with_borrow(|p| p.get(path).and_then(|e| e.ready.as_ref()).and_then(|(_, _, img)| img.as_bytes(0).map(<[u8]>::to_vec)))
}

/// Whether `path`'s drawing failed for its file as it is (tests).
#[cfg(test)]
pub fn failed_for_tests(path: &Path) -> bool {
    let t = changed(path);
    PICS.with_borrow(|p| p.get(path).is_some_and(|e| e.failed.is_some() && e.failed == t))
}

/// Everything known about `path` forgotten: its size and its drawing (tests).
#[cfg(test)]
pub fn forget_for_tests(path: &Path) {
    PICS.with_borrow_mut(|p| p.remove(path));
    DIMS.with(|d| d.borrow_mut().remove(path));
}

/// When `path` first appeared, for its fade (tests).
#[cfg(test)]
pub fn appeared(path: &Path) -> Option<std::time::Instant> {
    PICS.with_borrow(|p| p.get(path).and_then(|e| e.appeared))
}

/// The width `path` is held at (tests).
#[cfg(test)]
pub fn held_at(path: &Path) -> Option<u32> {
    PICS.with_borrow(|p| p.get(path).and_then(|e| e.ready.as_ref().map(|r| r.0)))
}

fn bytes_of(img: &RenderImage) -> u64 {
    (0..img.frame_count()).map(|i| img.size(i)).map(|s| s.width.0.max(0) as u64 * s.height.0.max(0) as u64 * 4).sum()
}

/// The bytes of every decoded picture held.
pub fn held_bytes() -> u64 {
    PICS.with_borrow(|p| p.values().filter_map(|e| e.ready.as_ref()).map(|(_, _, img)| bytes_of(img)).sum())
}

/// Down to `limit`: the pictures wanted longest ago go first, their
/// textures too. Never one shown or preloaded in any window, so if those
/// alone are over it, they all stay.
fn trim(limit: u64, cx: &mut App) {
    let mut total = held_bytes();
    if total <= limit {
        return;
    }
    let shown: std::collections::HashSet<PathBuf> = SHOWN.with_borrow(|s| s.values().flatten().cloned().collect());
    let gone: Vec<Arc<RenderImage>> = PICS.with_borrow_mut(|p| {
        let mut old: Vec<(u64, PathBuf)> = p
            .iter()
            .filter(|(path, e)| e.ready.is_some() && !shown.contains(*path))
            .map(|(path, e)| (e.wanted, path.clone()))
            .collect();
        old.sort();
        let mut gone = Vec::new();
        for (_, path) in old {
            if total <= limit {
                break;
            }
            if let Some((_, _, img)) = p.get_mut(&path).and_then(|e| e.ready.take()) {
                total = total.saturating_sub(bytes_of(&img));
                gone.push(img);
            }
        }
        gone
    });
    for img in gone {
        cx.drop_image(img, None);
    }
}

/// Decode `path` at `cap` pixels wide (if it's wider) as the BGRA frame
/// GPUI draws: from its thumbnail on disk if there is one, else decoded
/// whole (the image crate can't decode at a smaller size), scaled down,
/// and the thumbnail written for next time (in the background, after the
/// picture is on its way).
/// Why a picture wasn't drawn: a bad file (the broken box), or the SVG
/// helper away (asked again later).
#[derive(Debug)]
pub(crate) enum Undrawn {
    Bad,
    Away,
}

impl From<String> for Undrawn {
    fn from(_: String) -> Self {
        Undrawn::Bad
    }
}

fn decode(path: &Path, cap: u32, t: SystemTime, thumbs: &Path) -> Result<RenderImage, Undrawn> {
    if is_svg(path) {
        return decode_svg(path, cap);
    }
    let thumb = (cap > 0).then(|| super::thumbs::path_in(thumbs, path, t, cap));
    if let Some(img) = thumb.as_deref().and_then(super::thumbs::load) {
        return Ok(to_frame(img));
    }
    let img = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    if cap == 0 || img.width() <= cap {
        return Ok(to_frame(img.into_rgba8()));
    }
    let small = scale_down(img, cap)?;
    if thumb.is_some() {
        let (copy, dir, src) = (small.clone(), thumbs.to_path_buf(), path.to_path_buf());
        std::thread::spawn(move || {
            let _ = super::thumbs::store(&dir, &src, t, cap, &copy, super::thumbs::MAX_TOTAL);
        });
    }
    Ok(to_frame(small))
}

/// RGBA to the BGRA frame GPUI draws, in place.
fn to_frame(mut buf: image::RgbaImage) -> RenderImage {
    learning_skills_pictures::to_bgra(&mut buf);
    RenderImage::new(vec![image::Frame::new(buf)])
}

pub(crate) use learning_skills_pictures::scale_down;

/// An SVG drawn `cap` device pixels wide (the shown width at the
/// screen's scale), so it's sharp at any size; at twice its natural size
/// before the width is known.
/// By the SVG helper, off the main thread (2c).
fn decode_svg(path: &Path, cap: u32) -> Result<RenderImage, Undrawn> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let pics = crate::svg::pictures();
    let undrawn = |e| match e {
        HelperError::Bad(_) => Undrawn::Bad,
        HelperError::Unavailable(_) => Undrawn::Away,
    };
    let width = if cap > 0 { cap } else { pics.size(&bytes).map_err(undrawn)?.0.saturating_mul(2).max(1) };
    Ok(to_frame(pics.render(&bytes, width).map_err(undrawn)?))
}

#[cfg(test)]
mod tests {
    /// The table of SVG sizes asked doesn't grow without end: past its
    /// bound the answered ones go, and what's asked after still works.
    #[test]
    fn the_svg_sizes_asked_are_kept_to_a_bound() {
        let d = temp("asking");
        let t = std::time::SystemTime::UNIX_EPOCH;
        for i in 0..super::ASKING_KEPT + 500 {
            // No such file: answered at once, as a bad one.
            let p = d.join(format!("gone-{i}.svg"));
            assert!(matches!(super::svg_size(&p, t, None), Some(Err(super::HelperError::Bad(_)))));
        }
        let n = super::ASKING.lock().unwrap().as_ref().map_or(0, |m| m.len());
        assert!(n <= super::ASKING_KEPT, "{n} kept");
        assert!(matches!(super::svg_size(&d.join("gone-0.svg"), t, None), Some(Err(super::HelperError::Bad(_)))));
    }

    use super::{
        EXTS, ImageError, MAX_BYTES, cap, clean_name, decode_svg, ext_for_content_type, is_picture_name, store_file_in,
        store_image_in, store_svg_in,
    };
    use std::path::{Path, PathBuf};

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lsa-images-{name}-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A real 3×2 PNG.
    fn png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([200, 30, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn stores_a_real_png_under_a_cleaned_name() {
        let d = temp("png");
        let src = store_image_in(&d, &png(), "PNG", Some("holiday photo")).unwrap();
        assert!(src.ends_with("-holiday photo.png"), "{src}");
        assert_eq!(src.split('-').next().unwrap().len(), 8);
        assert_eq!(std::fs::read(d.join(&src)).unwrap(), png());
        // A pasted screenshot (no name): a uuid.
        let src = store_image_in(&d, &png(), "png", None).unwrap();
        assert_eq!(src.len(), 36 + 4, "{src}");
        // From a file: the name comes from it, the size is checked first.
        let f = d.join("from disk.png");
        std::fs::write(&f, png()).unwrap();
        assert!(store_file_in(&d, &f).unwrap().ends_with("-from disk.png"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_what_isnt_a_taken_picture() {
        let d = temp("refuse");
        // A text file renamed .png.
        assert_eq!(store_image_in(&d, b"just some text, honestly", "png", Some("notes")), Err(ImageError::NotAPicture));
        // A real picture with an extension the app doesn't take.
        assert_eq!(store_image_in(&d, &png(), "bmp", Some("x")), Err(ImageError::Format("bmp".into())));
        // A PNG named .jpg is still a picture the app takes.
        assert!(store_image_in(&d, &png(), "jpg", Some("x")).is_ok());
        // Too big, refused before anything is read further.
        let mut big = png();
        big.resize(MAX_BYTES as usize + 1, 0);
        assert_eq!(store_image_in(&d, &big, "png", Some("big")), Err(ImageError::TooBig(MAX_BYTES + 1, MAX_BYTES)));
        let f = d.join("big.png");
        std::fs::write(&f, &big).unwrap();
        assert!(matches!(store_file_in(&d, &f), Err(ImageError::TooBig(..))));
        // Nothing was written for the refused ones.
        let written = std::fs::read_dir(&d).unwrap().filter(|e| !e.as_ref().unwrap().file_name().to_string_lossy().starts_with("big")).count();
        assert_eq!(written, 1);
        assert!(EXTS.contains(&"webp") && EXTS.contains(&"gif"));
        let _ = std::fs::remove_dir_all(&d);
    }

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 80"><rect x="4" y="4" width="72" height="72" fill="none" stroke="black" stroke-width="3"/></svg>"#;

    #[test]
    fn an_svg_is_stored_and_its_size_read_from_the_view_box() {
        let d = temp("svg");
        // Picked or dropped: named like any picture.
        let f = d.join("figure.svg");
        std::fs::write(&f, SVG).unwrap();
        let src = store_file_in(&d, &f).unwrap();
        assert!(src.ends_with("-figure.svg"), "{src}");
        // Measured by the SVG helper (its in-process stand-in in tests).
        assert_eq!(super::read_size(&d.join(&src)), Some(Some((240, 80))));
        // From the agent: by content, so the same drawing is one file.
        let a = store_svg_in(&d, SVG.as_bytes()).unwrap();
        let b = store_svg_in(&d, SVG.as_bytes()).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.len(), 12 + 4, "{a}");
        assert_eq!(super::read_size(&d.join(&a)), Some(Some((240, 80))));
        // Pasted SVG and downloads are taken too.
        assert!(store_image_in(&d, SVG.as_bytes(), "svg", None).is_ok());
        assert_eq!(ext_for_content_type("image/svg+xml; charset=utf-8"), Some("svg"));
        assert!(is_picture_name(Path::new("x.SVG")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn broken_or_too_big_svg_is_refused() {
        let d = temp("svg-refuse");
        assert_eq!(store_image_in(&d, b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect", "svg", None), Err(ImageError::NotAPicture));
        assert_eq!(store_svg_in(&d, b"hello"), Err(ImageError::NotAPicture));
        // A PNG named .svg isn't an SVG.
        assert_eq!(store_image_in(&d, &png(), "svg", None), Err(ImageError::NotAPicture));
        let mut big = SVG.replace("</svg>", "<!--");
        big.push_str(&"x".repeat(crate::svg::MAX_SVG_BYTES as usize));
        big.push_str("--></svg>");
        let max = crate::svg::MAX_SVG_BYTES;
        assert_eq!(store_svg_in(&d, big.as_bytes()), Err(ImageError::TooBig(big.len() as u64, max)));
        assert_eq!(store_image_in(&d, big.as_bytes(), "svg", None), Err(ImageError::TooBig(big.len() as u64, max)));
        let f = d.join("big.svg");
        std::fs::write(&f, &big).unwrap();
        assert_eq!(store_file_in(&d, &f), Err(ImageError::TooBig(big.len() as u64, max)));
        assert_eq!(ImageError::TooBig(big.len() as u64, max).to_string(), "too big (2.0 MB; at most 2 MB)");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "only the big.svg written by the test");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_svg_is_drawn_at_the_width_shown() {
        let d = temp("svg-draw");
        let p = d.join(store_svg_in(&d, SVG.as_bytes()).unwrap());
        let img = decode_svg(&p, 768).unwrap();
        let size = img.size(0);
        assert_eq!((size.width.0, size.height.0), (768, 256));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn odd_names_are_made_safe() {
        assert_eq!(clean_name("a/b\\c:d"), "a-b-c-d");
        assert_eq!(clean_name("..hidden"), "hidden");
        assert_eq!(clean_name("tab\there\nnew"), "tab-here-new");
        assert_eq!(clean_name("截图 2026"), "截图 2026");
        assert_eq!(clean_name("🐱 cat"), "🐱 cat");
        assert_eq!(clean_name(&"x".repeat(200)).chars().count(), 80);
        assert_eq!(clean_name(&"图".repeat(200)).chars().count(), 80);
        let d = temp("names");
        for name in ["../../etc/passwd", "截图 2026-12-18", "🐱🐶", &"é".repeat(200), "/", ""] {
            let src = store_image_in(&d, &png(), "png", Some(name)).unwrap();
            // One file, inside the folder.
            assert!(!src.contains('/') && !src.contains('\\'), "{src}");
            assert!(d.join(&src).is_file(), "{src}");
            assert!(src.chars().count() <= 8 + 1 + 80 + 4 || src.len() == 40, "{src}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Serve `body` with `content_type` once on a local port; the URL.
    fn serve_once(content_type: &'static str, body: Vec<u8>) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(&body);
            }
        });
        format!("http://127.0.0.1:{port}/pics/cat.png?size=large")
    }

    /// A picture downloaded from the web names this app honestly, with
    /// its version, and nothing else about you.
    #[test]
    fn a_web_picture_is_asked_for_with_an_honest_user_agent() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
                let body = png();
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(&body);
            }
        });
        let dir = temp("user-agent");
        super::download_into(&dir, &format!("http://127.0.0.1:{port}/a.png")).unwrap();
        let request = rx.recv().unwrap();
        let ua: Vec<&str> = request.lines().filter(|l| l.to_ascii_lowercase().starts_with("user-agent:")).collect();
        assert_eq!(ua, [format!("User-Agent: learning-skills-app/{}", env!("CARGO_PKG_VERSION"))], "{request}");
        assert!(!request.contains("Mozilla"), "{request}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_with_accents_is_no_web_address() {
        use super::is_remote;
        assert!(!is_remote("\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}.png"));
        assert!(!is_remote("https:/\u{e9}\u{e9}.png"));
        assert!(is_remote("HTTPS://example.com/\u{e9}.png") && is_remote("http://x.nl/a.png"));
    }

    #[test]
    fn web_pictures_download_checked_under_a_stable_name() {
        use super::{cached_in, download_into, url_hash};
        let dir = temp("remote");
        let url = serve_once("image/png", png());
        let got = download_into(&dir, &url).unwrap();
        assert_eq!(got, dir.join(format!("{}.png", url_hash(&url))));
        assert_eq!(std::fs::read(&got).unwrap(), png());
        assert_eq!(cached_in(&dir, &url), Some(got));
        // Nothing half-written is left beside it.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // A web page, and text sent as a picture: refused, nothing cached.
        let page = serve_once("text/html; charset=utf-8", b"<html></html>".to_vec());
        assert!(download_into(&dir, &page).unwrap_err().contains("not a png"));
        let fake = serve_once("image/png", b"not a picture at all".to_vec());
        assert!(download_into(&dir, &fake).is_err());
        assert_eq!(cached_in(&dir, &fake), None);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn web_picture_names_and_types() {
        use super::{ext_for_content_type, host, is_remote, url_hash};
        // The same in every build: a fixed value, not a std hasher's.
        assert_eq!(url_hash("https://example.com/a.png"), url_hash("https://example.com/a.png"));
        assert_eq!(url_hash(""), "cbf29ce484222325");
        assert_ne!(url_hash("https://example.com/a.png"), url_hash("https://example.com/b.png"));
        assert_eq!(ext_for_content_type("image/jpeg"), Some("jpg"));
        assert_eq!(ext_for_content_type("IMAGE/PNG; charset=binary"), Some("png"));
        assert_eq!(ext_for_content_type("image/svg+xml"), Some("svg"));
        assert_eq!(ext_for_content_type("image/bmp"), None);
        assert_eq!(host("https://user@img.example.com:8080/x/y.png?q=1"), "img.example.com:8080");
        assert!(is_remote("https://a.b/c.png") && is_remote("HTTP://a.b/c.png"));
        assert!(!is_remote("cat.png") && !is_remote("/Users/x/cat.png") && !is_remote("https://"));
    }

    #[test]
    fn resizing_keeps_to_the_minimum_and_the_column() {
        use super::{MIN_WIDTH, Resize};
        let r = Resize { id: learning_skills_core::BlockId(1), from_x: 500., start: 300., dir: 1., max: 640. };
        // Both sides move: 10pt right is 20pt wider.
        assert_eq!(r.width_at(510.), 320.);
        assert_eq!(r.width_at(1000.), 640.);
        assert_eq!(r.width_at(0.), MIN_WIDTH);
        let left = Resize { dir: -1., ..r };
        assert_eq!(left.width_at(490.), 320.);
        // A column narrower than the minimum wins.
        let narrow = Resize { id: learning_skills_core::BlockId(1), from_x: 0., start: 60., dir: 1., max: 60. };
        assert_eq!(narrow.width_at(-100.), 60.);
    }

    /// Times one picture the old way (decode, `image` Triangle resize,
    /// a separate BGRA pass) and the new (decode, fast_image_resize, the
    /// swap on the small copy; then from its thumbnail). Run with
    /// `LSA_PIC=<png> cargo test --profile quick decode_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn decode_timing() {
        use std::time::Instant;
        let Ok(path) = std::env::var("LSA_PIC") else { return };
        let path = std::path::PathBuf::from(path);
        let cap = 1600;
        let runs = 5;
        let best = |f: &mut dyn FnMut() -> (u32, u32)| {
            let mut best = f64::MAX;
            let mut size = (0, 0);
            for _ in 0..runs {
                let t = Instant::now();
                size = f();
                best = best.min(t.elapsed().as_secs_f64() * 1000.);
            }
            (best, size)
        };
        let open = || image::ImageReader::open(&path).unwrap().with_guessed_format().unwrap().decode().unwrap();
        let (decode_only, full) = best(&mut || {
            let i = open();
            (i.width(), i.height())
        });
        let (old, old_size) = best(&mut || {
            let img = open().resize(cap, u32::MAX, image::imageops::FilterType::Triangle);
            let mut buf = img.into_rgba8();
            for px in buf.pixels_mut() {
                px.0.swap(0, 2);
            }
            buf.dimensions()
        });
        let (new, new_size) = best(&mut || {
            let small = super::scale_down(open(), cap).unwrap();
            let f = super::to_frame(small);
            let s = f.size(0);
            (s.width.0 as u32, s.height.0 as u32)
        });
        let dir = std::env::temp_dir().join(format!("lsa-timing-{}", std::process::id()));
        let t = std::fs::metadata(&path).unwrap().modified().unwrap();
        let small = super::scale_down(open(), cap).unwrap();
        let tw = Instant::now();
        let thumb = super::super::thumbs::store(&dir, &path, t, cap, &small, u64::MAX).unwrap();
        let write = tw.elapsed().as_secs_f64() * 1000.;
        let (from_thumb, _) = best(&mut || {
            let f = super::to_frame(super::super::thumbs::load(&thumb).unwrap());
            let s = f.size(0);
            (s.width.0 as u32, s.height.0 as u32)
        });
        let sample = super::scale_down(open(), cap).unwrap();
        let (swap, _) = best(&mut || {
            let f = super::to_frame(sample.clone());
            let s = f.size(0);
            (s.width.0 as u32, s.height.0 as u32)
        });
        println!("  of which the BGRA swap (with a copy) {swap:5.1} ms");
        let kb = std::fs::metadata(&thumb).unwrap().len() / 1024;
        let _ = std::fs::remove_dir_all(&dir);
        println!("picture {}x{} -> {cap} wide, best of {runs}:", full.0, full.1);
        println!("  decode only                        {decode_only:7.1} ms");
        println!("  before: decode + Triangle + swap   {old:7.1} ms  ({}x{})", old_size.0, old_size.1);
        println!("  after:  decode + SIMD CatmullRom   {new:7.1} ms  ({}x{})", new_size.0, new_size.1);
        println!("  after:  from the thumbnail         {from_thumb:7.1} ms  ({kb} KB, written in {write:.0} ms)");
    }

    #[test]
    fn decode_widths_come_in_steps() {
        assert_eq!(cap(100., 2.), 400);
        assert_eq!(cap(640., 2.), 1600);
        assert_eq!(cap(720., 2.), 1600);
        assert_eq!(cap(1100., 2.), 2400);
        assert_eq!(cap(0., 2.), 0);
    }
}
