//! When a Live utterance ends (`Utterance::tick`), measured against
//! SpeechAnalyzer: its results come in bursts about 4 s apart whatever the
//! speaker does, so a gap between partials isn't a pause; the audio level
//! is, against the room's own noise floor.

use super::*;
use std::time::{Duration, Instant};

const SPEECH: Option<f32> = Some(-20.0);
const QUIET: Option<f32> = Some(-60.0);

/// (seconds, level, words heard then).
type Tick = (f32, Option<f32>, Option<&'static str>);

/// The ticks in order; the first one (in seconds) the utterance ends at.
fn run(pause: Pause, ticks: &[Tick]) -> Option<f32> {
    let t0 = Instant::now();
    let mut u = Utterance::default();
    for &(at, level, words) in ticks {
        let now = t0 + Duration::from_secs_f32(at);
        if let Some(w) = words {
            u.heard_words(now, w);
        }
        if u.tick(now, level, pause) == Decision::End {
            return Some(at);
        }
    }
    None
}

/// Ticks every 100 ms from `from` to `to` (seconds) at `level`.
fn span(from: f32, to: f32, level: Option<f32>) -> Vec<Tick> {
    let n = ((to - from) * 10.0).round() as usize;
    (0..n).map(|i| (from + i as f32 / 10.0, level, None)).collect()
}

/// `ticks` with `words` heard at each time in `at`.
fn heard(mut ticks: Vec<Tick>, at: &[(f32, &'static str)]) -> Vec<Tick> {
    for t in ticks.iter_mut() {
        if let Some((_, w)) = at.iter().find(|(a, _)| (t.0 - a).abs() < 0.05) {
            t.2 = Some(w);
        }
    }
    ticks
}

fn near(at: Option<f32>, want: f32) -> bool {
    at.is_some_and(|a| (a - want).abs() < 0.15)
}

#[test]
fn partials_far_apart_while_the_level_says_speech_dont_end_it() {
    // Talking for 9 s, the words 1.5 s apart, or 4 s apart (the analyzer).
    for at in [&[(0.5, "so"), (2.0, "so I"), (3.5, "so I was"), (5.0, "so I was thinking"), (6.5, "so I was thinking about"), (8.0, "so I was thinking about it")][..], &[(4.4, "so I was"), (8.4, "so I was thinking about")][..]] {
        let ticks = heard(span(0.0, 9.0, SPEECH), at);
        assert_eq!(run(Pause::Secs2, &ticks), None, "{at:?}");
    }
}

#[test]
fn quiet_for_the_pause_ends_it_once_there_are_words() {
    // Speech to 3 s, words at 2.5 s, then quiet: it ends 2 s into the quiet.
    let mut ticks = heard(span(0.0, 3.0, SPEECH), &[(2.5, "add a line")]);
    ticks.extend(span(3.0, 8.0, QUIET));
    assert!(near(run(Pause::Secs2, &ticks), 5.0), "{:?}", run(Pause::Secs2, &ticks));
    assert!(near(run(Pause::Secs1_2, &ticks), 4.2));
    assert!(near(run(Pause::Secs3, &ticks), 6.0));
    // Shorter quiet, as between the parts of a thought (measured 0.5-1.6 s): no.
    let mut ticks = heard(span(0.0, 2.0, SPEECH), &[(1.5, "I want a quiz")]);
    ticks.extend(span(2.0, 3.6, QUIET));
    ticks.extend(span(3.6, 5.0, SPEECH));
    assert_eq!(run(Pause::Secs2, &ticks), None);
    // Quiet with nothing said: nothing to end.
    assert_eq!(run(Pause::Secs2, &span(0.0, 10.0, QUIET)), None);
}

/// A noisy room or AirPods: the floor is where the room is, not −60 dB.
#[test]
fn a_raised_noise_floor_still_finds_the_quiet_and_doesnt_cut_speech() {
    // The room at −38 dB before anything is said, speech at −20.
    let room = Some(-38.0);
    let mut ticks = span(0.0, 5.0, room);
    ticks.extend(heard(span(5.0, 8.0, SPEECH), &[(7.5, "add a line")]));
    ticks.extend(span(8.0, 14.0, room));
    assert!(near(run(Pause::Secs2, &ticks), 10.0), "quiet is the room's level: {:?}", run(Pause::Secs2, &ticks));
    // Softer speech, 12 dB over that room, the words far apart: not cut.
    let mut ticks = span(0.0, 5.0, room);
    ticks.extend(heard(span(5.0, 14.0, Some(-26.0)), &[(9.4, "so I was"), (13.4, "so I was thinking")]));
    assert_eq!(run(Pause::Secs2, &ticks), None);
    // A quiet room: the line is −50 dB at least (the floor + 10 would be
    // −130 in digital silence).
    let mut ticks = span(0.0, 5.0, Some(-140.0));
    ticks.extend(heard(span(5.0, 8.0, Some(-45.0)), &[(7.5, "soft words")]));
    ticks.extend(span(8.0, 14.0, Some(-140.0)));
    assert!(near(run(Pause::Secs2, &ticks), 10.0), "{:?}", run(Pause::Secs2, &ticks));
}

#[test]
fn without_a_level_a_partials_gap_well_past_the_analyzers_cadence_ends_it() {
    // No level: words 4 s apart are still talking.
    let ticks = heard(span(0.0, 9.0, None), &[(4.4, "so I was"), (8.4, "so I was thinking")]);
    assert_eq!(run(Pause::Secs2, &ticks), None);
    // The pause + 3 s after the last words: ended.
    let ticks = heard(span(0.0, 12.0, None), &[(4.4, "add a line")]);
    assert!(near(run(Pause::Secs2, &ticks), 9.4), "{:?}", run(Pause::Secs2, &ticks));
}

#[test]
fn only_on_send_never_ends_on_a_pause() {
    let mut ticks = heard(span(0.0, 3.0, SPEECH), &[(2.5, "add a line")]);
    ticks.extend(span(3.0, 30.0, QUIET));
    assert_eq!(run(Pause::OnlyOnSend, &ticks), None);
    let ticks = heard(span(0.0, 30.0, None), &[(2.5, "add a line")]);
    assert_eq!(run(Pause::OnlyOnSend, &ticks), None);
}

/// "Send" as the last word, then quiet for about half a second.
#[test]
fn a_spoken_send_ends_it_when_quiet_follows() {
    let mut ticks = heard(span(0.0, 3.0, SPEECH), &[(2.9, "add a line about VRAM send")]);
    ticks.extend(span(3.0, 6.0, QUIET));
    assert!(near(run(Pause::OnlyOnSend, &ticks), 3.5), "{:?}", run(Pause::OnlyOnSend, &ticks));
    // "…I'll send it later": "send" was last for a moment, speech went on.
    let mut ticks = heard(span(0.0, 4.0, SPEECH), &[(2.0, "I'll send"), (3.9, "I'll send it later")]);
    ticks.extend(span(4.0, 10.0, QUIET));
    assert_eq!(run(Pause::OnlyOnSend, &ticks), None);
    // Last but still talking (the next words not in yet): not yet.
    let ticks = heard(span(0.0, 6.0, SPEECH), &[(2.0, "I'll send")]);
    assert_eq!(run(Pause::OnlyOnSend, &ticks), None);
}

#[test]
fn the_send_word_comes_off_what_is_sent() {
    assert_eq!(spoken_send("add a line about VRAM send"), Some("add a line about VRAM".to_string()));
    assert_eq!(spoken_send("Add a line about VRAM. Send."), Some("Add a line about VRAM.".to_string()));
    assert_eq!(spoken_send("voeg een regel toe verstuur"), Some("voeg een regel toe".to_string()));
    assert_eq!(spoken_send("send"), None, "nothing to send");
    assert_eq!(spoken_send("send me the notes"), None, "not at the end");
    assert_eq!(spoken_send("I'll resend"), None, "a whole word");
}

#[test]
fn the_pause_is_kept_and_defaults_to_2_seconds() {
    assert_eq!(Pause::from_meta(None), Pause::Secs2);
    for p in [Pause::Secs1_2, Pause::Secs2, Pause::Secs3, Pause::OnlyOnSend] {
        assert_eq!(Pause::from_meta(Some(p.to_meta())), p);
    }
    assert_eq!(Pause::from_meta(Some("nonsense")), Pause::Secs2);
}

#[test]
fn loudness_is_in_decibels() {
    use learning_skills_speech::rms_db;
    assert!(rms_db(&[0.0; 512]) < -90.0);
    let loud: Vec<f32> = (0..512).map(|i| if i % 2 == 0 { 0.5 } else { -0.5 }).collect();
    assert!((rms_db(&loud) - (-6.0)).abs() < 0.2, "{}", rms_db(&loud));
    assert!(rms_db(&[]) < -90.0);
}
