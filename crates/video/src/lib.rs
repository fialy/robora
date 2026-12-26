//! A YouTube link in a note, played inside the app by YouTube's own
//! embedded player. `youtube` says whether a link is a video; `Player`
//! (macOS) is the web view that shows it. Nothing is ever downloaded.
//!
//! Only a checked id and a number of seconds go from the link into the
//! page, never the link itself.

mod page;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::{Player, key_is_held};

use url::Url;

/// One YouTube video, and where in it to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Video {
    /// Eleven letters, digits, `-` and `_` (`is_id`).
    id: String,
    start_s: u32,
}

impl Video {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn start_s(&self) -> u32 {
        self.start_s
    }

    /// Its page on YouTube, for the browser.
    pub fn watch_url(&self) -> String {
        let at = if self.start_s > 0 { format!("&t={}s", self.start_s) } else { String::new() };
        format!("https://www.youtube.com/watch?v={}{at}", self.id)
    }
}

/// The video `link` goes to. `None` for anything else, a YouTube page
/// that isn't one video (a channel, a playlist, a search) included.
pub fn youtube(link: &str) -> Option<Video> {
    let url = Url::parse(link.trim()).ok()?;
    if !matches!(url.scheme(), "https" | "http") || !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
        return None;
    }
    let mut path: Vec<&str> = url.path_segments()?.collect();
    if path.len() > 1 && path.last() == Some(&"") {
        path.pop();
    }
    let param = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    let id = match (url.host_str()?, path.as_slice()) {
        ("youtu.be" | "www.youtu.be", [id]) => id.to_string(),
        ("youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com", ["watch"]) => param("v")?,
        ("youtube.com" | "www.youtube.com" | "m.youtube.com", ["shorts" | "live", id]) => id.to_string(),
        // An embedded playlist or a channel's live stream, not a video.
        (_, ["embed", "videoseries" | "live_stream"]) => return None,
        ("youtube.com" | "www.youtube.com" | "m.youtube.com" | "youtube-nocookie.com" | "www.youtube-nocookie.com", ["embed", id]) => id.to_string(),
        _ => return None,
    };
    if !is_id(&id) {
        return None;
    }
    let at = param("t").or_else(|| param("start")).or_else(|| url.fragment()?.strip_prefix("t=").map(str::to_string));
    Some(Video { id, start_s: at.and_then(|t| seconds(&t)).unwrap_or(0) })
}

fn is_id(s: &str) -> bool {
    s.len() == 11 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `90`, `90s` or `1h2m3s` in seconds; `None` for anything else.
fn seconds(t: &str) -> Option<u32> {
    if let Ok(n) = t.parse::<u32>() {
        return Some(n);
    }
    let (mut total, mut rest) = (0u32, t);
    for (unit, worth) in [('h', 3600), ('m', 60), ('s', 1)] {
        if let Some((n, after)) = rest.split_once(unit) {
            total = total.checked_add(n.parse::<u32>().ok()?.checked_mul(worth)?)?;
            rest = after;
        }
    }
    (rest.is_empty() && !t.is_empty()).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "M7lc1UVf-VE";

    fn at(link: &str) -> Option<(String, u32)> {
        youtube(link).map(|v| (v.id, v.start_s))
    }

    #[test]
    fn every_way_of_linking_to_a_video_is_one() {
        for link in [
            "https://www.youtube.com/watch?v=M7lc1UVf-VE",
            "https://youtube.com/watch?v=M7lc1UVf-VE&list=PLabc&index=2",
            "https://www.youtube.com/watch?list=PLabc&v=M7lc1UVf-VE",
            "https://m.youtube.com/watch?v=M7lc1UVf-VE",
            "https://music.youtube.com/watch?v=M7lc1UVf-VE",
            "http://www.youtube.com/watch?v=M7lc1UVf-VE",
            "HTTPS://WWW.YouTube.com/watch?v=M7lc1UVf-VE",
            "  https://youtu.be/M7lc1UVf-VE ",
            "https://youtu.be/M7lc1UVf-VE?si=abcdef",
            "https://www.youtube.com/shorts/M7lc1UVf-VE",
            "https://www.youtube.com/live/M7lc1UVf-VE/",
            "https://www.youtube.com/embed/M7lc1UVf-VE",
            "https://www.youtube-nocookie.com/embed/M7lc1UVf-VE",
        ] {
            assert_eq!(at(link), Some((ID.into(), 0)), "{link}");
        }
    }

    #[test]
    fn the_start_time_is_kept() {
        for (link, s) in [
            ("https://youtu.be/M7lc1UVf-VE?t=90", 90),
            ("https://youtu.be/M7lc1UVf-VE?t=90s", 90),
            ("https://www.youtube.com/watch?v=M7lc1UVf-VE&t=1h2m3s", 3723),
            ("https://www.youtube.com/watch?v=M7lc1UVf-VE&t=2m", 120),
            ("https://www.youtube.com/watch?v=M7lc1UVf-VE#t=1m5s", 65),
            ("https://www.youtube.com/embed/M7lc1UVf-VE?start=30", 30),
            // Not a time: from the beginning.
            ("https://youtu.be/M7lc1UVf-VE?t=", 0),
            ("https://youtu.be/M7lc1UVf-VE?t=soon", 0),
            ("https://youtu.be/M7lc1UVf-VE?t=-5", 0),
            ("https://youtu.be/M7lc1UVf-VE?t=3s2m", 0),
            ("https://youtu.be/M7lc1UVf-VE?t=9999999h", 0),
            ("https://youtu.be/M7lc1UVf-VE?t=99999999999", 0),
        ] {
            assert_eq!(at(link), Some((ID.into(), s)), "{link}");
        }
    }

    #[test]
    fn nothing_else_is_a_video() {
        for link in [
            "https://youtube.com.evil.example/watch?v=M7lc1UVf-VE",
            "https://evil-youtube.com/watch?v=M7lc1UVf-VE",
            "https://evil.example/youtube.com/watch?v=M7lc1UVf-VE",
            "https://youtube.com@evil.example/watch?v=M7lc1UVf-VE",
            "https://user@www.youtube.com/watch?v=M7lc1UVf-VE",
            "https://www.youtube.com:8443/watch?v=M7lc1UVf-VE",
            "https://youtu.be.evil.example/M7lc1UVf-VE",
            "javascript:alert('https://youtu.be/M7lc1UVf-VE')",
            "file:///watch?v=M7lc1UVf-VE",
            "https://www.youtube.com/",
            "https://www.youtube.com/@channel",
            "https://www.youtube.com/playlist?list=PLabc",
            "https://www.youtube.com/embed/videoseries?list=PLabc",
            "https://www.youtube.com/embed/live_stream?channel=abc",
            "https://www.youtube.com/results?search_query=a",
            "https://www.youtube.com/watch",
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/watch?v=M7lc1UVf-VEx",
            "https://www.youtube.com/watch?v=M7lc1UVf%22VE",
            "https://www.youtube.com/watch?v=%3Cscript%3E%22%27",
            "https://www.youtube.com/watch?v=M7lc1UVf-V%C3%A9",
            "https://youtu.be/M7lc1UVf-VE/more",
            "youtu.be/M7lc1UVf-VE",
            "",
        ] {
            assert_eq!(at(link), None, "{link}");
        }
    }

    #[test]
    fn its_page_on_youtube_keeps_the_time() {
        assert_eq!(youtube("http://youtu.be/M7lc1UVf-VE").unwrap().watch_url(), "https://www.youtube.com/watch?v=M7lc1UVf-VE");
        assert_eq!(youtube("https://youtu.be/M7lc1UVf-VE?t=1m").unwrap().watch_url(), "https://www.youtube.com/watch?v=M7lc1UVf-VE&t=60s");
    }
}
