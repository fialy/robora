//! What a recording in a note is called (docs/tasks/recordings.md, part
//! 2): its name, which is its block's own text (`Block::clip_name`), or,
//! for one from before names, when it was made. Never its file's name.

use learning_skills_core::Block;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

/// `b` as it's drawn. Words an older version let into it show in full.
/// What isn't its own is only shown, not written into the note.
pub fn shown(b: &Block, src: &str) -> String {
    if !b.text.text.trim().is_empty() {
        return b.text.text.clone();
    }
    // Its date, from its file in audio/ only (never another path's).
    crate::recording::clip_file(src).map_or_else(|| "Recording".into(), |f| of_file(&f))
}

/// "Recording, 21 Dec 2026, 11:05", from when the file at `path` was made;
/// "Recording" when it isn't there. Asked at each draw, so it's kept.
pub fn of_file(path: &Path) -> String {
    thread_local! {
        static KNOWN: RefCell<HashMap<std::path::PathBuf, String>> = RefCell::default();
    }
    if let Some(n) = KNOWN.with(|k| k.borrow().get(path).cloned()) {
        return n;
    }
    let made = std::fs::metadata(path).ok().filter(|m| m.is_file()).and_then(|m| m.created().or_else(|_| m.modified()).ok());
    let Some(made) = made.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) else { return "Recording".into() };
    let name = learning_skills_core::clean_clip_name(&format!("Recording, {}", date(made.as_secs_f64())));
    KNOWN.with(|k| k.borrow_mut().insert(path.into(), name.clone()));
    name
}

/// `t` (seconds since 1970) as this Mac writes a date and a time.
fn date(t: f64) -> String {
    use objc2_foundation::{NSDate, NSDateFormatter, NSDateFormatterStyle as Style};
    let d = NSDate::dateWithTimeIntervalSince1970(t);
    let part = |date, time| NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(&d, date, time).to_string();
    format!("{}, {}", part(Style::MediumStyle, Style::NoStyle), part(Style::NoStyle, Style::ShortStyle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use learning_skills_core::{BlockId, BlockKind, RichText};

    fn clip(src: &str, text: &str) -> Block {
        Block { text: RichText::plain(text), ..Block::new(BlockId(1), BlockKind::Audio { src: src.into(), duration_s: 3. }) }
    }

    /// The Mac's own format, so only its parts are known here.
    #[test]
    fn one_without_a_name_is_called_after_its_date() {
        let dir = crate::persistence::TestDir::new("clip-name");
        // A bare name, its file in audio/ (the owner, 2026-12-22).
        let src = "5b681fb9.m4a";
        let file = crate::persistence::app_dir().join("audio").join(src);
        assert_eq!(shown(&clip(src, ""), src), "Recording", "no file");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        // The same name elsewhere gives no date: only audio/ is read.
        std::fs::write(crate::persistence::app_dir().join(src), b"SYNC TEST").unwrap();
        assert_eq!(shown(&clip(src, ""), src), "Recording", "not in audio/");
        std::fs::write(&file, b"SYNC TEST").unwrap();
        let name = shown(&clip(src, ""), src);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        assert!([now, now - 60.].iter().any(|t| name == format!("Recording, {}", date(*t))), "{name}");
        assert!(!name.contains("5b681fb9"));
        // 21 December 2026, 10:05 in Greenwich.
        assert!(date(1_797_847_500.).contains("2026"), "{}", date(1_797_847_500.));
        assert_eq!(shown(&clip(src, "Lecture 3"), src), "Lecture 3");
        assert_eq!(shown(&clip(src, "one\ntwo"), src), "one\ntwo", "all of it");
        drop(dir);
    }
}
