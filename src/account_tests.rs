use super::{Usage, fmt_bytes, month_start, usage_in};
use learning_skills_store::study::{end_session_in, start_session_in};

/// A temporary library and pictures folder (never the real ones).
struct Temp(std::path::PathBuf);
impl Temp {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("lsk-account-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("assets")).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 2026-12-20 12:00 UTC.
const NOW: i64 = 1_797_768_000;

#[test]
fn the_month_starts_at_midnight_on_the_first_in_utc() {
    // 2026-12-01 00:00 UTC.
    assert_eq!(month_start(NOW), 1_796_083_200);
    assert_eq!(month_start(1_796_083_200), 1_796_083_200);
    // 2027-01-01 00:00 UTC, one second in.
    assert_eq!(month_start(1_798_761_601), 1_798_761_600);
}

#[test]
fn usage_counts_notes_the_library_pictures_and_this_months_study() {
    let t = Temp::new("usage");
    let db = t.0.join("library.db");
    let conn = learning_skills_store::open_at(&db).unwrap();
    for i in 0..3 {
        conn.execute("INSERT INTO cards(slug, title, created_at, modified_at) VALUES (?, ?, 0, 0)", rusqlite::params![format!("n{i}"), "A note"])
            .unwrap();
    }
    std::fs::write(t.0.join("assets/a.png"), vec![0u8; 1000]).unwrap();
    std::fs::write(t.0.join("assets/b.jpg"), vec![0u8; 2500]).unwrap();
    std::fs::write(t.0.join("assets/.DS_Store"), vec![0u8; 99]).unwrap();
    // 30 minutes this month (5 of them paused), and 2 hours last month.
    let s = start_session_in(&conn, "this month", NOW - 3600).unwrap();
    learning_skills_store::study::pause_session_in(&conn, s, NOW - 3000).unwrap();
    learning_skills_store::study::resume_session_in(&conn, s, NOW - 2700).unwrap();
    end_session_in(&conn, s, NOW - 1800).unwrap();
    let old = start_session_in(&conn, "last month", month_start(NOW) - 10_000).unwrap();
    end_session_in(&conn, old, month_start(NOW) - 10_000 + 7200).unwrap();

    let u = usage_in(&conn, &db, &t.0.join("assets"), NOW);
    assert_eq!(u.notes, 3);
    assert_eq!((u.pictures, u.picture_bytes), (2, 3500), "hidden files aren't pictures");
    assert_eq!(u.study_secs, 1800 - 300);
    let on_disk = std::fs::metadata(&db).unwrap().len();
    assert!(u.library_bytes >= on_disk && u.library_bytes > 0, "{} vs {on_disk}", u.library_bytes);
}

#[test]
fn no_pictures_folder_is_no_pictures() {
    let t = Temp::new("nofolder");
    let db = t.0.join("library.db");
    let conn = learning_skills_store::open_at(&db).unwrap();
    let u = usage_in(&conn, &db, &t.0.join("missing"), NOW);
    assert_eq!(u, Usage { library_bytes: u.library_bytes, ..Usage::default() });
}

#[test]
fn sizes_read_like_finders() {
    assert_eq!(fmt_bytes(0), "0 KB");
    assert_eq!(fmt_bytes(512), "1 KB");
    assert_eq!(fmt_bytes(48_600_000), "48.6 MB");
    assert_eq!(fmt_bytes(3_200_000_000), "3.2 GB");
}
