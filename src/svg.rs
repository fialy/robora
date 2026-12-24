//! SVG pictures: checking, measuring and drawing them. The code (and its
//! tests) is in `learning_skills_pictures::svg`, shared with the store and
//! the hub.

pub use learning_skills_pictures::svg::on_white;
#[cfg(test)]
pub use learning_skills_pictures::svg::{MAX_SVG_BYTES, short_hash};

use learning_skills_pictures::helper::SvgPictures;
use std::sync::Arc;

/// Where the app measures and draws SVGs (2c): this program started again
/// as the helper. In tests, an in-process stand-in (tests' own files), or
/// one set by `set_pictures_for_tests`.
pub fn pictures() -> Arc<dyn SvgPictures> {
    #[cfg(test)]
    {
        TEST_PICTURES
            .with(|p| p.borrow().clone())
            .unwrap_or_else(|| Arc::new(learning_skills_pictures::svg::in_process::InProcess))
    }
    #[cfg(not(test))]
    learning_skills_pictures::helper::this_program()
}

/// Once a run, after the first window is drawn: the SVG helper started
/// in the background, so the first SVG doesn't wait for it (about 1.2 s
/// the first time a new build runs). Never on the main thread, and never
/// again: if it can't start, the first SVG asks, as before.
pub fn warm_after_launch(cx: &mut gpui::App) {
    thread_local! {
        static WARMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if WARMED.replace(true) {
        return;
    }
    let p = pictures();
    cx.background_executor().spawn(async move { p.warm() }).detach();
}

/// A pack's SVGs, checked by `pictures` (the helper): for reading a
/// downloaded pack and before publishing one. Call it off the main
/// thread; take `pictures()` on the main thread and move it along.
pub struct PackSvgs(pub Arc<dyn SvgPictures>);

impl learning_skills_packs::SvgCheck for PackSvgs {
    fn check_svg(&self, bytes: &[u8]) -> Result<(), learning_skills_packs::SvgProblem> {
        use learning_skills_pictures::helper::HelperError;
        use learning_skills_packs::SvgProblem;
        match self.0.size(bytes) {
            Ok(_) => Ok(()),
            Err(HelperError::Bad(e)) => Err(SvgProblem::Bad(e)),
            Err(HelperError::Unavailable(e)) => Err(SvgProblem::Unavailable(e)),
        }
    }
}

#[cfg(test)]
thread_local! {
    static TEST_PICTURES: std::cell::RefCell<Option<Arc<dyn SvgPictures>>> = const { std::cell::RefCell::new(None) };
}

/// Tests only: this thread's `pictures()` (`None`: the stand-in again).
#[cfg(test)]
pub fn set_pictures_for_tests(p: Option<Arc<dyn SvgPictures>>) {
    TEST_PICTURES.with(|t| *t.borrow_mut() = p);
}
