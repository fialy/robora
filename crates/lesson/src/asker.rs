//! Whether a page's question may go to Claude: the person says so first,
//! outside the page; one at a time, of a size, and only so many.

use std::time::Duration;

/// The longest question, in bytes.
pub(crate) const LONGEST: usize = 24 * 1024;
/// Questions in one opening of the window.
const MOST: u32 = 30;
/// A Yes sooner than this after the question appeared was a key or a click
/// meant for the page.
const TOO_SOON: Duration = Duration::from_millis(700);

/// Why a question wasn't answered, as claude.ai names it to a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotGranted,
    RateLimited,
    TooLarge,
    Invalid,
    NoJson,
    /// It didn't come through.
    Failed,
}

impl Refusal {
    pub fn code(self) -> &'static str {
        match self {
            Refusal::NotGranted => "not_granted",
            Refusal::RateLimited => "rate_limited",
            Refusal::TooLarge => "prompt_too_large",
            Refusal::Invalid => "invalid_request",
            Refusal::NoJson => "invalid_json",
            Refusal::Failed => "upstream_error",
        }
    }
}

/// What to do with a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Ask the person first (`answered`).
    AskPerson,
    Send,
    Refuse(Refusal),
}

/// One window's questions. A new window starts with nothing allowed.
#[derive(Debug, Default)]
pub struct Asker {
    allowed: Option<bool>,
    busy: bool,
    sent: u32,
}

impl Asker {
    /// The page asks `prompt`.
    pub fn asked(&mut self, prompt: &str) -> Step {
        let refused = if prompt.trim().is_empty() || prompt.contains('\0') {
            Refusal::Invalid
        } else if prompt.len() > LONGEST {
            Refusal::TooLarge
        } else if self.allowed == Some(false) {
            Refusal::NotGranted
        } else if self.busy || self.is_used_up() {
            Refusal::RateLimited
        } else {
            self.busy = true;
            if self.allowed.is_none() {
                return Step::AskPerson;
            }
            self.sent += 1;
            return Step::Send;
        };
        Step::Refuse(refused)
    }

    /// The person answered, `after` this long. No holds until the window
    /// is closed.
    pub fn answered(&mut self, yes: bool, after: Duration) -> Step {
        if yes && after < TOO_SOON {
            return Step::AskPerson;
        }
        self.allowed = Some(yes);
        if yes {
            self.sent += 1;
            Step::Send
        } else {
            self.busy = false;
            Step::Refuse(Refusal::NotGranted)
        }
    }

    /// The question that was sent is over, answered or not.
    pub fn over(&mut self) {
        self.busy = false;
    }

    /// No more questions until the window is opened again.
    pub fn is_used_up(&self) -> bool {
        self.sent >= MOST
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LATER: Duration = Duration::from_secs(2);

    #[test]
    fn nothing_is_sent_before_a_yes() {
        let mut a = Asker::default();
        assert_eq!(a.asked("q"), Step::AskPerson);
        assert_eq!(a.asked("another meanwhile"), Step::Refuse(Refusal::RateLimited));
        assert_eq!(a.answered(true, LATER), Step::Send);
        a.over();
        assert_eq!(a.asked("q2"), Step::Send, "asked once for the window");
    }

    #[test]
    fn a_no_holds_and_nothing_is_sent() {
        let mut a = Asker::default();
        a.asked("q");
        assert_eq!(a.answered(false, Duration::ZERO), Step::Refuse(Refusal::NotGranted));
        for _ in 0..3 {
            assert_eq!(a.asked("q"), Step::Refuse(Refusal::NotGranted));
        }
        assert_eq!(a.sent, 0);
        assert_eq!(Asker::default().asked("q"), Step::AskPerson, "a new window asks again");
    }

    #[test]
    fn a_yes_that_comes_at_once_is_asked_again() {
        let mut a = Asker::default();
        a.asked("q");
        assert_eq!(a.answered(true, Duration::from_millis(100)), Step::AskPerson);
        assert_eq!(a.sent, 0);
        assert_eq!(a.answered(true, LATER), Step::Send);
    }

    #[test]
    fn one_at_a_time_of_a_size_and_so_many() {
        let mut a = Asker::default();
        assert_eq!(a.asked(" "), Step::Refuse(Refusal::Invalid));
        assert_eq!(a.asked(&"x".repeat(LONGEST + 1)), Step::Refuse(Refusal::TooLarge));
        assert_eq!(a.asked(&"x".repeat(LONGEST)), Step::AskPerson, "a refused one asks nobody");
        a.answered(true, LATER);
        assert_eq!(a.asked("q"), Step::Refuse(Refusal::RateLimited));
        a.over();
        for _ in 1..MOST {
            assert_eq!(a.asked("q"), Step::Send);
            a.over();
        }
        assert!(a.is_used_up());
        assert_eq!(a.asked("q"), Step::Refuse(Refusal::RateLimited));
    }
}
