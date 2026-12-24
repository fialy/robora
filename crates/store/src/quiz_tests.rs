use super::*;

fn db() -> Connection {
    let c = crate::open_in_memory().unwrap();
    quiz_schema(&c).unwrap();
    c
}

#[test]
fn results_are_kept_per_note_in_order() {
    let c = db();
    record_result_in(&c, 100, "n-1", "What is a B-tree?", Grade::GotIt).unwrap();
    record_result_in(&c, 200, "n-2", "Other note", Grade::Missed).unwrap();
    record_result_in(&c, 300, "n-1", "Why balanced?", Grade::Partly).unwrap();
    assert_eq!(
        results_in(&c, "n-1").unwrap(),
        vec![
            QuizResult { at: 100, note: "n-1".into(), question: "What is a B-tree?".into(), grade: Grade::GotIt },
            QuizResult { at: 300, note: "n-1".into(), question: "Why balanced?".into(), grade: Grade::Partly },
        ]
    );
    assert!(results_in(&c, "n-9").unwrap().is_empty());
}

/// On this Mac only: recording a result puts nothing in the change log
/// sync sends, and touches no note.
#[test]
fn results_never_reach_sync() {
    let c = db();
    let count = |t: &str| -> i64 { c.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap() };
    let (changes, cards, blocks) = (count("pending_changes"), count("cards"), count("blocks"));
    record_result_in(&c, 1, "n-1", "q", Grade::GotIt).unwrap();
    assert_eq!((count("pending_changes"), count("cards"), count("blocks")), (changes, cards, blocks));
    assert_eq!(count("quiz_results"), 1);
}

#[test]
fn grades_by_their_words() {
    for g in [Grade::GotIt, Grade::Partly, Grade::Missed] {
        assert_eq!(Grade::from_word(g.word()), Some(g));
    }
    assert_eq!(Grade::from_word("got_it"), Some(Grade::GotIt));
    assert_eq!(Grade::from_word("perfect"), None);
}

#[test]
fn the_schema_is_idempotent_and_a_long_question_is_cut() {
    let c = db();
    quiz_schema(&c).unwrap();
    record_result_in(&c, 1, "n", &"q".repeat(5000), Grade::Missed).unwrap();
    assert_eq!(results_in(&c, "n").unwrap()[0].question.len(), MAX_QUESTION);
}
