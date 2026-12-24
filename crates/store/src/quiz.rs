//! Spoken-quiz results (ai-control-voice.md, step 3): one row per graded
//! answer, kept on this Mac only. Not in the change log, so never synced
//! (the owner's choice for now; Study sessions may take them later).

use rusqlite::{Connection, params};

/// How an answer went, as the AI grades it (`study.grade`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    GotIt,
    Partly,
    Missed,
}

impl Grade {
    pub fn word(self) -> &'static str {
        match self {
            Grade::GotIt => "got_it",
            Grade::Partly => "partly",
            Grade::Missed => "missed",
        }
    }

    pub fn from_word(w: &str) -> Option<Grade> {
        [Grade::GotIt, Grade::Partly, Grade::Missed].into_iter().find(|g| g.word() == w)
    }
}

/// A question is kept to this many bytes.
pub const MAX_QUESTION: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuizResult {
    pub at: i64,
    /// The quizzed note's uid (its slug).
    pub note: String,
    pub question: String,
    pub grade: Grade,
}

/// Create the table if it doesn't exist yet.
pub fn quiz_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS quiz_results (
          id       INTEGER PRIMARY KEY,
          at       INTEGER NOT NULL,
          note     TEXT NOT NULL,
          question TEXT NOT NULL,
          grade    TEXT NOT NULL
        );",
    )
}

/// Keep one graded answer.
pub fn record_result_in(conn: &Connection, at: i64, note: &str, question: &str, grade: Grade) -> rusqlite::Result<()> {
    let mut end = question.len().min(MAX_QUESTION);
    while !question.is_char_boundary(end) {
        end -= 1;
    }
    conn.execute(
        "INSERT INTO quiz_results(at, note, question, grade) VALUES (?, ?, ?, ?)",
        params![at, note, &question[..end], grade.word()],
    )?;
    Ok(())
}

/// A note's results, oldest first.
pub fn results_in(conn: &Connection, note: &str) -> rusqlite::Result<Vec<QuizResult>> {
    let mut q = conn.prepare("SELECT at, note, question, grade FROM quiz_results WHERE note = ? ORDER BY at, id")?;
    q.query_map(params![note], |r| {
        let word: String = r.get(3)?;
        Ok(QuizResult { at: r.get(0)?, note: r.get(1)?, question: r.get(2)?, grade: Grade::from_word(&word).unwrap_or(Grade::Missed) })
    })?
    .collect()
}

#[cfg(test)]
#[path = "quiz_tests.rs"]
mod tests;
