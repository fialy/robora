//! When a Live utterance ends and goes to the AI.
//!
//! Measured against SpeechAnalyzer (what the owner's Mac runs): its
//! results come in bursts about 4 s apart whatever the speaker does, the
//! first one about 4 s in. So a gap between partials isn't a pause (the old
//! rule, 1.2 s after the last partial, sent him mid-sentence); the audio
//! level is, against the room's own noise floor. The pauses inside a
//! thought measured 0.5-1.6 s; between sentences, 2.5 s or more.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How long a pause sends what was said (Settings › Voice).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pause {
    Secs1_2,
    /// The owner's choice (2026-12-20).
    #[default]
    Secs2,
    Secs3,
    /// Only a spoken "send" (then quiet) or Return sends.
    OnlyOnSend,
}

pub const PAUSE_KEY: &str = "voice.live_pause";

impl Pause {
    pub fn to_meta(self) -> &'static str {
        match self {
            Pause::Secs1_2 => "1.2",
            Pause::Secs2 => "2",
            Pause::Secs3 => "3",
            Pause::OnlyOnSend => "send",
        }
    }

    pub fn from_meta(v: Option<&str>) -> Pause {
        [Pause::Secs1_2, Pause::Secs2, Pause::Secs3, Pause::OnlyOnSend].into_iter().find(|p| Some(p.to_meta()) == v).unwrap_or_default()
    }

    fn length(self) -> Option<Duration> {
        match self {
            Pause::Secs1_2 => Some(Duration::from_millis(1200)),
            Pause::Secs2 => Some(Duration::from_secs(2)),
            Pause::Secs3 => Some(Duration::from_secs(3)),
            Pause::OnlyOnSend => None,
        }
    }
}

/// The pause as set.
pub fn pause() -> Pause {
    Pause::from_meta(crate::persistence::read_meta(PAUSE_KEY).as_deref())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Wait,
    /// The utterance is over: stop the recognizer and send at its final.
    End,
}

/// The room's level is learned over this long, before any words.
const FLOOR_WINDOW: Duration = Duration::from_secs(5);
/// Quiet is this far over the room's floor…
const OVER_FLOOR: f32 = 10.0;
/// …and never louder than this (digital silence has a floor of −140).
const QUIET_AT_LEAST: f32 = -50.0;
/// A floor above this is someone talking (the first words come about 4 s
/// in, so "before any words" holds speech too), not the room.
const FLOOR_AT_MOST: f32 = -35.0;
/// Quiet after a spoken "send" that makes it the send.
const AFTER_SEND: Duration = Duration::from_millis(500);
/// With no level (the mic can't say), a gap between partials ends it only
/// past the analyzer's ~4 s cadence: the pause and this much more.
const NO_LEVEL_EXTRA: Duration = Duration::from_secs(3);

/// One utterance as it's heard: one per Live recognizer.
#[derive(Debug, Default)]
pub struct Utterance {
    /// The room before any words: (when, dB).
    room: VecDeque<(Instant, f32)>,
    floor: Option<f32>,
    words: String,
    words_at: Option<Instant>,
    quiet_since: Option<Instant>,
}

impl Utterance {
    /// The recognizer's text so far (a partial).
    pub fn heard_words(&mut self, now: Instant, text: &str) {
        self.words = text.trim().to_string();
        self.words_at = Some(now);
    }

    /// The line below which it's quiet, in dB.
    fn quiet_line(&self) -> f32 {
        let floor = self.floor.unwrap_or(QUIET_AT_LEAST - OVER_FLOOR).min(FLOOR_AT_MOST);
        (floor + OVER_FLOOR).max(QUIET_AT_LEAST)
    }

    /// A tick (every 100 ms) with the mic's level now, if known.
    pub fn tick(&mut self, now: Instant, level: Option<f32>, pause: Pause) -> Decision {
        if let Some(db) = level {
            if self.words.is_empty() {
                self.room.push_back((now, db));
                while self.room.front().is_some_and(|&(t, _)| now.duration_since(t) > FLOOR_WINDOW) {
                    self.room.pop_front();
                }
                // The 10th percentile: the room between sounds.
                let mut v: Vec<f32> = self.room.iter().map(|&(_, d)| d).collect();
                v.sort_by(f32::total_cmp);
                self.floor = v.get(v.len() / 10).copied();
            }
            if db < self.quiet_line() {
                self.quiet_since.get_or_insert(now);
            } else {
                self.quiet_since = None;
            }
        } else {
            self.quiet_since = None;
        }
        if self.words.is_empty() {
            return Decision::Wait;
        }
        let quiet_for = |d: Duration| self.quiet_since.is_some_and(|q| now.duration_since(q) >= d);
        let end = match (pause.length(), level) {
            (None, Some(_)) => spoken_send(&self.words).is_some() && quiet_for(AFTER_SEND),
            (None, None) => false,
            (Some(p), Some(_)) => quiet_for(p),
            (Some(p), None) => self.words_at.is_some_and(|w| now.duration_since(w) >= p + NO_LEVEL_EXTRA),
        };
        if end { Decision::End } else { Decision::Wait }
    }
}

/// The words before a spoken "send" (or Dutch "verstuur") that ends them;
/// `None` when they don't end with it, or there's nothing before it.
pub fn spoken_send(text: &str) -> Option<String> {
    let t = text.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '!' | ',' | '?'));
    let (rest, last) = t.rsplit_once(char::is_whitespace)?;
    let last = last.to_lowercase();
    if last != "send" && last != "verstuur" {
        return None;
    }
    let rest = rest.trim_end();
    (!rest.is_empty()).then(|| rest.to_string())
}

#[cfg(test)]
#[path = "live_pause_tests.rs"]
mod tests;
