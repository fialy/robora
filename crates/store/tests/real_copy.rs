//! By hand only: migrate a copy of a real library (`LSA_DB=<copy>`).
type Row = (u64, Option<u64>, String);

fn order(l: &learning_skills_core::Library) -> Vec<Row> {
    fn walk(l: &learning_skills_core::Library, ids: &[learning_skills_core::DocId], p: Option<u64>, out: &mut Vec<Row>) {
        for &i in ids {
            out.push((i.0, p, l.get(i).unwrap().title.text.clone()));
            walk(l, l.children(i), Some(i.0), out);
        }
    }
    let mut out = Vec::new();
    walk(l, l.roots(), None, &mut out);
    out
}

#[test]
#[ignore]
fn migrate_a_copy() {
    let path = std::path::PathBuf::from(std::env::var("LSA_DB").unwrap());
    let old = rusqlite::Connection::open(&path).unwrap();
    let mut old_lib_titles: Vec<(i64, Option<i64>, i64, String)> = old
        .prepare("SELECT id, parent, position, title FROM cards").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap()
        .collect::<Result<_, _>>().unwrap();
    old_lib_titles.sort_by_key(|r| (r.1, r.2, r.0));
    let blocks_before: i64 = old.query_row("SELECT count(*) FROM blocks", [], |r| r.get(0)).unwrap();
    drop(old);
    let t = std::time::Instant::now();
    let conn = learning_skills_store::open_at(&path).unwrap();
    eprintln!("migrate: {:?}", t.elapsed());
    let lib0 = learning_skills_store::read_library(&conn).unwrap();
    let t = std::time::Instant::now();
    learning_skills_store::log::enable_sync(&conn, None).unwrap();
    eprintln!("enable_sync: {:?}", t.elapsed());
    let q = |s: &str| conn.query_row(s, [], |r| r.get::<_, i64>(0)).unwrap();
    eprintln!(
        "blocks before {blocks_before}; cards {} blocks {} pending {} empty uids {} empty keys {} distinct uids {}",
        q("SELECT count(*) FROM cards"),
        q("SELECT count(*) FROM blocks"),
        q("SELECT count(*) FROM pending_changes"),
        q("SELECT count(*) FROM cards WHERE uid = ''"),
        q("SELECT count(*) FROM cards WHERE order_key = ''"),
        q("SELECT count(DISTINCT uid) FROM cards")
    );
    let lib1 = learning_skills_store::read_library(&conn).unwrap();
    assert_eq!(order(&lib0), order(&lib1));
    // Siblings in the same order as by position before.
    let mut by_parent: std::collections::HashMap<Option<u64>, Vec<u64>> = Default::default();
    for (id, p, _, _) in &old_lib_titles {
        by_parent.entry(p.map(|p| p as u64)).or_default().push(*id as u64);
    }
    for (p, kids) in by_parent {
        let now: Vec<u64> = match p {
            None => lib1.roots().iter().map(|d| d.0).collect(),
            Some(p) => lib1.children(learning_skills_core::DocId(p)).iter().map(|d| d.0).collect(),
        };
        assert_eq!(now, kids, "children of {p:?}");
    }
    let mut lib = lib1;
    let t = std::time::Instant::now();
    let id = lib.roots()[0];
    lib.mark_dirty(id);
    learning_skills_store::save_changes_in(&conn, &mut lib, 5).unwrap();
    eprintln!("a save: {:?}; pending {}", t.elapsed(), q("SELECT count(*) FROM pending_changes"));
}
