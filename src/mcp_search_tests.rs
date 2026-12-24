//! `search` matches block by block, stopping at the first miss, instead of
//! joining and normalizing each whole note (agent-speed.md): the same
//! hits as before, in the same order, with the same snippets.

use learning_skills_core::ai_access::{AiAccess, Trust};
use learning_skills_core::{DocId, Library};
use serde_json::{Value, json};

/// `search` as it was before (3619360), the reference.
fn old_search(lib: &Library, access: &AiAccess, args: &Value) -> Result<String, String> {
    use super::{normalize, snippet_from, walk_all};
    let words: Vec<String> = learning_skills_core::search::query_words(&normalize(args["query"].as_str().ok_or("query required")?))
        .into_iter()
        .map(|w| w.trim_matches(|c: char| matches!(c, '"' | '\'')).to_string())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return Err("the query has no words".into());
    }
    let limit = args["limit"].as_u64().unwrap_or(20) as usize;
    let mut out = Vec::new();
    for id in walk_all(lib) {
        if out.len() >= limit {
            break;
        }
        let Some(doc) = lib.get(id).filter(|_| access.visible(id)) else { continue };
        let title = normalize(&doc.title.text);
        let body = doc.blocks.iter().map(|b| access.plain_text(lib, &b.text)).collect::<Vec<_>>().join(" ");
        let body = normalize(&body);
        if words.iter().all(|w| title.contains(w.as_str()) || body.contains(w.as_str())) {
            let q = words.iter().find(|w| body.contains(w.as_str())).unwrap_or(&words[0]);
            let snippet = snippet_from(&body, q, 80);
            out.push(json!({ "id": id.0, "slug": lib.slug(id), "title": doc.title.text, "snippet": snippet }));
        }
    }
    Ok(serde_json::to_string_pretty(&out).unwrap_or_default())
}

fn make(lib: &mut Library, title: &str, md: &str) -> DocId {
    let assets = std::env::temp_dir().join("lsk-search-assets");
    let ctx = super::Ctx { assets: &assets, web_ok: false };
    let made = super::apply(lib, &ctx, &AiAccess::new(Trust::default(), [], []), "create_note", &json!({ "title": title, "markdown": md })).unwrap();
    let v: Value = serde_json::from_str(made[0]["text"].as_str().unwrap()).unwrap();
    DocId(v["id"].as_u64().unwrap())
}

/// The generated library of the owner's size, plus notes for the hard
/// cases: other scripts and accents, curly quotes, a link to a locked
/// note, and words of one query in different blocks.
fn library() -> (Library, AiAccess) {
    let mut lib = Library::default();
    crate::speed_library::fill(&mut lib, crate::speed_library::NOTES, &std::env::temp_dir().join("lsk-search-assets"));
    let secret = make(&mut lib, "SYNC TEST Geheim", "Das Passwort steht hier.");
    let slug = lib.slug(secret).unwrap().to_string();
    make(&mut lib, "SYNC TEST Ärger über das Café", "Straße und ÖL, \u{2018}curly\u{2019} and \u{201C}double\u{201D} quotes.\n\nΣΟΦΊΑ και λόγος.");
    make(&mut lib, "SYNC TEST links", &format!("See [[{slug}|Geheim]] and [the secret](lskills://note/{slug}).\n\nAnd [[{slug}]] again."));
    // A wiki link kept as raw text in a block (as `plain_text` also handles).
    let raw = make(&mut lib, "SYNC TEST raw link", "placeholder");
    let mut doc = lib.get(raw).cloned().unwrap();
    doc.blocks[0].text = learning_skills_core::RichText::plain(format!("Raw [[{slug}]] here."));
    lib.set_doc(raw, doc);
    make(&mut lib, "SYNC TEST spread", "First block says alpha.\n\n- second block says beta\n\n> third says GAMMA");
    make(&mut lib, "SYNC TEST KELVIN", "Temperature in \u{212A} (the Kelvin sign) and İstanbul.");
    let access = AiAccess::new(Trust::default(), [secret], []);
    (lib, access)
}

#[test]
fn search_finds_the_same_notes_as_before() {
    let (lib, access) = library();
    let queries = [
        // Narrow, broad, none.
        json!({ "query": "note 1234" }),
        json!({ "query": "interleaving note 1234" }),
        json!({ "query": "interleaving" }),
        json!({ "query": "interleaving", "limit": 500 }),
        json!({ "query": "nothing-matches-this" }),
        json!({ "query": "SYNC TEST speed 0007" }),
        json!({ "query": "part 12 of note 1599" }),
        // Case, accents, other scripts, quotes.
        json!({ "query": "ÄRGER café" }),
        json!({ "query": "straße öl" }),
        json!({ "query": "σοφία" }),
        json!({ "query": "λόγος" }),
        json!({ "query": "'curly'" }),
        json!({ "query": "\u{2018}curly\u{2019} \u{201C}double\u{201D}" }),
        json!({ "query": "\"double\"" }),
        json!({ "query": "k" }),
        json!({ "query": "\u{212A}" }),
        json!({ "query": "istanbul" }),
        json!({ "query": "i\u{307}stanbul" }),
        // Words of one query in different blocks, and in title and body.
        json!({ "query": "alpha beta gamma" }),
        json!({ "query": "spread gamma" }),
        json!({ "query": "alpha delta" }),
        // A locked note, and links to it.
        json!({ "query": "passwort" }),
        json!({ "query": "geheim" }),
        json!({ "query": "link not shown" }),
        json!({ "query": "raw link not shown" }),
        json!({ "query": "secret" }),
        // Quoted to nothing.
        json!({ "query": "'' \"\"" }),
    ];
    for q in &queries {
        assert_eq!(without_blocks(super::search(&lib, &access, q)), old_search(&lib, &access, q), "{q}");
    }
    // The cases above really match something.
    for q in ["ärger", "σοφία", "alpha beta gamma", "link not shown", "\u{212A}", "raw link not shown"] {
        let got = super::search(&lib, &access, &json!({ "query": q })).unwrap();
        assert_ne!(got, "[]", "{q}");
    }
}

/// A search's reply with each hit's `blocks` taken out: what it said
/// before blocks were added.
fn without_blocks(r: Result<String, String>) -> Result<String, String> {
    r.map(|t| {
        let mut v: Value = serde_json::from_str(&t).unwrap();
        for hit in v.as_array_mut().unwrap() {
            hit.as_object_mut().unwrap().remove("blocks");
        }
        serde_json::to_string_pretty(&v).unwrap()
    })
}

fn hits(lib: &Library, access: &AiAccess, q: Value) -> Vec<Value> {
    serde_json::from_str::<Value>(&super::search(lib, access, &q).unwrap()).unwrap().as_array().unwrap().clone()
}

fn blocks_of(hit: &Value) -> Vec<(u64, String)> {
    hit["blocks"].as_array().map(|bs| bs.iter().map(|b| (b["id"].as_u64().unwrap(), b["markdown"].as_str().unwrap().to_string())).collect()).unwrap_or_default()
}

/// Each hit brings the blocks that match, at most 3, and the reply at
/// most `SEARCH_BLOCKS` in all; each is a block of that note, by id.
#[test]
fn each_hit_brings_its_matching_blocks_capped() {
    let (lib, access) = library();
    let found = hits(&lib, &access, json!({ "query": "interleaving", "limit": 500 }));
    assert!(found.len() > 100);
    let mut total = 0;
    for hit in &found {
        let id = DocId(hit["id"].as_u64().unwrap());
        let bs = blocks_of(hit);
        assert!(bs.len() <= 3, "{hit}");
        total += bs.len();
        let doc = lib.get(id).unwrap();
        for (bid, md) in &bs {
            assert!(doc.blocks.iter().any(|b| b.id.0 == *bid), "a block of that note");
            assert!(md.to_lowercase().contains("interleaving"), "{md}");
        }
    }
    assert_eq!(total, super::SEARCH_BLOCKS, "the cap, reached");
    assert_eq!(blocks_of(&found[0]).len(), 3, "the first hits get theirs in full");
}

/// The blocks with the most of the query's words come first; those
/// shown are in reading order.
#[test]
fn the_blocks_with_most_of_the_words_are_the_ones_shown() {
    let (mut lib, access) = library();
    make(&mut lib, "SYNC TEST piano", "piano one\n\npiano two\n\npiano three\n\npiano four\n\npiano and scales\n\nnothing here");
    let found = hits(&lib, &access, json!({ "query": "SYNC TEST piano scales" }));
    let hit = found.iter().find(|h| h["title"] == "SYNC TEST piano").expect("the note");
    let shown: Vec<String> = blocks_of(hit).into_iter().map(|(_, md)| md).collect();
    assert_eq!(shown, ["piano one", "piano two", "piano and scales"]);
}

/// A locked note's blocks never come; a link to one shows as in read_note
/// (`[[link not shown N]]`, its title nowhere).
#[test]
fn locked_notes_stay_out_of_the_blocks() {
    let (mut lib, access) = library();
    assert!(hits(&lib, &access, json!({ "query": "passwort" })).is_empty());
    let found = hits(&lib, &access, json!({ "query": "link not shown" }));
    let all: Vec<(u64, u64, String)> = found.iter().flat_map(|h| blocks_of(h).into_iter().map(|(b, md)| (h["id"].as_u64().unwrap(), b, md))).collect();
    assert!(all.iter().any(|(_, _, md)| md.contains("[[link not shown ")), "{all:?}");
    let assets = std::env::temp_dir().join("lsk-search-assets");
    for (note, block, md) in &all {
        assert!(!md.contains("Geheim") && !md.contains("Passwort"), "{md}");
        // Exactly as read_note shows that block.
        let r = super::apply(&mut lib, &super::Ctx { assets: &assets, web_ok: false }, &access, "read_note", &json!({ "id_or_slug": note.to_string(), "blocks": true })).unwrap();
        let v: Value = serde_json::from_str(r[0]["text"].as_str().unwrap()).unwrap();
        let shown = v["blocks"].as_array().unwrap().iter().find(|b| b["id"].as_u64() == Some(*block)).unwrap()["markdown"].as_str().unwrap().to_string();
        assert_eq!(md, &shown);
    }
}

/// A long block comes cut, and says so: read_note gives it whole.
#[test]
fn a_long_block_comes_cut_and_says_so() {
    let (mut lib, access) = library();
    let long = format!("SYNC TEST longword {}", "and more words ".repeat(100));
    make(&mut lib, "SYNC TEST long", &long);
    let found = hits(&lib, &access, json!({ "query": "longword" }));
    let b = &found[0]["blocks"][0];
    assert!(b["markdown"].as_str().unwrap().chars().count() <= super::SEARCH_BLOCK_CHARS + 1, "{b}");
    assert_eq!(b["cut"], true);
    let spread = hits(&lib, &access, json!({ "query": "alpha" }));
    let hit = spread.iter().find(|h| h["title"] == "SYNC TEST spread").unwrap();
    assert!(hit["blocks"][0].get("cut").is_none(), "only a cut block says so");
}

/// A block from search is one replace_block can change.
#[test]
fn a_block_from_search_can_be_replaced() {
    let (mut lib, access) = library();
    let found = hits(&lib, &access, json!({ "query": "spread beta" }));
    let id = found[0]["id"].as_u64().unwrap();
    let (bid, _) = blocks_of(&found[0]).into_iter().find(|(_, md)| md.contains("beta")).unwrap();
    let assets = std::env::temp_dir().join("lsk-search-assets");
    super::apply(&mut lib, &super::Ctx { assets: &assets, web_ok: false }, &access, "replace_block", &json!({ "id_or_slug": id.to_string(), "block": bid, "markdown": "- second block says BETA, edited" })).unwrap();
    let found = hits(&lib, &access, json!({ "query": "spread edited" }));
    assert!(blocks_of(&found[0]).iter().any(|(b, md)| *b == bid && md.contains("edited")));
}

