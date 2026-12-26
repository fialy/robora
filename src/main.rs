use gpui::*;

mod account;
mod account_client;
mod breadcrumb;
mod assistants;
// Partly not called until the panel's chips (step 4b of ai-read-files.md
// takes this out).
mod attachments;
mod chat_files;
mod file_chips;
mod pdf;
mod claude_canary;
mod local_ai;
mod ai_activity;
mod ai_panel_header;
mod ai_ask;
mod ai_context;
mod ai_journal;
mod ai_undo_file;
mod ai_stop;
mod ai_lock;
mod ai_lock_ui;
mod keychain;
mod hub_key;
mod packs_download;
mod packs_mine;
mod packs_open;
mod google_sign_in;
mod web_auth;
mod packs_publish;
mod packs_ui;
mod packs_view;
mod agent_click;
mod agent_panel;
mod app;
mod camera_overlay;
mod chat;
mod chat_name;
mod context_menu;
mod claude_bin;
mod claude_health;
mod clip;
mod clip_name;
mod tries;
mod wave;
mod demo_turn;
mod design;
mod editor;
mod export_md;
mod export_md_menu;
mod export_pdf;
mod feedback;
mod focus;
mod fonts;
mod frame_log;
mod scroll_trace;
mod helper_check;
mod highlight;
mod svg;
mod move_picker;
mod move_undo;
mod tab_picker;
mod outline;
mod library_error;
mod reply_pictures;
mod list_keys;
mod live;
mod mcp;
mod md_import;
mod mcp_bridge;
mod ollama;
#[cfg(feature = "openrouter")]
mod openrouter;
mod save_health;
#[cfg(test)]
mod save_health_tests;
#[cfg(test)]
mod settings_save_tests;
mod persistence;
mod paste_pictures;
mod page_claude;
mod page_window;
mod this_mac;
mod phone;
mod ai_mark;
mod ask_about;
mod live_steps;
mod live_pause;
mod ai_relay;
mod timing;
#[cfg(test)]
mod test_ports;
#[cfg(test)]
mod test_keys;
mod moved_keys;
#[cfg(test)]
mod speed_library;
mod mic;
mod speech_model;
mod quiz;
mod recording;
mod voice_commands;
mod web_pages;
mod search_overlay;
mod session;
mod settings;
mod vault_import;
#[cfg(test)]
mod consistency_tests;
mod settings_overlay;
mod shortcuts;
#[cfg(test)]
mod shortcuts_tests;
mod shared;
mod divider;
mod sidebar;
mod sandbox;
#[cfg(test)]
mod name_tests;
#[cfg(test)]
mod title_dropped_tests;
#[cfg(test)]
mod losses_said_tests;
#[cfg(test)]
mod notices_wait_tests;
#[cfg(test)]
mod launch_notices_tests;
#[cfg(test)]
mod ai_undo_tests;
#[cfg(test)]
mod ai_undo_sync_tests;
#[cfg(test)]
mod phone_harness_tests;
#[cfg(test)]
mod hub_tls_tests;
#[cfg(test)]
mod delete_saves_tests;
#[cfg(test)]
mod link_save_tests;
#[cfg(test)]
mod table_frame_tests;
#[cfg(test)]
mod composer_menu_tests;
#[cfg(test)]
mod brand_words_tests;
#[cfg(test)]
mod focus_keys_tests;
#[cfg(test)]
mod divider_tests;
#[cfg(test)]
mod leader_keys_tests;
#[cfg(test)]
mod tree_moves_tests;
#[cfg(test)]
mod block_links_tests;
#[cfg(test)]
mod record_key_tests;
#[cfg(test)]
mod duplicate_lock_tests;
#[cfg(test)]
mod move_lock_tests;
#[cfg(test)]
mod pace_overlay_tests;
#[cfg(test)]
mod caret_on_open_tests;
#[cfg(test)]
mod tab_picker_tests;
#[cfg(test)]
mod outline_tests;
#[cfg(test)]
mod tab_focus_tests;
#[cfg(test)]
mod ask_selection_keys_tests;
#[cfg(test)]
mod pulled_cut_tests;
mod spelling;
mod spoken;
mod study;
mod subtree;
mod trash_panel;
mod trash_ui;
mod theme;
mod tabs;
mod tree_drag;
mod update_check;
mod video_line;
mod video_look;
mod video_window;
mod ui;
mod welcome;
mod window_list;

/// The app's ID, as in its Info.plist (`scripts/release.sh`, `scripts/bundle.sh`).
pub(crate) const APP_ID: &str = "io.github.fialy.robora";
/// The app's name in its menu (robora-rename.md).
const APP_NAME: &str = "Robora";

// The app menu's own items. Settings… is `settings_overlay::OpenSettings`;
// About opens Settings on its About section (the Workspace handles both).
actions!(app_menu, [About, Quit, Hide, HideOthers, ShowAll, Minimize, Zoom, SendFeedback]);

/// The menu bar: the app menu (About, Settings… ⌘,, Services, Hide, Quit),
/// File, Edit, Format, View, Go, Window and Help, as macOS apps have.
fn app_menu(cx: &mut App) {
    cx.set_quit_mode(quit_mode());
    // Anything unsaved is asked about first (`save_health`).
    cx.on_action(|_: &Quit, cx| crate::save_health::quit(cx));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| {
        if let Some(w) = cx.active_window() {
            let _ = w.update(cx, |_, window, _| window.minimize_window());
        }
    });
    cx.on_action(|_: &Zoom, cx| {
        if let Some(w) = cx.active_window() {
            let _ = w.update(cx, |_, window, _| window.zoom_window());
        }
    });
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
    cx.set_menus(menus(Shown::default()));
}

/// What's open, for the View menu's "Show …" or "Hide …".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    pub sidebar: bool,
    pub agent: bool,
    pub subtree: bool,
    pub study: bool,
    /// Deleted Notes is switched on (`trash_ui::on`): File lists it.
    pub trash: bool,
}

fn show_hide(open: bool, what: &str) -> String {
    format!("{} {what}", if open { "Hide" } else { "Show" })
}

/// The menus. Each item's shortcut is drawn from its action's key binding
/// (`app::init`), so the two can't disagree.
pub(crate) fn menus(shown: Shown) -> Vec<Menu> {
    use crate::app::{CloseTab, NewDoc, NewTab, NewWindow, NextTab, PreviousTab, ReopenClosedTab, ToggleAgent, ToggleSidebar, ToggleStudy, ToggleSubtree};
    use crate::app::{GoToLastTab, GoToTab1, GoToTab2, GoToTab3, GoToTab4, GoToTab5, GoToTab6, GoToTab7, GoToTab8};
    use crate::editor::{Bold, InlineCode, Italic, MoveBlockDown, MoveBlockUp, Strike, TurnBullet, TurnH1, TurnH2, TurnH3, TurnNumbered, TurnText, Underline};
    use crate::editor::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    use crate::settings_overlay::{OpenSettings, OpenShortcuts};
    vec![
        Menu::new(APP_NAME).items([
            MenuItem::action(format!("About {APP_NAME}"), About),
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(format!("Hide {APP_NAME}"), Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action(format!("Quit {APP_NAME}"), Quit),
        ]),
        Menu::new("File").items(
            [
                MenuItem::action("New Note", NewDoc),
                MenuItem::action("New Tab", NewTab),
                MenuItem::action("New Window", NewWindow),
                MenuItem::action("New Chat", crate::app::NewChat),
                MenuItem::action("Chat History", crate::app::ChatHistory),
                MenuItem::action("Find Packs…", crate::app::FindPacks),
                MenuItem::action("Import Markdown Files…", crate::md_import::ImportMarkdown),
            ]
            .into_iter()
            .chain(shown.trash.then(|| MenuItem::action("Deleted Notes…", crate::trash_panel::OpenDeletedNotes)))
            .chain([
            MenuItem::separator(),
            MenuItem::action("Move Note To…", crate::app::MoveNoteTo),
            MenuItem::action("Delete Note…", crate::app::DeleteNote),
            MenuItem::separator(),
            MenuItem::action("Close Tab", CloseTab),
            MenuItem::action("Close Window", crate::app::CloseWindow),
            MenuItem::action("Reopen Closed Tab", ReopenClosedTab),
            ]),
        ),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::action("Undo the Assistant\u{2019}s Last Change", crate::app::UndoAiAction),
            MenuItem::action("Stop the Assistant", crate::app::StopAi),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::action("Paste as Plain Text", crate::editor::PastePlain),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Find…", crate::editor::Find),
            MenuItem::separator(),
            MenuItem::action("Start or Stop Recording", crate::recording::ToggleRecording),
        ]),
        // The note's own: greyed out while the keys are elsewhere.
        Menu::new("Format").items([
            MenuItem::action("Bold", Bold),
            MenuItem::action("Italic", Italic),
            MenuItem::action("Underline", Underline),
            MenuItem::action("Strikethrough", Strike),
            MenuItem::action("Code", InlineCode),
            MenuItem::separator(),
            MenuItem::action("Text", TurnText),
            MenuItem::action("Heading 1", TurnH1),
            MenuItem::action("Heading 2", TurnH2),
            MenuItem::action("Heading 3", TurnH3),
            MenuItem::action("Bullet List", TurnBullet),
            MenuItem::action("Numbered List", TurnNumbered),
            MenuItem::separator(),
            MenuItem::action("Move Block Up", MoveBlockUp),
            MenuItem::action("Move Block Down", MoveBlockDown),
        ]),
        Menu::new("View").items([
            MenuItem::action(show_hide(shown.sidebar, "Sidebar"), ToggleSidebar),
            MenuItem::action(show_hide(shown.agent, "AI Panel"), ToggleAgent),
            MenuItem::action(show_hide(shown.subtree, "Notes Under This One"), ToggleSubtree),
            MenuItem::action("Outline", crate::app::ToggleOutline),
            MenuItem::action(show_hide(shown.study, "Study"), ToggleStudy),
            MenuItem::separator(),
            MenuItem::action("Go to Note", crate::app::FocusEditor),
            MenuItem::action("Go to AI Panel", crate::app::FocusAgent),
            MenuItem::action("Go to Sidebar", crate::app::FocusSidebar),
            MenuItem::action("Go to Notes Under This One", crate::app::FocusRightPanel),
        ]),
        Menu::new("Go").items([
            MenuItem::action("Back", crate::app::NavBack),
            MenuItem::action("Forward", crate::app::NavForward),
            MenuItem::separator(),
            MenuItem::action("Parent Note", crate::app::TreeParent),
            MenuItem::action("Child Note", crate::app::TreeChild),
            MenuItem::action("Previous Note", crate::app::TreePrevious),
            MenuItem::action("Next Note", crate::app::TreeNext),
            MenuItem::separator(),
            MenuItem::action("Search…", crate::app::OpenSearch),
            MenuItem::separator(),
            MenuItem::submenu(Menu::new("Go to Tab").items([
                MenuItem::action("Tab 1", GoToTab1),
                MenuItem::action("Tab 2", GoToTab2),
                MenuItem::action("Tab 3", GoToTab3),
                MenuItem::action("Tab 4", GoToTab4),
                MenuItem::action("Tab 5", GoToTab5),
                MenuItem::action("Tab 6", GoToTab6),
                MenuItem::action("Tab 7", GoToTab7),
                MenuItem::action("Tab 8", GoToTab8),
                MenuItem::action("Last Tab", GoToLastTab),
            ])),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Show Previous Tab", PreviousTab),
            MenuItem::action("Show Next Tab", NextTab),
            MenuItem::separator(),
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
            MenuItem::separator(),
            MenuItem::action("Close Window", crate::app::CloseWindow),
        ]),
        Menu::new("Help").items([MenuItem::action("Keyboard Shortcuts", OpenShortcuts), MenuItem::action("Send Feedback…", SendFeedback)]),
    ]
}

/// The main window's options: a flat surface with a transparent native title
/// bar on macOS/Windows. The app draws its own chrome and marks drag areas
/// via `ui::TitleBarExt::title_bar`.
pub(crate) fn main_window_options() -> WindowOptions {
    WindowOptions {
        window_background: theme::window_background(),
        app_id: Some(APP_ID.into()),
        titlebar: Some(TitlebarOptions {
            title: Some(sandbox::title(APP_NAME).into()),
            appears_transparent: cfg!(any(target_os = "macos", target_os = "windows")),
            traffic_light_position: Some(focus::lights_at()),
        }),
        window_min_size: Some(size(px(app::DOC_MIN_W), px(480.))),
        // AppKit does not drag from a transparent title bar: the app marks
        // its own drag areas and moves the window itself.
        app_owns_titlebar_drag: true,
        // GPUI caps a window at 30 fps in Low Power Mode unless told not
        // to; scrolling then stutters. It draws only when something
        // changes, so this costs nothing while idle.
        low_power_frame_interval: None,
        // The scroll bench keeps its rate behind other windows too, so
        // its numbers don't depend on what's in front (`frame_log`).
        inactive_frame_interval: if crate::frame_log::bench_on() { None } else { Some(std::time::Duration::from_micros(33_333)) },
        ..Default::default()
    }
}

/// The main window's options with its saved size, place and full screen
/// (`window.bounds`), on the screen it was on. A screen that's gone (an
/// unplugged monitor), or a place off it, puts it in the middle of the
/// main screen.
fn restored_window_options(cx: &App) -> WindowOptions {
    // The first window kept in the window list, or (before there was one)
    // the one window's own key.
    let first = persistence::read_meta(window_list::KEY).and_then(|v| window_list::first_place(&v));
    window_options_for(first.or_else(|| persistence::read_meta(session::WINDOW).as_deref().and_then(session::parse_window)), cx)
}

/// A window's options at `saved` (fitted to the screens there are now), or
/// the main window's own without one.
pub(crate) fn window_options_for(saved: Option<session::WindowPlace>, cx: &App) -> WindowOptions {
    let mut opts = main_window_options();
    let Some(saved) = saved else {
        return opts;
    };
    let frame = |d: &std::rc::Rc<dyn PlatformDisplay>| {
        let b = d.bounds();
        (0., 0., f32::from(b.size.width), f32::from(b.size.height))
    };
    let displays = cx.displays();
    let own = displays
        .iter()
        .find(|d| saved.display.is_some() && d.uuid().ok().map(|u| u.to_string()) == saved.display);
    let Some(main) = cx.primary_display().or_else(|| displays.first().cloned()) else { return opts };
    let screens: Vec<_> = own.iter().map(|d| frame(d)).collect();
    let w = session::fit_window(saved, &screens, frame(&main));
    opts.display_id = Some(own.map(|d| d.id()).unwrap_or_else(|| main.id()));
    let b = Bounds::new(point(px(w.x), px(w.y)), size(px(w.w), px(w.h)));
    opts.window_bounds = Some(if w.fullscreen { WindowBounds::Fullscreen(b) } else { WindowBounds::Windowed(b) });
    opts
}

fn main() {
    // The SVG helper (2c): before anything else, so it opens no library,
    // settings, window, Dock icon or log.
    learning_skills_pictures::helper::serve_if_helper();
    // The PDF helper (ai-read-files.md §2), the same way: one answer, out.
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.first().map(String::as_str) == Some(pdf::FLAG) {
            pdf::run_helper(&args[1..]);
        }
    }
    // A throwaway run's folder, before anything opens the library (the
    // MCP server Claude Code starts inherits it, so it finds that run).
    sandbox::init(&persistence::real_app_dir());
    // A panic leaves a report a tester can include in feedback.
    feedback::install_crash_log();
    let args: Vec<String> = std::env::args().collect();
    // `--camera-probe`: start the camera for 3 s and say what came of it
    // (run through the .app, so macOS's camera permission applies).
    if args.iter().any(|a| a == "--camera-probe") {
        camera_probe();
        return;
    }
    // `--print-claude-args <prompt>`: the typed turn's command, for the
    // canary script; a test run only.
    if args.iter().any(|a| a == claude_canary::FLAG) {
        claude_canary::run(&args);
    }
    // `--mcp-server` turns the binary into an MCP tool server over stdio.
    // Claude Code spawns us this way; everything else about the app is
    // skipped (no GPUI, no window, no bundle).
    // It holds no lock while it waits: each call goes to the running app,
    // or takes the lock for itself alone (`mcp::direct`).
    if args.iter().any(|a| a == "--mcp-server") {
        timing::mark("mcp.main");
        if let Err(e) = mcp::run() {
            eprintln!("mcp server exited: {e}");
            std::process::exit(1);
        }
        return;
    }
    // `--db <path>` points `--clean-thumbs` at another copy of the
    // library (the default is the app's own).
    let db = args
        .iter()
        .position(|a| a == "--db")
        .and_then(|i| args.get(i + 1))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(persistence::db_path);
    // `--sync-chats send|only-new`: switch chat sync on for the library
    // (`--db`, else the app's own), with the owner's answer about the
    // chats already there; the next launch converts. Only after his yes.
    if let Some(i) = args.iter().position(|a| a == "--sync-chats") {
        let Some(choice) = args.get(i + 1).and_then(|a| persistence::sync_chats_answer(a)) else {
            eprintln!("--sync-chats needs send or only-new");
            std::process::exit(2);
        };
        let written = persistence::open_at(&db).and_then(|c| learning_skills_store::write_meta_in(&c, persistence::SYNC_CHATS_KEY, choice.key()));
        match written {
            Ok(()) => println!("{}: chat sync on ({}); it converts at the next launch", db.display(), choice.key()),
            Err(e) => {
                eprintln!("--sync-chats: {e}");
                std::process::exit(1);
            }
        }
        std::process::exit(0);
    }
    // `--clean-thumbs [--dry-run]`: drop the pictures' thumbnails whose
    // picture is gone or has changed since.
    if args.iter().any(|a| a == "--clean-thumbs") {
        let dry_run = args.iter().any(|a| a == "--dry-run");
        let dir = db.with_file_name("assets").join(editor::thumbs::DIR);
        let c = editor::thumbs::clean(&dir, dry_run);
        let verb = if dry_run { "would remove" } else { "removed" };
        println!(
            "{}: {verb} {} thumbnail(s) ({:.1} MB), kept {}",
            dir.display(),
            c.removed,
            c.freed as f64 / 1e6,
            c.kept
        );
        std::process::exit(0);
    }

    // The app holds this while it runs (`persistence::hold_app_lock`),
    // waiting up to 2 s for an AI tool call made while it was closed.
    let _lock = mcp_bridge::hold_app_lock_waiting(&persistence::db_path(), std::time::Duration::from_secs(2));
    if _lock.is_none() {
        eprintln!("learning-skills-app: the library's lock is held elsewhere; opening anyway");
    }
    // Blocks of notes that no longer exist are only reported.
    persistence::report_orphans(&persistence::db_path());
    // Drawn reply SVGs that crashed runs left in the temporary folder.
    reply_pictures::sweep_at_launch();
    // Chat sync, if it was switched on (`--sync-chats`): off by default.
    persistence::sync_chats_at_start(&persistence::db_path());
    // An answer the last run never finished (a crash) says so, once.
    persistence::close_cut_turns();
    // The AI locks: the Mac's lists become synced marks, once (0a).
    ai_lock::move_lists_at_start(&persistence::db_path());
    // Then, once, the cut for notes a lock now holds (lock-holds-below.md).
    ai_lock_ui::read_rule_at_start(&persistence::db_path());
    // The AI's Undo list as it was kept (`ai-undo.db`).
    ai_journal::load_at_start();

    // Icons (`design::icon`) are compiled in and served from here.
    let app = gpui_platform::application().with_assets(design::icons::Assets);
    // "Open in Robora" links (a pack page's), from launch on.
    let links = packs_open::listen(&app);
    app.run(move |cx: &mut App| {
        fonts::init(cx);
        // macOS's "Reduce motion": no fades when it's on.
        design::motion::init();
        // GPUI's own: the Stop ring stands still too.
        cx.set_reduce_motion(design::motion::reduced());
        app::init(cx);
        moved_keys::init(cx);
        packs_ui::ask_at_launch(cx);
        editor::init(cx);
        // The AI's question redraws every window when it comes and goes.
        ai_ask::init(cx);
        app_menu(cx);
        // `cargo run` has no bundle, so no icon of its own: the Dock shows
        // the app's icon anyway (a .app gets it from its Info.plist).
        if let Some(icon) = std::env::current_exe().ok().and_then(|exe| dev_dock_icon(&exe, cfg!(debug_assertions))) {
            set_dock_icon(&icon);
        }
        let quiet = no_activate(std::env::var("LSKILLS_NO_ACTIVATE").ok().as_deref(), cfg!(debug_assertions), sandbox::on());
        cx.open_window(launch_options(restored_window_options(cx), quiet), |window, cx| {
            let ws = cx.new(|cx| app::Workspace::new_in(window, cx));
            // LSKILLS_DEMO_TURN=auto, in a test run: the demo sent by itself.
            demo_turn::send_after_launch(&ws, window, cx);
            // Once it's drawn: the SVG helper started in the background.
            window.on_next_frame(|_, cx| svg::warm_after_launch(cx));
            ws
        })
        .detach_and_log_err(cx);
        // Run with LSKILLS_NO_ACTIVATE=1 (`sandbox-run.sh`), a debug build
        // or any test run opens behind the window in front, so it doesn't
        // take your keys. The real app, in a quick or release build,
        // always comes forward.
        // sandbox-run.sh refuses a binary without this line in it.
        if quiet {
            eprintln!("learning-skills-app: stays behind (LSKILLS_NO_ACTIVATE)");
        } else {
            cx.activate(true);
        }
        packs_open::start(links, cx);
    });
}

/// The icon to put in the Dock for a run from `exe`: the repo's .icns, for
/// a debug build outside a .app only.
fn dev_dock_icon(exe: &std::path::Path, debug: bool) -> Option<std::path::PathBuf> {
    let bundled = exe.components().any(|c| c.as_os_str().to_string_lossy().ends_with(".app"));
    (debug && !bundled).then(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/AppIcon.icns"))
}

/// The Dock's icon for this run, from the .icns at `path` (nothing if it
/// can't be read).
#[cfg(target_os = "macos")]
fn set_dock_icon(path: &std::path::Path) {
    use objc2::AllocAnyThread as _;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::{MainThreadMarker, NSString};
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(image) = NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(&path.to_string_lossy())) else { return };
    // SAFETY: on the main thread (`mtm`), with a live image AppKit retains.
    unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&image)) };
}

#[cfg(not(target_os = "macos"))]
fn set_dock_icon(_: &std::path::Path) {}

/// Closing the last window (its close button, ⌘⇧W, ⌘W on the last tab)
/// quits, saving as ⌘Q does. A window-less app that a Dock click can't
/// bring back is a trap (owner, 2026-12-20). Other windows close alone:
/// they all share one `Shared`, so none is a second writer.
fn quit_mode() -> QuitMode {
    QuitMode::LastWindowClosed
}

/// The window's options for a launch that stays behind (`quiet`): shown,
/// but not focused, so it doesn't come forward either.
fn launch_options(opts: WindowOptions, quiet: bool) -> WindowOptions {
    WindowOptions { focus: !quiet, ..opts }
}

/// Whether to skip coming forward at launch: only with the variable set
/// to "1", and only in a debug build (`debug`) or a test run (`sandbox`).
/// A quick build has no debug assertions (it inherits release), so the
/// test run alone has to count: timing benches run quick builds.
fn no_activate(var: Option<&str>, debug: bool, sandbox: bool) -> bool {
    var == Some("1") && (debug || sandbox)
}

fn camera_probe() {
    use learning_skills_camera::{Camera, Event};
    let (tx, rx) = async_channel::bounded(64);
    let cam = Camera::start(tx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut frames = 0;
    while std::time::Instant::now() < end {
        match rx.try_recv() {
            Ok(Event::Started { name }) => println!("started: {name}"),
            Ok(Event::Failed(e)) => {
                println!("failed: {e}");
                break;
            }
            Ok(Event::Frame(f)) => {
                if frames == 0 {
                    println!("first frame: {}×{}", f.width, f.height);
                }
                frames += 1;
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
    println!("frames in 3 s: {frames}");
    drop(cam);
}

#[cfg(test)]
mod menu_tests {
    use super::{Shown, menus};
    use gpui::MenuItem;

    /// Each menu's items: (name, action) for the action items.
    fn items(menu: &str) -> Vec<(String, &'static str)> {
        items_with(menu, Shown::default())
    }

    fn items_with(menu: &str, shown: Shown) -> Vec<(String, &'static str)> {
        let m = menus(shown).into_iter().find(|m| m.name == menu).unwrap_or_else(|| panic!("no {menu} menu"));
        m.items
            .into_iter()
            .filter_map(|i| match i {
                MenuItem::Action { name, action, .. } => Some((name.to_string(), action.name())),
                _ => None,
            })
            .collect()
    }

    /// A debug run outside a bundle (`cargo run`) sets the Dock icon from
    /// the repo's .icns; a .app has its own, and a release build never
    /// reads a path from the machine it was built on.
    #[test]
    fn only_an_unbundled_debug_run_sets_the_dock_icon() {
        use std::path::Path;
        let dev = super::dev_dock_icon(Path::new("/repo/target/debug/learning-skills-app"), true).expect("a debug run gets one");
        assert!(dev.ends_with("assets/AppIcon.icns"));
        assert!(dev.is_file(), "the .icns is in the repo: {}", dev.display());
        assert_eq!(super::dev_dock_icon(Path::new("/Applications/learning-skills-app.app/Contents/MacOS/learning-skills-app"), true), None);
        assert_eq!(super::dev_dock_icon(Path::new("/repo/target/release/learning-skills-app"), false), None);
    }

    #[test]
    fn closing_the_one_window_quits() {
        assert!(matches!(super::quit_mode(), gpui::QuitMode::LastWindowClosed));
    }

    #[test]
    fn it_stays_behind_only_when_asked_in_a_debug_build_or_a_test_run() {
        use super::no_activate;
        for (debug, sandbox) in [(true, false), (false, true), (true, true), (false, false)] {
            assert!(!no_activate(None, debug, sandbox));
            assert!(!no_activate(Some("0"), debug, sandbox));
        }
        assert!(no_activate(Some("1"), true, false), "a debug build");
        // A quick or release build has no debug assertions: in a test run
        // (sandbox-run.sh, a timing bench) it stays behind all the same.
        assert!(no_activate(Some("1"), false, true), "a quick build's test run");
        assert!(!no_activate(Some("1"), false, false), "the real app always comes forward");
    }

    /// Staying behind needs the window unfocused too: GPUI opens a
    /// focused window with makeKeyAndOrderFront, which can bring a new app
    /// forward even without `cx.activate`.
    #[test]
    fn a_window_that_stays_behind_opens_unfocused() {
        let quiet = super::launch_options(super::main_window_options(), true);
        assert!(!quiet.focus, "behind: not focused");
        assert!(quiet.show, "still shown");
        assert!(super::launch_options(super::main_window_options(), false).focus, "a normal launch focuses");
    }

    #[test]
    fn the_menus_reach_their_actions() {
        let names: Vec<String> = menus(Shown::default()).into_iter().map(|m| m.name.to_string()).collect();
        assert_eq!(names, ["Robora", "File", "Edit", "Format", "View", "Go", "Window", "Help"]);
        let pairs = |v: &[(&str, &'static str)]| v.iter().map(|(n, a)| (n.to_string(), *a)).collect::<Vec<_>>();
        assert_eq!(
            items("File"),
            pairs(&[
                ("New Note", "workspace::NewDoc"),
                ("New Tab", "workspace::NewTab"),
                ("New Window", "workspace::NewWindow"),
                ("New Chat", "workspace::NewChat"),
                ("Chat History", "workspace::ChatHistory"),
                ("Find Packs…", "workspace::FindPacks"),
                ("Import Markdown Files…", "md_import::ImportMarkdown"),
                ("Move Note To…", "workspace::MoveNoteTo"),
                ("Delete Note…", "workspace::DeleteNote"),
                ("Close Tab", "workspace::CloseTab"),
                ("Close Window", "workspace::CloseWindow"),
                ("Reopen Closed Tab", "workspace::ReopenClosedTab"),
            ])
        );
        assert_eq!(
            items("View"),
            pairs(&[
                ("Show Sidebar", "workspace::ToggleSidebar"),
                ("Show AI Panel", "workspace::ToggleAgent"),
                ("Show Notes Under This One", "workspace::ToggleSubtree"),
                ("Outline", "workspace::ToggleOutline"),
                ("Show Study", "workspace::ToggleStudy"),
                ("Go to Note", "workspace::FocusEditor"),
                ("Go to AI Panel", "workspace::FocusAgent"),
                ("Go to Sidebar", "workspace::FocusSidebar"),
                ("Go to Notes Under This One", "workspace::FocusRightPanel"),
            ])
        );
        assert_eq!(items("Help"), pairs(&[("Keyboard Shortcuts", "settings_overlay::OpenShortcuts"), ("Send Feedback…", "app_menu::SendFeedback")]));
        assert_eq!(
            items("Window"),
            pairs(&[
                ("Show Previous Tab", "workspace::PreviousTab"),
                ("Show Next Tab", "workspace::NextTab"),
                ("Minimize", "app_menu::Minimize"),
                ("Zoom", "app_menu::Zoom"),
                ("Close Window", "workspace::CloseWindow"),
            ])
        );
        // Undo, Redo, the assistant's two, then Cut, Copy, Paste, Paste as
        // Plain Text, Select All, then Find…, then Start or Stop Recording.
        let edit = items("Edit");
        assert_eq!(edit.len(), 11);
        assert_eq!(edit[10], pairs(&[("Start or Stop Recording", "recording::ToggleRecording")])[0]);
        assert_eq!(edit[6..10], pairs(&[("Paste", "editor::Paste"), ("Paste as Plain Text", "editor::PastePlain"), ("Select All", "editor::SelectAll"), ("Find…", "editor::Find")])[..]);
        assert_eq!(
            edit[2..4],
            pairs(&[
                ("Undo the Assistant\u{2019}s Last Change", "workspace::UndoAiAction"),
                ("Stop the Assistant", "workspace::StopAi"),
            ])[..]
        );
    }

    /// Format and Go, item by item in their order; Go ends in the
    /// "Go to Tab" submenu.
    #[test]
    fn the_menus_format_and_go_list_their_items() {
        let pairs = |v: &[(&str, &'static str)]| v.iter().map(|(n, a)| (n.to_string(), *a)).collect::<Vec<_>>();
        assert_eq!(
            items("Format"),
            pairs(&[
                ("Bold", "editor::Bold"),
                ("Italic", "editor::Italic"),
                ("Underline", "editor::Underline"),
                ("Strikethrough", "editor::Strike"),
                ("Code", "editor::InlineCode"),
                ("Text", "editor::TurnText"),
                ("Heading 1", "editor::TurnH1"),
                ("Heading 2", "editor::TurnH2"),
                ("Heading 3", "editor::TurnH3"),
                ("Bullet List", "editor::TurnBullet"),
                ("Numbered List", "editor::TurnNumbered"),
                ("Move Block Up", "editor::MoveBlockUp"),
                ("Move Block Down", "editor::MoveBlockDown"),
            ])
        );
        assert_eq!(
            items("Go"),
            pairs(&[
                ("Back", "workspace::NavBack"),
                ("Forward", "workspace::NavForward"),
                ("Parent Note", "workspace::TreeParent"),
                ("Child Note", "workspace::TreeChild"),
                ("Previous Note", "workspace::TreePrevious"),
                ("Next Note", "workspace::TreeNext"),
                ("Search…", "workspace::OpenSearch"),
            ])
        );
        let go = menus(Shown::default()).into_iter().find(|m| m.name == "Go").unwrap();
        let tabs: Vec<Vec<(String, &'static str)>> = go
            .items
            .into_iter()
            .filter_map(|i| match i {
                MenuItem::Submenu(m) => {
                    assert_eq!(m.name, "Go to Tab");
                    Some(m.items.into_iter().filter_map(|i| match i {
                        MenuItem::Action { name, action, .. } => Some((name.to_string(), action.name())),
                        _ => None,
                    }).collect())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            tabs,
            [pairs(&[
                ("Tab 1", "workspace::GoToTab1"),
                ("Tab 2", "workspace::GoToTab2"),
                ("Tab 3", "workspace::GoToTab3"),
                ("Tab 4", "workspace::GoToTab4"),
                ("Tab 5", "workspace::GoToTab5"),
                ("Tab 6", "workspace::GoToTab6"),
                ("Tab 7", "workspace::GoToTab7"),
                ("Tab 8", "workspace::GoToTab8"),
                ("Last Tab", "workspace::GoToLastTab"),
            ])]
        );
    }

    /// Every action item of every menu, submenus included.
    fn all_items(items: Vec<MenuItem>, menu: &str, out: &mut Vec<(String, Box<dyn gpui::Action>)>) {
        for i in items {
            match i {
                MenuItem::Action { name, action, .. } => out.push((format!("{menu} \u{203a} {name}"), action)),
                MenuItem::Submenu(m) => {
                    let inner = format!("{menu} \u{203a} {}", m.name);
                    all_items(m.items, &inner, out)
                }
                _ => {}
            }
        }
    }

    /// The key the menu bar draws beside an item is the one `key_of`
    /// gives (a tooltip's, a pop-up row's): macOS's menu takes the first
    /// key bound whose context is a note's or none, else the first.
    #[gpui::test]
    fn the_menus_items_show_the_key_key_of_gives(cx: &mut gpui::TestAppContext) {
        let _dir = crate::persistence::TestDir::new("menu-keys");
        cx.update(|cx| {
            crate::app::init(cx);
            crate::editor::init(cx);
            let mut all = Vec::new();
            for m in menus(Shown { trash: true, ..Shown::default() }) {
                let name = m.name.to_string();
                all_items(m.items, &name, &mut all);
            }
            // As gpui's macOS menu builds its default context.
            let mut context = gpui::KeyContext::new_with_defaults(gpui::OperatingSystem::Mac);
            for part in ["Workspace", "Pane", "Editor"] {
                context.add(part);
            }
            let context = [context];
            let mut keyed = Vec::new();
            for (name, action) in &all {
                let keymap = cx.key_bindings();
                let keymap = keymap.borrow();
                let bound: Vec<&gpui::KeyBinding> = keymap.bindings_for_action(action.as_ref()).collect();
                let drawn = bound.iter().find(|b| b.predicate().is_none_or(|p| p.eval(&context))).or(bound.first());
                let drawn = drawn.map(|b| b.keystrokes().iter().map(|k| crate::shortcuts::mac(k.inner())).collect::<Vec<_>>().join(" "));
                let ours = crate::shortcuts::key_of(action.as_ref(), cx).map(|k| k.to_string());
                assert_eq!(drawn, ours, "{name}");
                if ours.is_some() {
                    keyed.push(name.as_str());
                }
            }
            // The new items that have a key today show one.
            for name in [
                "Format \u{203a} Bold", "Format \u{203a} Italic", "Format \u{203a} Underline", "Format \u{203a} Strikethrough", "Format \u{203a} Code",
                "Format \u{203a} Text", "Format \u{203a} Heading 1", "Format \u{203a} Heading 2", "Format \u{203a} Heading 3", "Format \u{203a} Bullet List",
                "Format \u{203a} Numbered List", "Format \u{203a} Move Block Up", "Format \u{203a} Move Block Down",
                "Go \u{203a} Back", "Go \u{203a} Forward", "Go \u{203a} Parent Note", "Go \u{203a} Child Note", "Go \u{203a} Previous Note", "Go \u{203a} Next Note",
                "Go \u{203a} Search…", "Go \u{203a} Go to Tab \u{203a} Tab 1", "Go \u{203a} Go to Tab \u{203a} Tab 8", "Go \u{203a} Go to Tab \u{203a} Last Tab",
                "Edit \u{203a} Find…", "Edit \u{203a} Paste as Plain Text",
            ] {
                assert!(keyed.contains(&name), "{name} shows no key");
            }
            // And the ones with none bound show none.
            for name in ["File \u{203a} Move Note To…", "File \u{203a} Delete Note…", "View \u{203a} Outline", "Help \u{203a} Keyboard Shortcuts"] {
                assert!(all.iter().any(|(n, _)| n == name), "{name} is in the menus");
                assert!(!keyed.contains(&name), "{name} has no key yet");
            }
        });
    }

    /// Help › Keyboard Shortcuts: Settings, on its Shortcuts page.
    #[gpui::test]
    fn the_menus_keyboard_shortcuts_opens_settings_on_shortcuts(cx: &mut gpui::TestAppContext) {
        use crate::settings_overlay::{SECTIONS, Section, SettingsHost};
        let (_dir, ws, _, cx) = crate::leader_keys_tests::open(cx, "menu-keyboard-shortcuts");
        assert!(!ws.read_with(cx, |ws, _| ws.settings().open));
        cx.dispatch_action(crate::settings_overlay::OpenShortcuts);
        cx.run_until_parked();
        let (open, section) = ws.read_with(cx, |ws, _| (ws.settings().open, SECTIONS[ws.settings().section]));
        assert!(open, "Settings is open");
        assert_eq!(section, Section::Shortcuts);
    }

    #[test]
    fn the_view_menu_says_show_or_hide_as_things_are() {
        let names = |shown| items_with("View", shown).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(
            names(Shown { sidebar: true, agent: false, subtree: true, study: false, trash: false }),
            ["Hide Sidebar", "Show AI Panel", "Hide Notes Under This One", "Outline", "Show Study", "Go to Note", "Go to AI Panel", "Go to Sidebar", "Go to Notes Under This One"]
        );
        assert_eq!(names(Shown { sidebar: true, agent: true, subtree: false, study: true, trash: false })[4], "Hide Study");
    }

    /// The shortcuts the menus show: the same keys as the workspace binds.
    #[gpui::test]
    fn the_view_and_file_items_show_their_shortcuts(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.bind_keys(crate::app::workspace_keys(cx));
            for (action, keys) in [
                (Box::new(crate::app::NewDoc) as Box<dyn gpui::Action>, "cmd-n"),
                (Box::new(crate::app::ToggleSidebar), "cmd-shift-l"),
                (Box::new(crate::app::FocusAgent), "cmd-j"),
                (Box::new(crate::app::FocusEditor), "cmd-0"),
                (Box::new(crate::app::FocusSidebar), "cmd-alt-l"),
                (Box::new(crate::app::FocusRightPanel), "cmd-alt-r"),
                (Box::new(crate::app::ToggleSubtree), "cmd-shift-r"),
                (Box::new(crate::app::NavBack), "cmd-["),
                (Box::new(crate::app::NavForward), "cmd-]"),
                (Box::new(crate::app::ToggleStudy), "cmd-\\"),
                (Box::new(crate::app::NewTab), "cmd-t"),
                (Box::new(crate::app::CloseTab), "cmd-w"),
                (Box::new(crate::app::ReopenClosedTab), "cmd-shift-t"),
                (Box::new(crate::app::NextTab), "ctrl-tab"),
                (Box::new(crate::app::NextTab), "cmd-shift-]"),
                (Box::new(crate::app::PreviousTab), "ctrl-shift-tab"),
                (Box::new(crate::app::PreviousTab), "cmd-shift-["),
                (Box::new(crate::app::GoToTab1), "cmd-1"),
                (Box::new(crate::app::GoToTab8), "cmd-8"),
                (Box::new(crate::app::GoToLastTab), "cmd-9"),
                (Box::new(crate::app::CloseWindow), "cmd-shift-w"),
                (Box::new(crate::app::NewWindow), "cmd-shift-n"),
            ] {
                let bound: Vec<String> = cx
                    .all_bindings_for_input(&[gpui::Keystroke::parse(keys).unwrap()])
                    .into_iter()
                    .map(|b| b.action().name().to_string())
                    .collect();
                assert!(bound.contains(&action.name().to_string()), "{keys}: {bound:?}");
            }
        });
    }
}

#[cfg(test)]
mod licence_tests;
#[cfg(test)]
mod third_party_tests;
