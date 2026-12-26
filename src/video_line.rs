//! The line being shadowed: the stretch of the video last played, from
//! where it started to where it was paused. Nothing marks it: it's told
//! from what the player says, moment by moment (`saw`), so the player's own
//! buttons and its bar count as the app's do. Hearing it again (`again`)
//! plays that stretch, and stops at its end; that never changes the line.
//! Going back a little (`back`) keeps its start, or moves it back too.

/// The video may be this far off from one look to the next as it plays;
/// more is a jump (someone moved it).
const AHEAD: f32 = 2.5;
const BACK: f32 = 0.5;
/// A shorter stretch is a slip of the finger, no line.
const LEAST: f32 = 0.3;
/// The looks after the app paused it in which "it plays" may still be from
/// before.
const SETTLE: u32 = 10;
/// The looks a jump back may take to be seen, and how close it lands.
const JUMP: u32 = 40;
const NEAR: f32 = 1.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Again {
    /// It has got to the line's start (the player takes a moment).
    there: bool,
    /// The looks it may still take.
    looks: u32,
}

/// A jump back the player hasn't got to yet.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Jump {
    to: f32,
    looks: u32,
    /// Paused meanwhile.
    paused: bool,
}

/// What the player must do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    /// Go to this time and play.
    PlayFrom(f32),
    /// Pause, at this time.
    PauseAt(f32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    playing: bool,
    at: f32,
    start: Option<f32>,
    end: Option<f32>,
    /// The line before, until this one is long enough to be one.
    before: Option<(f32, f32)>,
    again: Option<Again>,
    jump: Option<Jump>,
    /// The looks in which what starts isn't a new line (`SETTLE`).
    settle: u32,
}

impl Line {
    /// The line, once there is one.
    pub fn line(&self) -> Option<(f32, f32)> {
        self.start.zip(self.end).filter(|(s, e)| e - s >= LEAST).or(self.before)
    }

    /// The line a recording started now would be of: while the video plays
    /// on, the one that would end here.
    pub fn here(&self) -> Option<(f32, f32)> {
        let on = self.again.is_none() && self.jump.is_none() && self.long_enough();
        self.start.filter(|_| on).map(|s| (s, self.at)).or_else(|| self.line())
    }

    /// The video plays from `at`: a new line.
    fn start(&mut self, at: f32) {
        self.before = self.line();
        (self.start, self.end) = (Some(at), None);
    }

    /// Whether the line plays again now.
    pub fn is_again(&self) -> bool {
        self.again.is_some()
    }

    /// Whether it's on its way to a place it will play from.
    pub fn is_going(&self) -> bool {
        self.is_again() || self.jump.is_some_and(|j| !j.paused)
    }

    /// Back by `by` seconds, and play from there. Asked again before the
    /// player got there, it adds up. Within the line its start stays;
    /// before it, or with no line there, the line starts where it lands.
    /// It ends where the video is next paused.
    pub fn back(&mut self, by: f32) -> Do {
        let to = (self.jump.map_or(self.at, |j| j.to) - by).max(0.);
        let within = self.start.is_some_and(|s| to >= s && self.end.is_none_or(|e| to <= e));
        let start = self.start.filter(|_| within).unwrap_or(to);
        self.start(start);
        (self.again, self.settle) = (None, 0);
        (self.playing, self.at) = (true, to);
        self.jump = Some(Jump { to, looks: JUMP, paused: false });
        Do::PlayFrom(to)
    }

    /// Whether `again` would play something: a line, or one that would end
    /// here.
    pub fn can_again(&self) -> bool {
        self.line().is_some() || self.long_enough()
    }

    fn long_enough(&self) -> bool {
        self.playing && self.start.is_some_and(|s| self.at - s >= LEAST)
    }

    /// Play the line again, from its start. While the video plays, the
    /// line ends here.
    pub fn again(&mut self) -> Option<Do> {
        if self.playing && self.again.is_none() && self.long_enough() {
            self.end = Some(self.at);
        }
        let (s, _) = self.line()?;
        (self.again, self.jump, self.settle) = (Some(Again { there: false, looks: JUMP }), None, 0);
        Some(Do::PlayFrom(s))
    }

    /// The person stopped it, or something else sounds now: no longer
    /// again. The line stays.
    pub fn stop_again(&mut self) {
        if let Some(j) = &mut self.jump {
            j.paused = true;
        }
        if self.again.take().is_some() {
            self.playing = false;
        }
        self.settle = SETTLE;
    }

    /// The person pressed Play: what plays next is a new line.
    pub fn play(&mut self) {
        self.stop_again();
        (self.jump, self.settle) = (None, 0);
    }

    /// What the player says now. Whether someone just started it.
    pub fn saw(&mut self, playing: bool, at: f32) -> (bool, Option<Do>) {
        if !at.is_finite() || at < 0. {
            return (false, None);
        }
        if let (Some(a), Some((s, e))) = (self.again, self.line()) {
            if !a.there {
                // Until it's back at the start, what it says is from before.
                if playing && at >= s - 1. && at <= (s + e) / 2. {
                    self.again = Some(Again { there: true, ..a });
                    (self.playing, self.at) = (true, at);
                } else if a.looks > 1 {
                    self.again = Some(Again { looks: a.looks - 1, ..a });
                } else {
                    // It never got there: as it is, then.
                    (self.again, self.playing, self.at) = (None, playing, at);
                }
                return (false, None);
            }
            if !playing {
                // Paused in the player itself.
                (self.again, self.playing, self.at) = (None, false, at);
                return (false, None);
            }
            if at >= e && at <= e + AHEAD {
                (self.again, self.playing, self.at, self.settle) = (None, false, e, SETTLE);
                return (false, Some(Do::PauseAt(e)));
            }
            if at < s - 1. || at > e {
                // Moved out of the line: the video, from here.
                self.start(at);
                (self.again, self.at) = (None, at);
                return (true, None);
            }
            self.at = at;
            return (false, None);
        }
        if let Some(j) = &mut self.jump {
            // Until it's there, what it says is from before.
            let there = (at - j.to).abs() < NEAR && playing != j.paused;
            j.looks -= 1;
            if !there && j.looks > 0 {
                return (false, None);
            }
            self.jump = None;
        }
        if self.settle > 0 {
            self.settle -= 1;
            if playing && !self.playing {
                return (false, None);
            }
        }
        let jumped = at > self.at + AHEAD || at < self.at - BACK;
        let started = playing && !self.playing;
        if started {
            // It sat paused where it starts, unless it was moved.
            self.start(if jumped { at } else { self.at.min(at) });
        } else if playing && jumped {
            self.start(at);
        } else if !playing && self.playing {
            // Moved and paused at once: it ends where it had got to.
            self.end = Some(if jumped { self.at } else { at });
        }
        (self.playing, self.at) = (playing, at);
        (started, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays from `from` to `to`, looked at every 50 ms.
    fn plays(l: &mut Line, from: f32, to: f32) -> Option<Do> {
        let n = ((to - from) / 0.05).round() as i32;
        (0..=n).find_map(|i| l.saw(true, from + i as f32 * 0.05).1)
    }

    fn close(l: &Line, s: f32, e: f32) {
        let (a, b) = l.line().expect("a line");
        assert!((a - s).abs() < 0.11 && (b - e).abs() < 0.11, "{a}..{b}, not {s}..{e}");
    }

    fn one() -> Line {
        let mut l = Line::default();
        l.saw(false, 10.);
        plays(&mut l, 10.05, 14.);
        l.saw(false, 14.);
        l
    }

    #[test]
    fn from_where_it_started_to_where_it_was_paused() {
        let mut l = Line::default();
        assert!(!l.can_again(), "none yet");
        assert_eq!(l.again(), None);
        assert!(l.saw(true, 0.02).0, "started");
        plays(&mut l, 0.05, 3.);
        assert_eq!(l.line(), None, "it hasn't ended");
        l.saw(false, 3.);
        close(&l, 0., 3.);
        // The next one starts where this ended, found late or not.
        l.saw(true, 3.2);
        plays(&mut l, 3.25, 6.);
        l.saw(false, 6.);
        assert_eq!(l.line().unwrap().0, 3.);
        close(&l, 3., 6.);
    }

    #[test]
    fn moved_while_paused_or_while_it_plays() {
        let mut l = one();
        l.saw(false, 40.);
        close(&l, 10., 14.);
        l.saw(true, 40.1);
        plays(&mut l, 40.1, 43.);
        l.saw(false, 43.);
        close(&l, 40., 43.);
        l.saw(true, 43.);
        plays(&mut l, 43., 45.);
        plays(&mut l, 20., 22.);
        l.saw(false, 22.);
        close(&l, 20., 22.);
    }

    #[test]
    fn again_stops_at_the_end_and_leaves_the_line() {
        let mut l = one();
        let line = l.line();
        for _ in 0..3 {
            assert_eq!(l.again(), Some(Do::PlayFrom(line.unwrap().0)));
            // The player still says where it was.
            assert_eq!(l.saw(false, 14.).1, None);
            assert_eq!(l.saw(true, 14.).1, None);
            assert_eq!(plays(&mut l, 10., 15.), Some(Do::PauseAt(14.)));
            assert!(!l.is_again());
            // Late to pause: no new line.
            assert!(!l.saw(true, 14.1).0);
            l.saw(false, 14.1);
            l.saw(false, 14.);
            assert_eq!(l.line(), line);
        }
        // On to the next line.
        l.play();
        l.saw(true, 14.05);
        plays(&mut l, 14.1, 18.);
        l.saw(false, 18.);
        close(&l, 14., 18.);
    }

    /// Play, then at once a step that pauses: the late "it plays" is no
    /// start.
    #[test]
    fn a_play_still_on_its_way_is_no_start_after_a_pause() {
        let mut l = one();
        l.play();
        l.saw(false, 14.);
        l.stop_again();
        l.saw(false, 14.);
        assert!(!l.saw(true, 14.05).0);
        l.saw(false, 14.1);
        for _ in 0..SETTLE {
            l.saw(false, 14.1);
        }
        assert!(l.saw(true, 14.15).0, "a later one is");
    }

    #[test]
    fn one_that_never_gets_there_is_given_up() {
        let mut l = one();
        let line = l.line();
        l.again();
        for _ in 0..JUMP {
            l.saw(false, 14.);
        }
        assert!(!l.is_going());
        assert_eq!(l.line(), line);
    }

    #[test]
    fn back_a_little_keeps_the_start_or_moves_it() {
        // Within the line, paused: the start stays, the end is the next pause.
        let mut l = one();
        assert_eq!(l.back(2.), Do::PlayFrom(12.));
        assert!(l.is_going());
        assert!(!l.saw(false, 14.).0 && !l.saw(true, 14.).0, "not there yet");
        plays(&mut l, 12., 16.);
        assert!(!l.is_going());
        l.saw(false, 16.);
        close(&l, 10., 16.);
        // Before it: the line starts where it lands.
        assert_eq!(l.back(8.), Do::PlayFrom(8.));
        plays(&mut l, 8., 9.);
        l.saw(false, 9.);
        close(&l, 8., 9.);
        // While it plays.
        l.saw(true, 9.);
        plays(&mut l, 9., 15.);
        assert_eq!(l.back(5.), Do::PlayFrom(l.at));
        plays(&mut l, 10., 13.);
        l.saw(false, 13.);
        close(&l, 9., 13.);
    }

    #[test]
    fn back_adds_up_and_never_goes_below_the_start() {
        let mut l = one();
        assert_eq!(l.back(2.), Do::PlayFrom(12.));
        assert_eq!(l.back(5.), Do::PlayFrom(7.), "before the player said anything");
        l.saw(true, 14.);
        l.saw(true, 12.);
        assert_eq!(l.back(5.), Do::PlayFrom(2.), "nor when it's behind");
        assert_eq!(l.back(5.), Do::PlayFrom(0.));
        assert_eq!(l.back(2.), Do::PlayFrom(0.));
        plays(&mut l, 0., 4.);
        l.saw(false, 4.);
        close(&l, 0., 4.);
    }

    #[test]
    fn back_ends_the_line_playing_again_and_can_be_paused_at_once() {
        let mut l = one();
        l.again();
        plays(&mut l, 10., 13.);
        assert_eq!(l.back(2.), Do::PlayFrom(l.at));
        assert_eq!(plays(&mut l, 11., 15.), None, "it no longer stops at the end");
        l.saw(false, 15.);
        close(&l, 10., 15.);
        l.back(5.);
        l.stop_again();
        assert!(!l.is_going());
        assert!(!l.saw(true, 15.).0);
        l.saw(false, 10.1);
        assert_eq!(l.line(), Some((10., 15.)), "a slip, the line stays");
        // One that never comes isn't waited for forever.
        l.back(5.);
        for _ in 0..JUMP {
            l.saw(true, 30.);
        }
        assert!(!l.is_going());
    }

    #[test]
    fn stopped_partway_the_line_stays_whole() {
        for in_player in [true, false] {
            let mut l = one();
            let line = l.line();
            l.again();
            plays(&mut l, 10., 12.);
            if !in_player {
                l.stop_again();
                assert!(!l.saw(true, 12.05).0);
            }
            l.saw(false, 12.);
            assert_eq!(l.line(), line);
            assert_eq!(l.again(), Some(Do::PlayFrom(line.unwrap().0)));
        }
    }

    #[test]
    fn while_the_video_plays_the_line_ends_here() {
        let mut l = one();
        l.saw(true, 14.);
        plays(&mut l, 14., 17.);
        assert!(l.can_again());
        l.again();
        close(&l, 14., 17.);
    }

    #[test]
    fn moved_out_of_the_line_it_goes_on_as_the_video() {
        let mut l = one();
        l.again();
        plays(&mut l, 10., 11.);
        assert_eq!(l.saw(true, 60.), (true, None));
        assert!(!l.is_again());
        assert_eq!(plays(&mut l, 60.05, 63.), None);
        l.saw(false, 63.);
        close(&l, 60., 63.);
    }

    #[test]
    fn a_slip_is_no_line_and_nonsense_is_ignored() {
        let mut l = one();
        let line = l.line();
        l.saw(true, 14.);
        assert_eq!(l.line(), line, "the one before, as the next has only begun");
        l.saw(false, 14.1);
        assert_eq!(l.line(), line);
        assert_eq!(l.again(), Some(Do::PlayFrom(line.unwrap().0)));
        l.stop_again();
        l.saw(true, f32::NAN);
        assert!(!l.playing);
    }
}
