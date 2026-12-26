//! What a saved page may load, and where a click in it goes.

/// The page's own address: a scheme only its web view knows.
pub(crate) const SCHEME: &str = "robora-page";
pub(crate) const HOST: &str = "page";
pub(crate) const ADDRESS: &str = "robora-page://page/";
/// What it kept last time, as data; asked for by our own script.
pub(crate) const SAVED: &str = "robora-page://page/saved";

/// The two hosts the page may load fonts from.
pub(crate) const FONTS: [&str; 2] = ["fonts.googleapis.com", "fonts.gstatic.com"];

/// Sent as a header with the page, so nothing in it can loosen it. Only
/// the two font hosts; no request, frame, form or worker of any kind.
pub(crate) const CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline' https://fonts.googleapis.com; font-src https://fonts.gstatic.com data:; img-src data:; connect-src 'none'; frame-src 'none'; child-src 'none'; worker-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'";

/// The same again under the page, as WebKit's own rules: the policy says
/// nothing about connections opened ahead (`preconnect`), and a host's
/// name alone can carry words out.
pub(crate) const RULES: &str = r#"[
{"trigger":{"url-filter":".*"},"action":{"type":"block"}},
{"trigger":{"url-filter":"^robora-page://page/"},"action":{"type":"ignore-previous-rules"}},
{"trigger":{"url-filter":"^https://fonts\\.googleapis\\.com/","resource-type":["style-sheet"]},"action":{"type":"ignore-previous-rules"}},
{"trigger":{"url-filter":"^https://fonts\\.gstatic\\.com/","resource-type":["font"]},"action":{"type":"ignore-previous-rules"}}
]"#;

/// Which frame a load is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Frame {
    Main,
    Inner,
    /// A new window.
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Go {
    Here,
    Browser,
    Nowhere,
}

/// Where a load of `url` goes: the page itself loads here; an https link
/// goes to the browser, if a link was followed (`link`) and it is the one
/// the person has just pressed (`pressed`: a script can follow one too);
/// nothing else loads.
pub(crate) fn decide(url: &str, frame: Frame, link: bool, pressed: bool) -> Go {
    if frame == Frame::Main && (url == ADDRESS && !link || url.strip_prefix(ADDRESS).is_some_and(|r| r.starts_with('#'))) {
        return Go::Here;
    }
    if url.starts_with("https://") && link && pressed && frame != Frame::Inner {
        return Go::Browser;
    }
    Go::Nowhere
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_page_loads_and_only_a_pressed_https_link_leaves() {
        use {Frame::*, Go::*};
        for (url, frame, link, pressed, go) in [
            (ADDRESS, Main, false, false, Here),
            ("robora-page://page/#part", Main, true, true, Here),
            ("https://example.com/a", Main, true, true, Browser),
            ("https://example.com/a", New, true, true, Browser),
            // The page's own script: it can't leave, nor send words out in
            // an address.
            ("https://example.com/?words", Main, false, true, Nowhere),
            ("https://example.com/?words", Main, true, false, Nowhere),
            ("https://example.com/?words", New, false, true, Nowhere),
            ("https://example.com/", Inner, true, true, Nowhere),
            ("about:blank", Inner, false, false, Nowhere),
            (ADDRESS, Inner, false, false, Nowhere),
            (SAVED, Main, false, false, Nowhere),
            ("robora-page://page.example/", Main, false, false, Nowhere),
            ("http://example.com/", Main, true, true, Nowhere),
            ("file:///etc/passwd", Main, true, true, Nowhere),
            ("mailto:a@example.com", Main, true, true, Nowhere),
            ("robora:pack/x", New, true, true, Nowhere),
            ("javascript:alert(1)", Main, true, true, Nowhere),
            ("data:text/html,x", Main, true, true, Nowhere),
        ] {
            assert_eq!(decide(url, frame, link, pressed), go, "{url} {frame:?} link {link} pressed {pressed}");
        }
    }

    #[test]
    fn the_policy_names_only_the_two_font_hosts() {
        let hosts: Vec<_> = CSP.split([' ', ';']).filter(|w| w.contains("://")).collect();
        assert_eq!(hosts, FONTS.map(|h| format!("https://{h}")));
        assert!(serde_json::from_str::<serde_json::Value>(RULES).is_ok());
        assert!(CSP.starts_with("default-src 'none';") && !CSP.contains('*') && !CSP.contains("unsafe-eval"));
    }
}
