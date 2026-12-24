//! The one list of assistants (local-ai.md §4): the same rows, in the
//! same order, in the panel's "Choose an assistant", in Settings › AI and
//! in the model menu. What's on this Mac first, then what goes over the
//! internet, each in alphabetical order; no "recommended", no badge but
//! "Installed" where it's found, and each says where the text goes.

use crate::app::Provider;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    OnThisMac,
    OverTheInternet,
}

impl Group {
    pub fn heading(self) -> &'static str {
        match self {
            Group::OnThisMac => "On this Mac",
            Group::OverTheInternet => "Over the internet",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub provider: Provider,
    pub name: &'static str,
    pub group: Group,
    /// Where the text goes.
    pub goes: &'static str,
    pub installed: bool,
}

/// Anthropic's page for training on personal plans.
pub const CLAUDE_PRIVACY_URL: &str = "https://claude.ai/settings/data-privacy-controls";
pub const CLAUDE_TRAINING: &str = "On personal Claude plans, chats may be used for training unless you turn that off.";
pub const CHOOSE: &str = "Choose an assistant";
/// Claude Code not signed in: above the others that are set up.
pub const OTHERS_READY: &str = "Or use an assistant that\u{2019}s set up:";
/// Claude Code not signed in, and no other set up.
pub const OTHERS_IN_SETTINGS: &str = "Other assistants are in Settings \u{2192} AI.";

/// What's found on this Mac, looked for in files only (no program run,
/// nothing asked over the network), so it's quick enough to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Found {
    pub claude: bool,
    pub ollama: bool,
    pub local: bool,
}

pub fn found() -> Found {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let path = std::env::var_os("PATH");
    Found {
        claude: crate::claude_bin::find_quick().is_some(),
        ollama: found_in(path.as_deref(), home.as_deref(), Path::new("/Applications"), &["ollama"], &["Ollama.app"]),
        local: found_in(path.as_deref(), home.as_deref(), Path::new("/Applications"), &["llama-server", "lms"], &["LM Studio.app"]),
    }
}

/// A program named one of `programs` in PATH's absolute folders or the
/// usual ones, or an app named one of `apps` in `applications` or
/// `~/Applications`.
pub(crate) fn found_in(path: Option<&std::ffi::OsStr>, home: Option<&Path>, applications: &Path, programs: &[&str], apps: &[&str]) -> bool {
    let mut dirs: Vec<std::path::PathBuf> = path.into_iter().flat_map(std::env::split_paths).filter(|d| d.is_absolute()).collect();
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(std::path::PathBuf::from));
    let program = dirs.iter().any(|d| programs.iter().any(|p| d.join(p).is_file()));
    let mut app_dirs = vec![applications.to_path_buf()];
    app_dirs.extend(home.map(|h| h.join("Applications")));
    program || app_dirs.iter().any(|d| apps.iter().any(|a| d.join(a).is_dir()))
}

/// The rows, in their order.
pub fn rows(found: Found) -> Vec<Row> {
    let mut rows = vec![
        Row {
            provider: Provider::Claude,
            name: "Claude Code",
            group: Group::OverTheInternet,
            goes: "The program is on this Mac; your text goes to Anthropic.",
            installed: found.claude,
        },
        Row {
            provider: Provider::Ollama,
            name: "Ollama",
            group: Group::OnThisMac,
            goes: "Your text stays on this Mac. With one of Ollama\u{2019}s cloud models, it goes to Ollama.",
            installed: found.ollama,
        },
        Row {
            provider: Provider::Local,
            name: crate::local_ai::ANY_NAME,
            group: Group::OnThisMac,
            goes: "LM Studio, llama.cpp or another program you run: your text goes to it, on this Mac.",
            installed: found.local,
        },
        // The owner's own build only; nothing to install.
        #[cfg(feature = "openrouter")]
        Row {
            provider: Provider::OpenRouter,
            name: "OpenRouter",
            group: Group::OverTheInternet,
            goes: "Your text goes to OpenRouter, and from there to the model\u{2019}s host.",
            installed: false,
        },
    ];
    rows.sort_by_key(|r| (r.group, r.name.to_lowercase()));
    rows
}

/// The assistants other than Claude Code that are set up, in the list's
/// order: Ollama and the AI on this Mac when found, OpenRouter (his build)
/// with a key typed.
pub fn others_ready(found: Found, openrouter_key: bool) -> Vec<Row> {
    let _ = openrouter_key;
    rows(found)
        .into_iter()
        .filter(|r| match r.provider {
            Provider::Ollama | Provider::Local => r.installed,
            #[cfg(feature = "openrouter")]
            Provider::OpenRouter => openrouter_key,
            Provider::Claude | Provider::Nobody => false,
        })
        .collect()
}

/// The key a row's selector ends in, as it's saved.
pub fn key(p: Provider) -> &'static str {
    match p {
        Provider::Claude => "claude",
        Provider::Ollama => "ollama",
        Provider::Local => "local",
        Provider::Nobody => "none",
        #[cfg(feature = "openrouter")]
        Provider::OpenRouter => "openrouter",
    }
}

/// The list, drawn: each group's heading, then its rows, `chosen` with a
/// check. A row is `{prefix}-{key}`; clicking it calls `pick`.
pub fn list<T: 'static>(
    prefix: &'static str,
    chosen: Provider,
    found: Found,
    cx: &mut gpui::Context<T>,
    pick: impl Fn(&mut T, Provider, &mut gpui::Window, &mut gpui::Context<T>) + Copy + 'static,
) -> gpui::AnyElement {
    use crate::design::{Pointer, color, shape};
    use gpui::prelude::FluentBuilder;
    use gpui::*;
    let small = || div().text_size(px(shape::ui_small())).line_height(px(16.)).text_color(color::muted_foreground());
    let mut out = div().flex().flex_col().gap(px(4.));
    let mut last = None;
    for row in rows(found) {
        if last != Some(row.group) {
            last = Some(row.group);
            out = out.child(small().pt(px(4.)).child(row.group.heading()));
        }
        let p = row.provider;
        let id = format!("{prefix}-{}", key(p));
        let sel = id.clone();
        let claude = (p == Provider::Claude).then(|| {
            small().child(
                div()
                    .id(SharedString::from(format!("{id}-privacy")))
                    .debug_selector(move || format!("{prefix}-claude-privacy"))
                    .child(format!("{CLAUDE_TRAINING} "))
                    .child(div().text_color(color::link()).cursor_control().hover(|d| d.underline()).child("Your Claude privacy settings"))
                    .on_click(|_, _, cx| cx.open_url(CLAUDE_PRIVACY_URL)),
            )
        });
        out = out.child(
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .w_full()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(shape::radius()))
                .border_1()
                .border_color(if p == chosen { color::link() } else { color::panel_hairline() })
                .cursor_control()
                .hover(|d| d.bg(color::sidebar_hover()))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .text_size(px(shape::ui_small()))
                        .text_color(color::foreground())
                        .child(row.name)
                        .when(row.installed, |d| d.child(div().debug_selector(move || format!("{prefix}-{}-installed", key(p))).text_color(color::muted_foreground()).child("Installed")))
                        .when(p == chosen, |d| d.child(div().text_color(color::muted_foreground()).child("\u{2713}"))),
                )
                .child(small().child(row.goes))
                .children(claude)
                .on_click(cx.listener(move |t, _, window, cx| pick(t, p, window, cx))),
        );
    }
    // Files he hands the AI (ai-read-files.md): the copy stays here; what
    // the AI reads of it goes as his text does. Its reply may name them.
    out = out.child(small().debug_selector(move || format!("{prefix}-files")).child(FILES_GO));
    out.into_any_element()
}

/// Where a file he hands the assistant goes, under the list.
pub const FILES_GO: &str = "Files you hand the assistant stay on this Mac; what it reads from them goes where your text goes.";

#[cfg(test)]
#[path = "assistants_tests.rs"]
mod app_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// On this Mac first, then over the internet; alphabetical in each.
    /// The ones that are set up, in the list's order: Ollama and the AI
    /// on this Mac when found, OpenRouter with a key; never Claude Code.
    #[test]
    fn the_others_are_the_ones_set_up() {
        let names = |f: Found, key: bool| others_ready(f, key).iter().map(|r| r.provider).collect::<Vec<_>>();
        assert_eq!(names(Found { claude: true, ollama: false, local: false }, false), vec![]);
        assert_eq!(names(Found { claude: true, ollama: true, local: false }, false), vec![Provider::Ollama]);
        assert_eq!(names(Found { claude: true, ollama: true, local: true }, false), vec![Provider::Local, Provider::Ollama]);
        #[cfg(feature = "openrouter")]
        assert_eq!(names(Found { claude: true, ollama: true, local: false }, true), vec![Provider::Ollama, Provider::OpenRouter]);
    }

    /// The not-signed-in card promises nothing not built: no own key.
    #[test]
    fn the_signed_out_words_offer_no_key() {
        for w in [OTHERS_READY, OTHERS_IN_SETTINGS] {
            assert!(!w.to_lowercase().contains("key"), "{w}");
        }
    }

    #[test]
    fn the_order_favours_nobody() {
        let r = rows(Found::default());
        let order: Vec<_> = r.iter().map(|r| (r.group, r.name)).collect();
        #[allow(unused_mut)]
        let mut want = vec![(Group::OnThisMac, "AI on this Mac"), (Group::OnThisMac, "Ollama"), (Group::OverTheInternet, "Claude Code")];
        // The owner's own build: OpenRouter after Claude Code, never installed.
        #[cfg(feature = "openrouter")]
        want.push((Group::OverTheInternet, "OpenRouter"));
        assert_eq!(order, want);
        assert!(r.iter().all(|r| !r.installed && !r.goes.is_empty()));
        // Installed changes nothing in the order.
        let all = rows(Found { claude: true, ollama: true, local: true });
        assert_eq!(all.iter().map(|r| r.provider).collect::<Vec<_>>(), r.iter().map(|r| r.provider).collect::<Vec<_>>());
        assert!(all.iter().all(|r| r.installed || r.name == "OpenRouter"));
    }

    #[test]
    fn found_looks_in_the_path_and_the_applications() {
        let dir = std::env::temp_dir().join(format!("lsk-assistants-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        struct Gone(std::path::PathBuf);
        impl Drop for Gone {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let t = Gone(dir);
        let t = &t;
        let bin = t.0.join("bin");
        let apps = t.0.as_path().join("Apps");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&apps).unwrap();
        let path = std::ffi::OsString::from(format!("{}:relative", bin.display()));
        let f = |progs: &[&str], a: &[&str]| found_in(Some(&path), Some(t.0.as_path()), &apps, progs, a);
        assert!(!f(&["zz-none"], &["Zz None.app"]));
        std::fs::write(bin.join("zz-prog"), "").unwrap();
        assert!(f(&["zz-prog"], &[]));
        std::fs::create_dir(apps.join("Zz.app")).unwrap();
        assert!(f(&[], &["Zz.app"]));
        std::fs::create_dir_all(t.0.as_path().join("Applications/Mine.app")).unwrap();
        assert!(f(&[], &["Mine.app"]), "~/Applications too");
    }
}
