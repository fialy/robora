//! The apps' own link to a pack (`docs/design/public-notes.md` §9): a
//! pack page's "Open in Robora". Made by the server's page, read by the
//! apps, checked the same way at both ends.

/// The apps' own URL scheme: a pack page's "Open in Robora" link.
pub const APP_SCHEME: &str = "robora";

/// `pk_` and 32 lower-case hex digits: the only ids the server makes.
pub fn is_pack_id(id: &str) -> bool {
    id.len() == 35 && id.starts_with("pk_") && id[3..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The link that opens pack `id` in the app.
pub fn pack_link(id: &str) -> String {
    format!("{APP_SCHEME}://pack/{id}")
}

/// The pack id in an "Open in Robora" link: `robora://pack/<id>`, the id
/// exactly `pk_` and 32 lower-case hex digits. Anything else, or more,
/// is no pack.
pub fn pack_from_link(link: &str) -> Option<String> {
    let (scheme, rest) = link.split_once("://")?;
    if !scheme.eq_ignore_ascii_case(APP_SCHEME) {
        return None;
    }
    let id = rest.strip_prefix("pack/")?;
    let id = id.strip_suffix('/').unwrap_or(id);
    if !is_pack_id(id) {
        return None;
    }
    Some(id.to_string())
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
