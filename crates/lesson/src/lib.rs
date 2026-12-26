//! A page saved from claude.ai (an artifact: one HTML file with its own
//! script), opened inside the app. The page is not trusted:
//!
//! - it loads itself and two font hosts, nothing else (`rules::CSP`,
//!   `rules::decide`), and what it stores is its own (`Saved`);
//! - the one thing it can ask of the app is a question to Claude, which
//!   the app puts to the person first (`Asker`).
//!
//! Three layers keep it off the network, as each leaves something open:
//! the page's policy, WebKit's rules (`rules::RULES`) and `dead_end`.
//!
//! `Page` (macOS) is the web view that shows it. What the page writes is
//! never made part of a script: it goes in and out as data.

mod answer;
mod asker;
mod rules;
mod saved;

#[cfg(target_os = "macos")]
mod dead_end;
#[cfg(target_os = "macos")]
mod mac;

pub use answer::value;
pub use asker::{Asker, Refusal, Step};
#[cfg(target_os = "macos")]
pub use dead_end::can_open;
#[cfg(target_os = "macos")]
pub use mac::{Ask, Page};
pub use saved::{LARGEST, Saved, check, is_made, line, made_name, name_in_link, title};

/// Whether what's typed in the page is being kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keeping {
    /// The page isn't up yet.
    #[default]
    Starting,
    Yes,
    /// It can't be: what was kept before is left as it is.
    No,
}
