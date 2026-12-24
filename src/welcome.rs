//! The first run: a short tree of notes that explains the app, put in a
//! brand-new library once. `meta.welcome.seeded` remembers that the
//! library has been opened before (seeded or not), so a library that's
//! empty because its notes were deleted stays empty.

use learning_skills_core::format::markdown;
use learning_skills_core::{DocId, Library};
use rusqlite::Connection;

/// Set once a library has been opened: seeded, or found with notes.
pub const META_KEY: &str = "welcome.seeded";

/// A new library's first look, saved with the welcome notes: the right
/// panel ("Notes under this one") closed, since the Welcome note already
/// lists them, and the brand's look, Paper with Purpleheart (owner,
/// 2026-12-20). No assistant chosen (local-ai.md §4): the panel asks.
/// A library opened before keeps what it saved, and one that never saved
/// an assistant still has Claude Code.
pub const FIRST_RUN_META: [(&str, &str); 5] = [
    ("subtree.open", "0"),
    // The first-launch sign-in page asks this library, once.
    (crate::packs_ui::FIRST_RUN_KEY, "ask"),
    (crate::settings::THEME_KEY, "paper"),
    (crate::settings::ACCENT_KEY, "purpleheart"),
    (crate::settings::AI_PROVIDER_KEY, "none"),
];

/// The welcome notes: title, then the body in Markdown. `{n}` in a body
/// is a link to the n-th note (0 is "Welcome"); `{key:…}` is the key of
/// a command (`search.open`) or of an editor action (`editor::Undo`).
const NOTES: [(&str, &str); 6] = [
    (
        "Welcome",
        "Learn for yourself, not for the test. Write what you learn in your own words, and come back to it in study sessions.\n\n\
         Everything you write is kept on this Mac, in one file. Settings ({key:app.settings}) \u{2192} About shows where it is, and **Back up now** makes a dated copy next to it.\n\n\
         Start here:\n\n\
         - {1}\n\
         - {2}\n\
         - {3}\n\
         - {4}\n\
         - {5}\n\n\
         These notes are yours like any other: change them, move them, or delete them when you're done.",
    ),
    (
        "Writing and links",
        "Click anywhere in a note and type. Type / at the start of a line for headings, lists, to-dos, tables, code, pictures and audio.\n\n\
         To link to another note, type [[ and a few letters of its title, then pick it. A link opens its note; the note you linked to lists the notes that link to it. This one links back to {0}.\n\n\
         {key:search.open} searches every note. {key:editor::Undo} undoes, {key:editor::Redo} redoes.",
    ),
    (
        "The note tree",
        "Notes live in a tree in the sidebar: a note can have notes under it, like these under {0}.\n\n\
         - {key:note.new}, or the + in the tab row, makes a new note.\n\
         - Drag a note onto another to put it under that one.\n\
         - {key:panel.sidebar} shows or hides the sidebar; {key:panel.subtree} shows the notes under the open one.",
    ),
    (
        "Study sessions",
        "A study session keeps time while you work through your notes, and remembers which ones you opened.\n\n\
         - {key:study.session} starts a session, and pauses or resumes it.\n\
         - The clock in the title bar shows it running; click it to see the session.\n\
         - The Study tab in the sidebar (`{key:panel.study}`) lists your past sessions.",
    ),
    (
        "The AI panel",
        "{key:focus.agent} opens the AI panel. Ask about the open note, or have it find, write or make notes for you.\n\n\
         It works with an assistant you install yourself, in one of three ways:\n\n\
         On this Mac:\n\n\
         - **Another AI on this Mac**, such as LM Studio or llama.cpp: your text goes to that program, here.\n\
         - **Ollama**, from https://ollama.com, which runs a model on this Mac, and your text stays here. With one of Ollama\u{2019}s cloud models (marked \u{201C}Ollama\u{2019}s cloud\u{201D}), your text goes to Ollama.\n\n\
         Over the internet:\n\n\
         - **Claude Code**, from https://claude.com/claude-code (needs a Claude account). The program is on this Mac; your text goes to Anthropic.\n\n\
         None is chosen at first: the panel asks, and Settings \u{2192} AI changes it. If the one you chose isn't installed or isn't running, the panel says so and where to get it; nothing else in the app needs it.",
    ),
    (
        "Your iPhone",
        "The iPhone app keeps its own copy of your notes, and syncs with this Mac over your Wi-Fi.\n\n\
         To pair: click the iPhone button in the title bar, choose **Turn On**, then **Pair an iPhone\u{2026}**. On your iPhone, choose **Pair with my Mac** and type the code.",
    ),
];

/// A key as the notes are written, before any key is bound: a command's
/// first key in the table, an editor action's in the editor's list, and
/// Settings' own.
fn key(name: &str) -> Option<&'static str> {
    if name == "app.settings" {
        return Some(crate::settings_overlay::OPEN_KEY);
    }
    crate::editor::SHOWN_KEYS.iter().find(|s| s.action == name).and_then(|s| s.keys.first().copied()).or_else(|| crate::app::commands::default_key(name))
}

/// `body` with each `{key:…}` drawn as the menu bar draws it.
fn with_keys(body: &str) -> String {
    let mut parts = body.split("{key:");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (name, rest) = part.split_once('}').unwrap_or((part, ""));
        out.push_str(&key(name).map(crate::shortcuts::mac_typed).unwrap_or_default());
        out.push_str(rest);
    }
    out
}

/// The welcome tree, every note made by `Library::create_note`: "Welcome"
/// at the top, the others under it, linked from it.
pub fn welcome_library() -> Library {
    let mut lib = Library::new();
    let top = lib.create_note(NOTES[0].0, None).expect("top level");
    let mut ids: Vec<DocId> = vec![top];
    for (title, _) in &NOTES[1..] {
        ids.push(lib.create_note(*title, Some(top)).expect("under Welcome"));
    }
    let slugs: Vec<String> = ids.iter().map(|&id| lib.slug(id).unwrap_or_default().to_string()).collect();
    for (i, (_, body)) in NOTES.iter().enumerate() {
        let mut md = with_keys(body);
        for (n, slug) in slugs.iter().enumerate() {
            md = md.replace(&format!("{{{n}}}"), &format!("[[{slug}]]"));
        }
        let mut blocks = markdown::from_markdown(&md);
        let title_of = |s: &str| slugs.iter().position(|x| x == s).map(|n| NOTES[n].0.to_string());
        learning_skills_core::links::show_titles(&mut blocks, &title_of);
        if let Some(doc) = lib.get_mut(ids[i]) {
            doc.blocks = blocks;
        }
    }
    lib
}

/// The library in `conn`. A library opened for the first time with no
/// notes gets the welcome tree, saved at once. A library that can't be
/// read is an error: never seeded, never to be written to.
pub fn load_or_welcome_in(conn: &Connection) -> Result<Library, String> {
    let lib = learning_skills_store::read_library(conn).map_err(|e| e.to_string())?;
    let opened_before = learning_skills_store::read_meta_in(conn, META_KEY).is_some();
    if !lib.is_empty() || opened_before {
        if !opened_before {
            let _ = learning_skills_store::write_meta_in(conn, META_KEY, "1");
        }
        return Ok(lib);
    }
    let mut lib = welcome_library();
    match learning_skills_store::save_changes_in(conn, &mut lib, learning_skills_store::now()) {
        Ok(()) => {
            for (k, v) in FIRST_RUN_META {
                // An assistant already chosen stays chosen.
                if k == crate::settings::AI_PROVIDER_KEY && learning_skills_store::read_meta_in(conn, k).is_some() {
                    continue;
                }
                // Tests on a library of today (`TestDir::new`) keep Claude Code.
                #[cfg(test)]
                if k == crate::settings::AI_PROVIDER_KEY && crate::persistence::todays_library() {
                    continue;
                }
                let _ = learning_skills_store::write_meta_in(conn, k, v);
            }
            let _ = learning_skills_store::write_meta_in(conn, META_KEY, "1");
        }
        // Still shown, and saved with the next change; offered again next
        // launch if that never happens.
        Err(e) => eprintln!("learning-skills-app: saving the welcome notes failed: {e}"),
    }
    Ok(lib)
}

#[cfg(test)]
mod tests {
    use super::*;
    use learning_skills_core::links;

    /// With a model on this Mac the text stays here; with one of Ollama's
    /// cloud models it goes to Ollama (2m).
    #[test]
    fn the_welcome_says_where_ollama_s_text_goes() {
        let ai = NOTES.iter().find(|(t, _)| *t == "The AI panel").unwrap().1;
        assert!(!ai.contains("nothing sent away"), "{ai}");
        assert!(ai.contains("one of Ollama\u{2019}s cloud models"), "{ai}");
        assert!(ai.contains("goes to Ollama"), "{ai}");
    }

    /// The three ways, in the panel's order, none chosen first (§4).
    #[test]
    fn the_welcome_names_the_three_ways_in_order() {
        let ai = NOTES.iter().find(|(t, _)| *t == "The AI panel").unwrap().1;
        let at = |w: &str| ai.find(w).unwrap_or_else(|| panic!("{w}: {ai}"));
        assert!(at("On this Mac") < at("Another AI on this Mac"));
        assert!(at("Another AI on this Mac") < at("**Ollama**"));
        assert!(at("**Ollama**") < at("Over the internet") && at("Over the internet") < at("**Claude Code**"));
        assert!(ai.contains("None is chosen at first"));
    }

    /// A temporary library file (never the real one).
    struct TempDb(std::path::PathBuf);
    impl TempDb {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("lsk-welcome-{}-{name}.db", std::process::id()));
            let t = Self(p);
            t.clean();
            t
        }
        fn open(&self) -> Connection {
            crate::persistence::open_at(&self.0).unwrap()
        }
        fn clean(&self) {
            for ext in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{ext}", self.0.display()));
            }
        }
    }
    impl Drop for TempDb {
        fn drop(&mut self) {
            self.clean();
        }
    }

    fn all_ids(lib: &Library) -> Vec<DocId> {
        fn walk(lib: &Library, ids: &[DocId], out: &mut Vec<DocId>) {
            for &id in ids {
                out.push(id);
                walk(lib, lib.children(id), out);
            }
        }
        let mut out = Vec::new();
        walk(lib, lib.roots(), &mut out);
        out
    }

    fn titles(lib: &Library) -> Vec<String> {
        let mut out = Vec::new();
        for &r in lib.roots() {
            out.push(lib.get(r).unwrap().title.text.clone());
            for &c in lib.children(r) {
                out.push(format!("  {}", lib.get(c).unwrap().title.text));
            }
        }
        out
    }

    const TREE: [&str; 6] =
        ["Welcome", "  Writing and links", "  The note tree", "  Study sessions", "  The AI panel", "  Your iPhone"];

    #[test]
    fn a_new_library_gets_the_welcome_tree_once_with_uuid_slugs() {
        let db = TempDb::new("fresh");
        let lib = load_or_welcome_in(&db.open()).unwrap();
        assert_eq!(titles(&lib), TREE);
        for id in all_ids(&lib) {
            let slug = lib.slug(id).unwrap();
            assert!(uuid::Uuid::parse_str(slug).is_ok(), "not a UUID slug: {slug}");
        }
        // Saved: a second launch reads the same six, and seeds nothing more.
        let again = load_or_welcome_in(&db.open()).unwrap();
        assert_eq!(titles(&again), TREE);
        assert_eq!(again.len(), 6);
        let mut a: Vec<_> = all_ids(&lib).into_iter().map(|i| lib.slug(i).unwrap().to_string()).collect();
        let mut b: Vec<_> = all_ids(&again).into_iter().map(|i| again.slug(i).unwrap().to_string()).collect();
        a.sort();
        b.sort();
        assert_eq!(a, b);
    }

    #[test]
    fn the_welcome_notes_are_written_and_link_to_each_other() {
        let lib = welcome_library();
        let top = lib.roots()[0];
        let welcome = lib.get(top).unwrap();
        let linked: Vec<String> = welcome.blocks.iter().flat_map(|b| links::links_in(&b.text)).map(|l| l.note).collect();
        let children: Vec<String> = lib.children(top).iter().map(|&c| lib.slug(c).unwrap().to_string()).collect();
        assert_eq!(linked, children, "Welcome links to each note under it");
        for id in all_ids(&lib) {
            let d = lib.get(id).unwrap();
            let text: String = d.blocks.iter().map(|b| b.text.text.as_str()).collect::<Vec<_>>().join("\n");
            assert!(text.len() > 80, "{} is written", d.title.text);
            assert!(!text.contains('{'), "no placeholder left in {}", d.title.text);
            // Links show the note's title, not its UUID.
            for b in &d.blocks {
                for (r, m) in b.text.spans() {
                    if m.link.is_some() {
                        assert!(uuid::Uuid::parse_str(&b.text.text[r]).is_err(), "a link shows a UUID in {}", d.title.text);
                    }
                }
            }
        }
    }

    #[test]
    fn a_new_library_starts_with_the_right_panel_closed_and_an_old_one_keeps_its_own() {
        let meta = |c: &Connection| learning_skills_store::read_meta_in(c, "subtree.open");
        let fresh = TempDb::new("first-look");
        let conn = fresh.open();
        load_or_welcome_in(&conn).unwrap();
        assert_eq!(meta(&conn).as_deref(), Some("0"), "closed in a new library");
        // Opened by its owner since: the panel's state is theirs.
        learning_skills_store::write_meta_in(&conn, "subtree.open", "1").unwrap();
        load_or_welcome_in(&conn).unwrap();
        assert_eq!(meta(&conn).as_deref(), Some("1"));
        // A library with notes, never toggled: nothing written, so it keeps
        // the app's default (open).
        let old = TempDb::new("old-look");
        let conn = old.open();
        let mut lib = Library::new();
        lib.create_note("Mine", None);
        learning_skills_store::save_changes_in(&conn, &mut lib, 1).unwrap();
        load_or_welcome_in(&conn).unwrap();
        assert_eq!(meta(&conn), None);
    }

    /// A new library starts with no assistant; one of today, which never
    /// saved one, still has Claude Code, and nothing is written to it.
    #[test]
    fn a_new_library_starts_with_no_assistant_and_one_of_today_keeps_claude_code() {
        use crate::app::Provider;
        use crate::settings::Settings;
        let fresh = TempDb::new("no-assistant");
        let conn = fresh.open();
        load_or_welcome_in(&conn).unwrap();
        assert_eq!(Settings::load_in(&conn).provider, Provider::Nobody);
        // One chosen before the first look (none in the app today): kept.
        let chosen = TempDb::new("chosen-assistant");
        let c = chosen.open();
        learning_skills_store::write_meta_in(&c, crate::settings::AI_PROVIDER_KEY, "local").unwrap();
        load_or_welcome_in(&c).unwrap();
        assert_eq!(Settings::load_in(&c).provider, Provider::Local);
        // Chosen since: his.
        learning_skills_store::write_meta_in(&conn, crate::settings::AI_PROVIDER_KEY, "ollama").unwrap();
        load_or_welcome_in(&conn).unwrap();
        assert_eq!(Settings::load_in(&conn).provider, Provider::Ollama);
        let old = TempDb::new("old-assistant");
        let conn = old.open();
        let mut lib = Library::new();
        lib.create_note("Mine", None);
        learning_skills_store::save_changes_in(&conn, &mut lib, 1).unwrap();
        load_or_welcome_in(&conn).unwrap();
        assert_eq!(Settings::load_in(&conn).provider, Provider::Claude);
        assert_eq!(learning_skills_store::read_meta_in(&conn, crate::settings::AI_PROVIDER_KEY), None, "nothing written to it");
    }

    /// A new library starts in Paper (Heartwood dark) with Purpleheart
    /// (owner, 2026-12-20); one opened before keeps what it saved, and one
    /// that never saved a look reads as Classic and Purple.
    #[test]
    fn a_new_library_starts_in_paper_and_purpleheart_and_an_old_one_keeps_its_look() {
        use crate::settings::theme_in;
        use crate::theme::{Accent, Theme};
        let fresh = TempDb::new("brand-look");
        let conn = fresh.open();
        load_or_welcome_in(&conn).unwrap();
        assert_eq!(theme_in(&conn), (Theme::Paper, Accent::Purpleheart));
        let old = TempDb::new("brand-old");
        let conn = old.open();
        let mut lib = Library::new();
        lib.create_note("Mine", None);
        learning_skills_store::save_changes_in(&conn, &mut lib, 1).unwrap();
        load_or_welcome_in(&conn).unwrap();
        assert_eq!(theme_in(&conn), (Theme::Default, Accent::Purple), "nothing saved: today's look");
    }

    /// What a fresh launch shows: the first note, "Welcome", with the
    /// notes that link back to it (the editor gets them from `show_doc`
    /// and at launch, through `shown_backlinks`).
    #[test]
    fn the_note_shown_at_launch_has_its_backlinks() {
        let lib = welcome_library();
        let top = lib.roots()[0];
        let mut from: Vec<String> = crate::app::shown_backlinks(&lib, Some(top)).into_iter().map(|b| b.title).collect();
        from.sort();
        assert_eq!(from, ["The note tree", "Writing and links"]);
        assert!(crate::app::shown_backlinks(&lib, None).is_empty(), "no note, no backlinks");
    }

    #[test]
    fn a_library_with_notes_is_never_seeded() {
        let db = TempDb::new("existing");
        {
            let conn = db.open();
            let mut lib = Library::new();
            lib.create_note("Mine", None);
            learning_skills_store::save_changes_in(&conn, &mut lib, 1).unwrap();
        }
        let lib = load_or_welcome_in(&db.open()).unwrap();
        assert_eq!(titles(&lib), ["Mine"]);
    }

    #[test]
    fn a_library_emptied_by_its_owner_stays_empty() {
        let db = TempDb::new("emptied");
        let conn = db.open();
        let mut lib = Library::new();
        let id = lib.create_note("Mine", None).unwrap();
        learning_skills_store::save_changes_in(&conn, &mut lib, 1).unwrap();
        // Opened once with its note, then the note is deleted.
        assert_eq!(load_or_welcome_in(&conn).unwrap().len(), 1);
        lib.remove(id);
        learning_skills_store::save_changes_in(&conn, &mut lib, 2).unwrap();
        assert!(learning_skills_store::read_library(&conn).unwrap().is_empty());
        assert!(load_or_welcome_in(&conn).unwrap().is_empty(), "no welcome notes in a library that had notes");
    }

    #[test]
    fn a_library_that_cant_be_read_is_never_written_over() {
        let db = TempDb::new("unreadable");
        let conn = db.open();
        let mut mine = Library::new();
        let first = mine.create_note("First", None).unwrap();
        mine.create_note("Second", None).unwrap();
        if let Some(d) = mine.get_mut(first) {
            d.blocks = markdown::from_markdown("My real text.");
        }
        learning_skills_store::save_changes_in(&conn, &mut mine, 1).unwrap();
        // A row the reader can't take: the library can't be read.
        conn.execute("UPDATE cards SET created_at = 'not a time' WHERE id = 2", []).unwrap();
        assert!(learning_skills_store::read_library(&conn).is_err());
        let snapshot = |c: &Connection| -> Vec<String> {
            let mut s = c.prepare("SELECT id || '|' || slug || '|' || quote(title) FROM cards UNION ALL SELECT doc_id || '|' || id || '|' || text FROM blocks ORDER BY 1").unwrap();
            s.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        let before = snapshot(&conn);
        // The app's start, then the user makes a note and it's saved.
        let loaded = load_or_welcome_in(&conn);
        assert!(loaded.is_err(), "a read error is an error, not an empty library");
        if let Ok(mut lib) = loaded {
            lib.create_note("New", None);
            let _ = learning_skills_store::save_changes_in(&conn, &mut lib, 2);
        }
        assert_eq!(snapshot(&conn), before, "the unreadable library was written over");
    }

    /// The text of the welcome note titled `title`, as shown.
    fn shown(lib: &Library, title: &str) -> String {
        let id = all_ids(lib).into_iter().find(|&id| lib.get(id).unwrap().title.text == title).expect(title);
        lib.get(id).unwrap().blocks.iter().map(|b| b.text.text.clone()).collect::<Vec<_>>().join("\n")
    }

    /// The + lives in the tab row now, and the Study tab's key shows whole
    /// (desktop-polish-1.md #4).
    #[test]
    fn the_welcome_text_says_where_things_are() {
        let lib = welcome_library();
        let tree = shown(&lib, "The note tree");
        assert!(!tree.contains("beside Search"), "{tree}");
        assert!(tree.contains("+ in the tab row"), "{tree}");
        let study = shown(&lib, "Study sessions");
        assert!(study.contains("\u{2318}\\"), "the key reads \u{2318}\\: {study}");
    }

    /// The keys are filled in from the tables, and the text is what it
    /// was with the keys typed by hand, character for character.
    #[test]
    fn the_welcome_keys_read_as_they_did_typed_by_hand() {
        let filled: Vec<String> = NOTES.iter().map(|(_, body)| with_keys(body)).collect();
        let today = [
            (0, "in one file. Settings (\u{2318},) \u{2192} About shows where it is"),
            (1, "\u{2318}K searches every note. \u{2318}Z undoes, \u{21E7}\u{2318}Z redoes."),
            (2, "- \u{2318}N, or the + in the tab row, makes a new note.\n"),
            (2, "- \u{21E7}\u{2318}L shows or hides the sidebar; \u{21E7}\u{2318}R shows the notes under the open one."),
            (3, "- \u{21E7}\u{2318}S starts a session, and pauses or resumes it.\n"),
            (3, "- The Study tab in the sidebar (`\u{2318}\\`) lists your past sessions."),
            (4, "\u{2318}J opens the AI panel. Ask about the open note, or have it find, write or make notes for you.\n\n"),
        ];
        for (note, line) in today {
            assert!(filled[note].contains(line), "{line}\nnot in\n{}", filled[note]);
        }
        let keys: usize = NOTES.iter().map(|(_, body)| body.matches("{key:").count()).sum();
        assert_eq!(keys, 10, "ten keys, each read");
        for (i, (_, body)) in NOTES.iter().enumerate() {
            assert!(!filled[i].contains("{key:"), "{}", filled[i]);
        }
        assert_eq!(with_keys("a {key:no.such} b"), "a  b", "an unknown name draws nothing");
        assert_eq!(key("editor::Undo"), Some("cmd-z"));
        assert_eq!(key("app.settings"), Some("cmd-,"));
    }

    /// On an untouched library the welcome notes' links are links, never
    /// a raw `[[…]]` (desktop-polish-1.md #5's recheck).
    #[test]
    fn the_welcome_links_are_links_not_raw_brackets() {
        let lib = welcome_library();
        for id in all_ids(&lib) {
            let doc = lib.get(id).unwrap();
            for b in &doc.blocks {
                // "type [[ and…" is meant; a whole `[[…]]` never is.
                assert!(learning_skills_core::links::plain_wiki_spans(&b.text.text).is_empty(), "{}: {}", doc.title.text, b.text.text);
            }
        }
        let writing = shown(&lib, "Writing and links");
        assert!(writing.contains("links back to Welcome"), "{writing}");
    }
}
