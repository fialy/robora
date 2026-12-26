//! The window's one page, and where a page in it may go.

use crate::Video;

/// Who is asking, for YouTube: an app names itself by its ID, sent as the
/// page's address (the Referer), or the player refuses with error 153
/// (developers.google.com/youtube/terms/required-minimum-functionality).
/// Nothing is ever loaded from it.
pub(crate) const ORIGIN: &str = "https://io.github.fialy.robora";

/// The page's own address, as WebKit writes it.
pub(crate) fn address() -> String {
    format!("{ORIGIN}/")
}

/// The page that plays `v` in YouTube's player, filling the window.
pub(crate) fn html(v: &Video) -> String {
    include_str!("page.html")
        .replace("{watch}", &v.watch_url().replace('&', "&amp;"))
        .replace("{id}", v.id())
        .replace("{start}", &v.start_s().to_string())
        .replace("{origin}", ORIGIN)
}

/// The page's title as whether it plays, and the seconds it's in. Not
/// one the page writes: paused, at the start.
pub(crate) fn told(title: &str) -> (bool, f32) {
    let read = || {
        let (plays, at) = title.split_once(' ')?;
        let at = at.parse::<f32>().ok().filter(|s| s.is_finite() && *s >= 0.)?;
        Some((plays == "1", at))
    };
    read().unwrap_or((false, 0.))
}

/// Which frame a load is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Frame {
    /// Our page itself.
    Main,
    /// The player, or a frame inside it.
    Inner,
    /// A new window.
    New,
}

/// What started a load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum By {
    Click,
    /// Reload, Back, Forward, a form.
    Page,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Go {
    Here,
    Browser,
    Nowhere,
}

/// Where a load of `url` goes: our page and the player's own frames load
/// here; what the person clicks goes to their browser; nothing else loads.
/// (A new window without a click isn't asked about: WebKit blocks it.)
pub(crate) fn decide(url: &str, frame: Frame, by: By) -> Go {
    let web = url.starts_with("https://") || url.starts_with("http://");
    match (frame, by) {
        (Frame::New, _) | (_, By::Click) if web => Go::Browser,
        (Frame::New, _) | (_, By::Click) => Go::Nowhere,
        (Frame::Main, By::Other) if url == address() => Go::Here,
        (Frame::Main, _) => Go::Nowhere,
        (Frame::Inner, _) if url.starts_with("https://") || matches!(url, "about:blank" | "about:srcdoc") => Go::Here,
        (Frame::Inner, _) => Go::Nowhere,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_says_whether_it_plays_and_where() {
        assert_eq!(told("1 12.30"), (true, 12.3));
        assert_eq!(told("0 7.00"), (false, 7.));
        for bad in ["", "1", "1 x", "1 NaN", "1 -3", "playing"] {
            assert_eq!(told(bad), (false, 0.), "{bad}");
        }
    }

    #[test]
    fn the_page_names_the_video_the_time_and_the_app() {
        let h = html(&crate::youtube("https://youtu.be/M7lc1UVf-VE?t=1m5s").unwrap());
        assert!(h.contains("videoId: 'M7lc1UVf-VE'") && h.contains("start: 65,"));
        assert!(h.contains("origin: 'https://io.github.fialy.robora'"));
        assert!(h.contains(r#"href="https://www.youtube.com/watch?v=M7lc1UVf-VE&amp;t=65s""#));
        for left in ["{id}", "{start}", "{origin}", "{watch}"] {
            assert!(!h.contains(left), "{left} was filled in");
        }
    }

    #[test]
    fn only_the_page_and_the_players_frames_load_here() {
        use {By::*, Frame::*, Go::*};
        for (url, frame, by, go) in [
            ("https://io.github.fialy.robora/", Main, Other, Here),
            ("https://www.youtube.com/embed/M7lc1UVf-VE", Inner, Other, Here),
            ("about:blank", Inner, Other, Here),
            // A click leaves for the browser, from any frame.
            ("https://www.youtube.com/watch?v=M7lc1UVf-VE", Main, Click, Browser),
            ("https://example.com/", Inner, Click, Browser),
            ("https://example.com/", New, Click, Browser),
            ("https://www.youtube.com/watch?v=M7lc1UVf-VE", New, Other, Browser),
            // The page can't be taken elsewhere, reloaded from the web, or
            // open anything but the web.
            ("https://example.com/", Main, Other, Nowhere),
            ("https://io.github.fialy.robora/", Main, Page, Nowhere),
            ("https://io.github.fialy.robora.evil.example/", Main, Other, Nowhere),
            ("file:///etc/passwd", Main, Other, Nowhere),
            ("file:///etc/passwd", Inner, Other, Nowhere),
            ("http://example.com/", Inner, Other, Nowhere),
            ("file:///Applications/Calculator.app", New, Click, Nowhere),
            ("robora:pack/x", Inner, Click, Nowhere),
            ("javascript:alert(1)", New, Other, Nowhere),
        ] {
            assert_eq!(decide(url, frame, by), go, "{url} {frame:?} {by:?}");
        }
    }
}
