//! Export as PDF, the app's side (export-pdf.md, step 4): pictures for a
//! page, the pages, and the export's run. Temp folders and made-up
//! libraries only; the printing itself is a stand-in here (WebKit's is
//! tested in crates/pdf).

use super::*;
use std::fs;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lsx-{}-pdf-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("assets")).unwrap();
    fs::create_dir_all(d.join("audio")).unwrap();
    d.canonicalize().unwrap()
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 251) as u8, (y % 241) as u8, 90]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// A data URI's picture, decoded: its size.
fn size_of(uri: &str) -> (u32, u32) {
    use base64::Engine as _;
    let (_, b64) = uri.split_once(";base64,").expect("base64");
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
    let img = image::load_from_memory(&bytes).unwrap();
    (img.width(), img.height())
}

#[test]
fn a_small_picture_goes_in_as_it_is_and_a_big_one_is_scaled_to_the_page() {
    let d = scratch("pictures");
    fs::write(d.join("assets/small.png"), png(300, 200)).unwrap();
    fs::write(d.join("assets/wide.png"), png(4000, 1000)).unwrap();
    let mut pics = Pictures::new(d.join("assets"), d.join("audio"));
    let small = pics.data_uri(d.join("assets/small.png").to_str().unwrap()).expect("embedded");
    assert!(small.starts_with("data:image/png;base64,"));
    assert_eq!(size_of(&small), (300, 200));
    let wide = pics.data_uri(d.join("assets/wide.png").to_str().unwrap()).expect("embedded");
    assert_eq!(size_of(&wide), (MAX_SIDE, 500), "the long side at most {MAX_SIDE}");
    assert_eq!(pics.left_out, 0);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn past_the_notes_limit_a_picture_is_left_out_and_counted() {
    let d = scratch("budget");
    fs::write(d.join("assets/a.png"), png(1500, 1500)).unwrap();
    let mut pics = Pictures::new(d.join("assets"), d.join("audio"));
    pics.budget = 1;
    assert!(pics.data_uri(d.join("assets/a.png").to_str().unwrap()).is_none(), "over the limit");
    assert_eq!(pics.left_out, 1);
    let _ = fs::remove_dir_all(&d);
}

/// Only a picture in the app's own `assets/`, as the Markdown export's
/// copies: a link in `assets/` leading out is never read, nor a file
/// elsewhere, nor a web picture (never fetched).
#[test]
fn a_picture_outside_the_apps_folders_is_never_read() {
    let d = scratch("outside");
    fs::create_dir_all(d.join("elsewhere")).unwrap();
    fs::write(d.join("elsewhere/secret.png"), png(10, 10)).unwrap();
    std::os::unix::fs::symlink(d.join("elsewhere/secret.png"), d.join("assets/link.png")).unwrap();
    let mut pics = Pictures::new(d.join("assets"), d.join("audio"));
    for src in [d.join("assets/link.png"), d.join("elsewhere/secret.png")] {
        assert!(pics.data_uri(src.to_str().unwrap()).is_none(), "{src:?} read");
    }
    assert!(pics.data_uri("https://example.com/a.png").is_none(), "nothing fetched");
    assert_eq!(pics.left_out, 0, "not left out for its size: never a picture here");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_drawing_goes_in_as_a_png_on_white() {
    let d = scratch("svg");
    fs::write(d.join("assets/fig.svg"), br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="red"/></svg>"#).unwrap();
    let mut pics = Pictures::new(d.join("assets"), d.join("audio"));
    let uri = pics.data_uri(d.join("assets/fig.svg").to_str().unwrap()).expect("drawn");
    assert!(uri.starts_with("data:image/png;base64,"), "never SVG on the page");
    assert_eq!(size_of(&uri), (80, 40), "at twice its size");
    let _ = fs::remove_dir_all(&d);
}

fn page_lib() -> (learning_skills_core::Library, learning_skills_core::DocId) {
    use learning_skills_core::format::markdown::from_markdown;
    let mut lib = learning_skills_core::Library::new();
    let root = lib.create_note("Trip", None).unwrap();
    let day = lib.create_note("Monday", Some(root)).unwrap();
    let s = lib.slug(day).unwrap().to_string();
    lib.get_mut(root).unwrap().blocks = from_markdown(&format!("See [[{s}|Monday]].\n\n![the lake](lake.png)"));
    lib.get_mut(day).unwrap().blocks = from_markdown("## Morning\n\nA walk.");
    (lib, root)
}

/// Each page: its note's HTML, links to the other PDFs as relative paths,
/// pictures as data. Made off the main thread.
#[test]
fn the_pages_link_to_each_other_and_carry_their_pictures() {
    let d = scratch("pages");
    fs::write(d.join("assets/lake.png"), png(20, 10)).unwrap();
    let (lib, root) = page_lib();
    let plan = plan_for(&lib, root, true, &|_| false, &d.join("assets"), &d.join("audio")).unwrap();
    let pages = pages(&plan, &d.join("assets"), &d.join("audio"));
    assert_eq!(plan.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["Trip.pdf", "Monday.pdf"]);
    assert!(pages[0].html.contains("href=\"Monday.pdf\""), "{}", pages[0].html);
    assert!(pages[0].html.contains("src=\"data:image/png;base64,"), "{}", pages[0].html);
    assert!(!pages[0].html.contains(d.to_str().unwrap()), "no path of this Mac on the page");
    assert!(pages[1].html.contains("Morning"));
    let _ = fs::remove_dir_all(&d);
}

/// A stand-in printer: writes a small file for each page, or fails at
/// one; Stop pressed after page `stop_after`; what the bar said while
/// each page printed.
#[derive(Default)]
struct Fake {
    fail_at: Option<usize>,
    stop_after: Option<usize>,
    progress: Option<std::sync::Arc<Progress>>,
    said: std::cell::RefCell<Vec<String>>,
}

impl Fake {
    fn failing(i: usize) -> Fake {
        Fake { fail_at: Some(i), ..Fake::default() }
    }
}

impl Printer for Fake {
    fn print(&self, i: usize, html: &str, out: &Path) -> Result<(), String> {
        if let Some(p) = &self.progress {
            self.said.borrow_mut().push(p.words());
        }
        if self.fail_at == Some(i) {
            return Err("WebKit said no".into());
        }
        fs::write(out, format!("%PDF {}", html.len())).map_err(|e| e.to_string())?;
        if self.stop_after == Some(i) {
            self.progress.as_ref().expect("its progress").stop();
        }
        Ok(())
    }
}

/// The run as the app's: pages made one at a time and printed.
fn run(plan: &Plan, picked: &Path, printer: &Fake, temp: &Path, progress: &Progress, d: &Path) -> Result<Option<crate::export_md::Summary>, String> {
    run_export(plan, picked, true, printer, temp, progress, &d.join("assets"), &d.join("audio"))
}

fn listing(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = walkdir(dir).into_iter().map(|p| p.strip_prefix(dir).unwrap().display().to_string()).collect();
    out.sort();
    out
}

fn walkdir(d: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walkdir(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// The pages are printed into a private folder of their own, then written
/// into the export; the private folder goes either way.
#[test]
fn a_tree_export_prints_each_page_and_leaves_no_temp_folder() {
    let d = scratch("run");
    let picked = d.join("picked");
    fs::create_dir_all(&picked).unwrap();
    let (lib, root) = page_lib();
    let plan = plan_for(&lib, root, true, &|_| false, &d.join("assets"), &d.join("audio")).unwrap();
    let temp = d.join("tmp");
    fs::create_dir_all(&temp).unwrap();
    let done = run(&plan, &picked, &Fake::default(), &temp, &Progress::new(plan.files.len()), &d).unwrap().expect("not stopped");
    assert_eq!(done.files, 2);
    assert_eq!(listing(&picked), ["Trip/Export summary.txt", "Trip/Monday.pdf", "Trip/Trip.pdf"]);
    assert!(fs::read_to_string(picked.join("Trip/Trip.pdf")).unwrap().starts_with("%PDF"));
    assert!(listing(&temp).is_empty() && fs::read_dir(&temp).unwrap().next().is_none(), "the private folder is gone");
    let _ = fs::remove_dir_all(&d);
}

/// A page that fails: nothing is left, in the picked folder or the
/// private one.
#[test]
fn a_failed_page_leaves_nothing() {
    let d = scratch("fails");
    let picked = d.join("picked");
    fs::create_dir_all(&picked).unwrap();
    let (lib, root) = page_lib();
    let plan = plan_for(&lib, root, true, &|_| false, &d.join("assets"), &d.join("audio")).unwrap();
    let temp = d.join("tmp");
    fs::create_dir_all(&temp).unwrap();
    let e = run(&plan, &picked, &Fake::failing(1), &temp, &Progress::new(plan.files.len()), &d).expect_err("failed");
    assert!(e.contains("WebKit said no"), "{e}");
    assert!(listing(&picked).is_empty(), "{:?}", listing(&picked));
    assert!(fs::read_dir(&temp).unwrap().next().is_none(), "the private folder is gone");
    let _ = fs::remove_dir_all(&d);
}

/// The private folder is this user's alone (0700), made new each time.
#[test]
fn the_private_folder_is_new_and_only_this_users() {
    use std::os::unix::fs::PermissionsExt;
    let d = scratch("private");
    let a = private_dir(&d).unwrap();
    let b = private_dir(&d).unwrap();
    assert_ne!(a, b, "a new one each time");
    assert_eq!(fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o700);
    let _ = fs::remove_dir_all(&d);
}

// Step 4b: one page at a time, "Exporting n of N…" with Stop, and never a
// half-written PDF.

/// Trip › Monday, Tuesday: three pages.
fn three() -> (learning_skills_core::Library, learning_skills_core::DocId) {
    let (mut lib, root) = page_lib();
    let tue = lib.create_note("Tuesday", Some(root)).unwrap();
    lib.get_mut(tue).unwrap().blocks = learning_skills_core::format::markdown::from_markdown("Rain.");
    (lib, root)
}

fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf, Plan) {
    let d = scratch(name);
    let (picked, temp) = (d.join("picked"), d.join("tmp"));
    fs::create_dir_all(&picked).unwrap();
    fs::create_dir_all(&temp).unwrap();
    let (lib, root) = three();
    let plan = plan_for(&lib, root, true, &|_| false, &d.join("assets"), &d.join("audio")).unwrap();
    assert_eq!(plan.files.len(), 3);
    (d, picked, temp, plan)
}

/// Stop after page 1 of 3: no PDF in the folder he picked, and no
/// temporary file or folder anywhere.
#[test]
fn stop_after_page_one_of_three_leaves_nothing() {
    let (d, picked, temp, plan) = setup("stop");
    let progress = std::sync::Arc::new(Progress::new(3));
    let fake = Fake { stop_after: Some(0), progress: Some(progress.clone()), ..Fake::default() };
    let r = run(&plan, &picked, &fake, &temp, &progress, &d).unwrap();
    assert!(r.is_none(), "stopped");
    assert_eq!(fake.said.borrow().len(), 1, "page 2 never printed");
    assert!(listing(&picked).is_empty(), "{:?}", listing(&picked));
    assert!(fs::read_dir(&temp).unwrap().next().is_none(), "no temp folder");
    let _ = fs::remove_dir_all(&d);
}

/// Stop as the last page is printed, before the files are written: the
/// same.
#[test]
fn stop_after_the_last_page_leaves_nothing() {
    let (d, picked, temp, plan) = setup("stop-last");
    let progress = std::sync::Arc::new(Progress::new(3));
    let fake = Fake { stop_after: Some(2), progress: Some(progress.clone()), ..Fake::default() };
    assert!(run(&plan, &picked, &fake, &temp, &progress, &d).unwrap().is_none());
    assert!(listing(&picked).is_empty() && fs::read_dir(&temp).unwrap().next().is_none());
    let _ = fs::remove_dir_all(&d);
}

/// A failure on page 2 says so, which page and why, and leaves nothing.
#[test]
fn a_failure_on_page_two_says_so_and_leaves_nothing() {
    let (d, picked, temp, plan) = setup("fail-2");
    let e = run(&plan, &picked, &Fake::failing(1), &temp, &Progress::new(3), &d).expect_err("failed");
    assert_eq!(e, "Page 2 of 3 couldn\u{2019}t be made: WebKit said no");
    assert!(listing(&picked).is_empty() && fs::read_dir(&temp).unwrap().next().is_none());
    let _ = fs::remove_dir_all(&d);
}

/// The bar counts each page as it's printed, and its count reaches N.
#[test]
fn the_count_reaches_n() {
    let (d, picked, temp, plan) = setup("count");
    let progress = std::sync::Arc::new(Progress::new(3));
    let fake = Fake { progress: Some(progress.clone()), ..Fake::default() };
    let done = run(&plan, &picked, &fake, &temp, &progress, &d).unwrap().expect("done");
    assert_eq!(*fake.said.borrow(), ["Exporting 1 of 3\u{2026}", "Exporting 2 of 3\u{2026}", "Exporting 3 of 3\u{2026}"]);
    assert_eq!(progress.done(), 3);
    assert_eq!(done.files, 3);
    let _ = fs::remove_dir_all(&d);
}

/// A page made on its own is the page made among all of them: each is
/// made only when it's its turn.
#[test]
fn a_page_made_on_its_own_is_the_same() {
    let (d, _, _, plan) = setup("one-by-one");
    fs::write(d.join("assets/lake.png"), png(20, 10)).unwrap();
    let all = pages(&plan, &d.join("assets"), &d.join("audio"));
    let mut maker = PageMaker::new(&d.join("assets"), &d.join("audio"));
    assert_eq!(maker.page(&plan, 2).html, all[2].html);
    assert_eq!(maker.page(&plan, 0).html, all[0].html);
    let _ = fs::remove_dir_all(&d);
}

/// The bar is at the window's foot while an export runs, with Stop; Stop
/// stops the run; no export, no bar.
#[gpui::test]
fn the_bar_shows_while_it_runs_and_stop_stops_it(cx: &mut gpui::TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pdf-bar");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(crate::app::Workspace::new_in);
    cx.run_until_parked();
    assert!(cx.debug_bounds("pdf-export-bar").is_none(), "no export, no bar");
    let progress = std::sync::Arc::new(Progress::new(3));
    progress.step();
    assert_eq!(progress.words(), "Exporting 2 of 3\u{2026}");
    ws.update(cx, |ws, cx| {
        ws.pdf_export = Some(progress.clone());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("pdf-export-bar").is_some());
    let stop = cx.debug_bounds("pdf-export-stop").expect("Stop");
    cx.simulate_click(stop.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(progress.stopped());
}

/// A second export while one runs is refused, and the first's bar and
/// Stop stay; a run that ends clears only its own bar.
#[gpui::test]
fn a_second_export_while_one_runs_is_refused(cx: &mut gpui::TestAppContext) {
    let _dir = crate::persistence::TestDir::new("pdf-second");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        crate::editor::init(cx);
    });
    let (ws, cx) = cx.add_window_view(crate::app::Workspace::new_in);
    cx.run_until_parked();
    let first = std::sync::Arc::new(Progress::new(3));
    let second = std::sync::Arc::new(Progress::new(2));
    assert!(ws.update(cx, |ws, cx| ws.start_pdf_export(first.clone(), cx)));
    // Asked for from the menu: refused before any dialog.
    let id = ws.update(cx, |ws, cx| ws.shared.update(cx, |sh, _| sh.library.create_note("SYNC TEST pdf", None).unwrap()));
    ws.update_in(cx, |ws, window, cx| ws.export_pdf(id, false, window, cx));
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "said so");
    cx.simulate_prompt_answer("OK");
    // Started after its dialogs: refused too.
    assert!(!ws.update(cx, |ws, cx| ws.start_pdf_export(second.clone(), cx)));
    // The refused one ending doesn't take the first's bar.
    ws.update(cx, |ws, cx| ws.end_pdf_export(&second, cx));
    cx.run_until_parked();
    assert!(ws.read_with(cx, |ws, _| ws.pdf_export.as_ref().is_some_and(|p| std::sync::Arc::ptr_eq(p, &first))));
    assert!(cx.debug_bounds("pdf-export-stop").is_some(), "the first's Stop stays");
    ws.update(cx, |ws, cx| ws.end_pdf_export(&first, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("pdf-export-bar").is_none());
}

/// Stop pressed inside the write, after its first file: what it wrote
/// is taken back, and the private folder goes.
#[test]
fn stop_inside_the_write_leaves_nothing() {
    let (d, picked, temp, plan) = setup("stop-write");
    let dir = private_dir(&temp).unwrap();
    for i in 0..plan.files.len() {
        fs::write(printed(&dir, i), "%PDF").unwrap();
    }
    let progress = Progress::new(3);
    let asked = std::cell::Cell::new(0);
    let tick = || {
        asked.set(asked.get() + 1);
        if asked.get() == 3 {
            progress.stop();
        }
    };
    assert!(finish_with(&plan, &dir, &picked, true, &progress, &tick).unwrap().is_none(), "stopped");
    assert_eq!(asked.get(), 3, "stopped part-way, and asked no more");
    assert!(listing(&picked).is_empty(), "{:?}", listing(&picked));
    assert!(fs::read_dir(&temp).unwrap().next().is_none(), "no temp folder");
    let _ = fs::remove_dir_all(&d);
}
