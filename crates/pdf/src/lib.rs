//! A page of HTML printed to a paged PDF by macOS WebKit, offscreen
//! (export-pdf.md). The page reaches nothing, by four layers: the page's
//! own escaping and Content-Security-Policy (`format::html`), and here
//! JavaScript off, a navigation delegate that lets only the page itself
//! load, and a content rule list that blocks every URL but `data:` and the
//! page's own `about:blank`.
//!
//! A `Job` never blocks and never runs a nested run loop: start it on the
//! main thread, then `poll` it from the app's own loop (a timer) until it
//! says it's done. Its steps: the rule list compiled, the page loaded, the
//! pages printed into the file.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

/// The paper the pages are laid out on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paper {
    A4,
    Letter,
}

impl Paper {
    /// Points (1/72 inch), portrait.
    pub fn size(self) -> (f64, f64) {
        match self {
            Paper::A4 => (595.0, 842.0),
            Paper::Letter => (612.0, 792.0),
        }
    }
}

/// Where a job is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Working,
    Done,
    /// What went wrong, for the export's summary (no note text in it).
    Failed(String),
}

/// Every URL blocked, then `data:` and the page itself let through again.
pub const RULES: &str = r#"[
{"trigger":{"url-filter":".*"},"action":{"type":"block"}},
{"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}},
{"trigger":{"url-filter":"^about:blank$"},"action":{"type":"ignore-previous-rules"}}
]"#;
