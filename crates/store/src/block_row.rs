//! Encode `BlockKind`, `RichText` runs, and the `Table` payload as JSON
//! for the per-block SQL rows. The `core` crate is intentionally
//! serde-free, so the codec lives here in the store crate.
//!
//! Wire format — each SQL `blocks` row carries:
//! - `kind`: short tag (`Text`, `Heading`, `Table`, …)
//! - `text`: `RichText.text` as plain string
//! - `runs_json`: JSON array; each run `{len, bold?, italic?, …, link?}`
//!   with default fields omitted to keep rows small
//! - `attrs_json`: kind-specific JSON (heading level, table payload, …);
//!   empty string for kinds with no attrs

use learning_skills_core::{Align, Block, BlockId, BlockKind, Marks, RichText, Run, Table, TableCell};
use serde_json::{Map, Value, json};

// ---- BlockKind ↔ (kind_tag, attrs_json) ----------------------------------

pub fn kind_tag(k: &BlockKind) -> &'static str {
    match k {
        BlockKind::Text => "Text",
        BlockKind::Heading { .. } => "Heading",
        BlockKind::Bullet => "Bullet",
        BlockKind::Ordered => "Ordered",
        BlockKind::Todo { .. } => "Todo",
        BlockKind::Code { .. } => "Code",
        BlockKind::Quote => "Quote",
        BlockKind::Callout => "Callout",
        BlockKind::Table(_) => "Table",
        BlockKind::Image { .. } => "Image",
        BlockKind::File { .. } => "File",
        BlockKind::Audio { .. } => "Audio",
        BlockKind::Columns => "Columns",
        BlockKind::Divider => "Divider",
    }
}

pub fn attrs_to_json(k: &BlockKind) -> String {
    match k {
        BlockKind::Heading { level } => json!({ "level": *level }).to_string(),
        BlockKind::Todo { done } => json!({ "done": *done }).to_string(),
        BlockKind::Code { lang: Some(l) } => json!({ "lang": l }).to_string(),
        BlockKind::Code { lang: None } => String::new(),
        BlockKind::Table(t) => table_to_json(t).to_string(),
        BlockKind::Image { src, alt, width } => {
            let mut m = Map::new();
            m.insert("src".into(), Value::String(src.clone()));
            if let Some(a) = alt {
                m.insert("alt".into(), Value::String(a.clone()));
            }
            if let Some(w) = width {
                m.insert("width".into(), json!(*w));
            }
            Value::Object(m).to_string()
        }
        BlockKind::File { path, name } => {
            json!({ "path": path, "name": name }).to_string()
        }
        BlockKind::Audio { src, duration_s } => {
            json!({ "src": src, "duration_s": duration_s }).to_string()
        }
        _ => String::new(),
    }
}

/// A block's attrs: its kind's, plus `anchor` when it has one (old rows
/// have none, and read as before).
pub fn block_attrs_json(b: &Block) -> String {
    let kind = attrs_to_json(&b.kind);
    let Some(a) = &b.anchor else { return kind };
    let mut v: Value = if kind.is_empty() { Value::Object(Map::new()) } else { serde_json::from_str(&kind).unwrap_or(Value::Object(Map::new())) };
    match v.as_object_mut() {
        Some(m) => {
            m.insert("anchor".into(), Value::String(a.clone()));
        }
        None => v = json!({ "anchor": a }),
    }
    v.to_string()
}

/// The anchor stored in a row's attrs, if any.
pub fn anchor_from_attrs(attrs_json: &str) -> Option<String> {
    if !attrs_json.contains("\"anchor\"") {
        return None;
    }
    let v: Value = serde_json::from_str(attrs_json).ok()?;
    v.get("anchor")?.as_str().filter(|a| !a.is_empty()).map(str::to_string)
}

pub fn kind_from_tag(tag: &str, attrs_json: &str) -> BlockKind {
    let v: Value = if attrs_json.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(attrs_json).unwrap_or(Value::Null)
    };
    match tag {
        "Text" => BlockKind::Text,
        "Heading" => BlockKind::Heading {
            level: v.get("level").and_then(|v| v.as_u64()).unwrap_or(1) as u8,
        },
        "Bullet" => BlockKind::Bullet,
        "Ordered" => BlockKind::Ordered,
        "Todo" => BlockKind::Todo {
            done: v.get("done").and_then(|v| v.as_bool()).unwrap_or(false),
        },
        "Code" => BlockKind::Code {
            lang: v
                .get("lang")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        },
        "Quote" => BlockKind::Quote,
        "Callout" => BlockKind::Callout,
        "Table" => BlockKind::Table(table_from_json(&v)),
        "Image" => BlockKind::Image {
            src: v.get("src").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            alt: v.get("alt").and_then(|v| v.as_str()).map(str::to_string),
            // Rows from before `width` have none: natural size.
            width: v.get("width").and_then(|v| v.as_f64()).map(|w| w as f32),
        },
        "File" => BlockKind::File {
            path: v.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            name: v.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        },
        "Audio" => BlockKind::Audio {
            src: v.get("src").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            duration_s: v.get("duration_s").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
        },
        "Columns" => BlockKind::Columns,
        "Divider" => BlockKind::Divider,
        _ => BlockKind::Text, // Unknown kinds (including the removed `Board`) degrade to plain text.
    }
}

// ---- RichText runs ↔ JSON ------------------------------------------------

/// Encode runs as a JSON array. Default fields are omitted so the typical
/// paragraph-of-plain-text stores `[{"len":42}]` instead of a wall of nulls.
pub fn runs_to_json(runs: &[Run]) -> String {
    if runs.is_empty() {
        return String::new();
    }
    let arr: Vec<Value> = runs.iter().map(run_to_json).collect();
    Value::Array(arr).to_string()
}

fn run_to_json(r: &Run) -> Value {
    let mut m = Map::new();
    m.insert("len".into(), Value::from(r.len));
    if r.marks.bold {
        m.insert("bold".into(), Value::Bool(true));
    }
    if r.marks.italic {
        m.insert("italic".into(), Value::Bool(true));
    }
    if r.marks.underline {
        m.insert("underline".into(), Value::Bool(true));
    }
    if r.marks.strike {
        m.insert("strike".into(), Value::Bool(true));
    }
    if r.marks.code {
        m.insert("code".into(), Value::Bool(true));
    }
    if let Some(link) = &r.marks.link {
        m.insert("link".into(), Value::String(link.clone()));
    }
    Value::Object(m)
}

pub fn runs_from_json(s: &str, text_len: usize) -> Vec<Run> {
    if s.is_empty() {
        // Empty = one default run spanning the whole text, matching
        // `RichText::plain` so round-trips stay lossless for plain data.
        if text_len == 0 {
            return Vec::new();
        }
        return vec![Run { len: text_len, marks: Marks::default() }];
    }
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(s) else {
        return vec![Run { len: text_len, marks: Marks::default() }];
    };
    arr.iter().filter_map(run_from_json).collect()
}

fn run_from_json(v: &Value) -> Option<Run> {
    let len = v.get("len")?.as_u64()? as usize;
    let mut marks = Marks::default();
    if v.get("bold").and_then(|b| b.as_bool()).unwrap_or(false) {
        marks.bold = true;
    }
    if v.get("italic").and_then(|b| b.as_bool()).unwrap_or(false) {
        marks.italic = true;
    }
    if v.get("underline").and_then(|b| b.as_bool()).unwrap_or(false) {
        marks.underline = true;
    }
    if v.get("strike").and_then(|b| b.as_bool()).unwrap_or(false) {
        marks.strike = true;
    }
    if v.get("code").and_then(|b| b.as_bool()).unwrap_or(false) {
        marks.code = true;
    }
    if let Some(l) = v.get("link").and_then(|b| b.as_str()) {
        marks.link = Some(l.to_string());
    }
    Some(Run { len, marks })
}

// ---- Table payload -------------------------------------------------------

fn table_to_json(t: &Table) -> Value {
    let cols: Vec<Value> = t.col_aligns.iter().map(|a| Value::from(align_tag(*a))).collect();
    let rows: Vec<Value> = t
        .rows
        .iter()
        .map(|row| {
            let cells: Vec<Value> = row.iter().map(cell_to_json).collect();
            Value::Array(cells)
        })
        .collect();
    let mut v = json!({ "cols": cols, "rows": rows });
    // Only what isn't the default: a table as it always was saves the same.
    if !t.header {
        v["header"] = json!(false);
    }
    if let Some(w) = &t.widths {
        v["widths"] = json!(w.iter().map(|w| (w * 10.).round() / 10.).collect::<Vec<_>>());
    }
    v
}

fn cell_to_json(c: &TableCell) -> Value {
    json!({
        "text": c.text.text,
        "runs": c.text.runs.iter().map(run_to_json).collect::<Vec<_>>(),
    })
}

fn table_from_json(v: &Value) -> Table {
    let col_aligns = v
        .get("cols")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().map(align_from_tag).unwrap_or(Align::Left))
                .collect()
        })
        .unwrap_or_default();
    let rows = v
        .get("rows")
        .and_then(|r| r.as_array())
        .map(|arr| arr.iter().map(row_from_json).collect())
        .unwrap_or_default();
    let header = v.get("header").and_then(Value::as_bool).unwrap_or(true);
    let widths = v
        .get("widths")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|w| w.as_f64().unwrap_or(120.) as f32).collect());
    Table { col_aligns, rows, header, widths }
}

fn row_from_json(v: &Value) -> Vec<TableCell> {
    let Some(arr) = v.as_array() else { return Vec::new() };
    arr.iter().map(cell_from_json).collect()
}

fn cell_from_json(v: &Value) -> TableCell {
    let text = v
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let runs = v
        .get("runs")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(run_from_json).collect::<Vec<_>>())
        .unwrap_or_else(|| {
            if text.is_empty() {
                Vec::new()
            } else {
                vec![Run { len: text.len(), marks: Marks::default() }]
            }
        });
    let mut rt = RichText { text, runs };
    rt.normalize_runs();
    TableCell::new(rt)
}

fn align_tag(a: Align) -> &'static str {
    match a {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
        Align::Justify => "justify",
    }
}

fn align_from_tag(s: &str) -> Align {
    match s {
        "center" => Align::Center,
        "right" => Align::Right,
        "justify" => Align::Justify,
        _ => Align::Left,
    }
}

// ---- Convenience: turn a row's columns into a `Block` --------------------

/// Columns pulled from the `blocks` SQL row, in storage order.
pub struct RawBlockRow {
    pub id: i64,
    pub kind: String,
    pub text: String,
    pub runs_json: String,
    pub attrs_json: String,
    pub depth: i64,
}

pub fn row_to_block(row: RawBlockRow) -> Block {
    let kind = kind_from_tag(&row.kind, &row.attrs_json);
    let runs = runs_from_json(&row.runs_json, row.text.len());
    let mut b = Block::new(BlockId(row.id as u64), kind);
    b.text = RichText { text: row.text, runs };
    // A stored or synced row's runs may not fit its text.
    b.text.normalize_runs();
    b.depth = row.depth.clamp(0, 15) as u8;
    b.anchor = anchor_from_attrs(&row.attrs_json);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_anchor_is_kept_in_attrs() {
        for kind in [BlockKind::Text, BlockKind::Heading { level: 2 }, BlockKind::Todo { done: true }, BlockKind::Code { lang: None }] {
            let mut b = Block::new(BlockId(3), kind.clone());
            b.text = RichText::plain("hello");
            b.anchor = Some("ab12cd".into());
            let attrs = block_attrs_json(&b);
            let back = row_to_block(RawBlockRow { id: 3, kind: kind_tag(&kind).into(), text: "hello".into(), runs_json: String::new(), attrs_json: attrs.clone(), depth: 0 });
            assert_eq!(back.kind, kind, "{attrs}");
            assert_eq!(back.anchor.as_deref(), Some("ab12cd"), "{attrs}");
            b.anchor = None;
            assert_eq!(block_attrs_json(&b), attrs_to_json(&kind), "no anchor: as before");
        }
        // An old row without one.
        let old = row_to_block(RawBlockRow { id: 1, kind: "Heading".into(), text: "h".into(), runs_json: String::new(), attrs_json: r#"{"level":2}"#.into(), depth: 0 });
        assert_eq!(old.anchor, None);
    }

    #[test]
    fn image_width_round_trips_and_old_rows_load() {
        let k = BlockKind::Image { src: "ab12cd34-cat.png".into(), alt: Some("a cat".into()), width: Some(320.5) };
        assert_eq!(kind_from_tag(kind_tag(&k), &attrs_to_json(&k)), k);
        let natural = BlockKind::Image { src: "x.png".into(), alt: None, width: None };
        assert!(!attrs_to_json(&natural).contains("width"));
        assert_eq!(kind_from_tag("Image", &attrs_to_json(&natural)), natural);
        // A row written before `width` existed.
        assert_eq!(
            kind_from_tag("Image", r#"{"src":"old.png","alt":"old"}"#),
            BlockKind::Image { src: "old.png".into(), alt: Some("old".into()), width: None }
        );
    }

    #[test]
    fn plain_text_roundtrips() {
        let mut b = Block::new(BlockId(1), BlockKind::Text);
        b.text = RichText::plain("hello");
        let kind = kind_tag(&b.kind).to_string();
        let runs = runs_to_json(&b.text.runs);
        let attrs = attrs_to_json(&b.kind);
        let round = row_to_block(RawBlockRow {
            id: 1,
            kind,
            text: b.text.text.clone(),
            runs_json: runs,
            attrs_json: attrs,
            depth: 0,
        });
        assert!(matches!(round.kind, BlockKind::Text));
        assert_eq!(round.text.text, "hello");
        assert_eq!(round.text.runs_len(), 5);
    }

    /// A table in the stored form from before cells could be edited (the
    /// words are made up) loads and saves back byte for byte; a dragged width and a
    /// header row turned off are kept too.
    #[test]
    fn a_stored_table_saves_back_unchanged() {
        let stored = r#"{"cols":["left","center","right"],"rows":[[{"text":"Item","runs":[{"len":4}]},{"text":"Where kept","runs":[{"len":10}]},{"text":"Painted red","runs":[{"len":11}]}],[{"text":"oak_bench()","runs":[{"len":11,"code":true}]},{"text":"one leg","runs":[{"len":4},{"len":3,"bold":true}]},{"text":"after noon set_kettle(3) is done","runs":[{"len":11},{"len":13,"code":true},{"len":8}]}]]}"#;
        let load = |attrs: &str| {
            row_to_block(RawBlockRow {
                id: 7,
                kind: "Table".into(),
                text: String::new(),
                runs_json: String::new(),
                attrs_json: attrs.to_string(),
                depth: 0,
            })
        };
        let b = load(stored);
        let BlockKind::Table(t) = &b.kind else { panic!("{:?}", b.kind) };
        assert_eq!((t.rows.len(), t.cols(), t.header, t.widths.clone()), (2, 3, true, None));
        assert!(t.rows[1][1].text.marks_at_run(5).bold, "marks kept");
        assert_eq!(block_attrs_json(&b), stored);
        let mut t = t.clone();
        t.widths = Some(vec![120., 200.5, 96.]);
        t.header = false;
        let again = load(&attrs_to_json(&BlockKind::Table(t.clone())));
        assert_eq!(again.kind, BlockKind::Table(t));
        assert!(matches!(&again.kind, BlockKind::Table(t) if t.widths == Some(vec![120., 200.5, 96.]) && !t.header));
    }

    #[test]
    fn heading_roundtrips_level() {
        let b = Block::new(BlockId(2), BlockKind::Heading { level: 3 });
        let kind = kind_tag(&b.kind).to_string();
        let attrs = attrs_to_json(&b.kind);
        let round = row_to_block(RawBlockRow {
            id: 2,
            kind,
            text: String::new(),
            runs_json: String::new(),
            attrs_json: attrs,
            depth: 0,
        });
        assert!(matches!(round.kind, BlockKind::Heading { level: 3 }));
    }

    #[test]
    fn table_roundtrips_shape_and_align() {
        let t = Table {
            col_aligns: vec![Align::Left, Align::Right],
            rows: vec![
                vec![TableCell::plain("a"), TableCell::plain("b")],
                vec![TableCell::plain("1"), TableCell::plain("2")],
            ],
            ..Table::default()
        };
        let b = Block::new(BlockId(3), BlockKind::Table(t));
        let attrs = attrs_to_json(&b.kind);
        let round = row_to_block(RawBlockRow {
            id: 3,
            kind: kind_tag(&b.kind).to_string(),
            text: String::new(),
            runs_json: String::new(),
            attrs_json: attrs,
            depth: 0,
        });
        let BlockKind::Table(round_t) = round.kind else { panic!() };
        assert_eq!(round_t.col_aligns, vec![Align::Left, Align::Right]);
        assert_eq!(round_t.rows.len(), 2);
        assert_eq!(round_t.rows[0][0].text.text, "a");
        assert_eq!(round_t.rows[1][1].text.text, "2");
    }

    #[test]
    fn runs_omit_defaults_and_restore() {
        let runs = vec![
            Run { len: 2, marks: Marks::default() },
            Run {
                len: 4,
                marks: Marks { bold: true, italic: true, ..Marks::default() },
            },
            Run { len: 3, marks: Marks::default() },
        ];
        let j = runs_to_json(&runs);
        assert!(j.contains("\"bold\":true"));
        let back = runs_from_json(&j, 9);
        assert_eq!(back.len(), 3);
        assert!(back[1].marks.bold);
        assert!(back[1].marks.italic);
    }

    /// The block as read, and its runs checked: they cover the text
    /// exactly, on char boundaries, none empty; the text is all there.
    fn read(text: &str, runs_json: &str) -> RichText {
        let b = row_to_block(RawBlockRow { id: 1, kind: "Text".into(), text: text.into(), runs_json: runs_json.into(), attrs_json: String::new(), depth: 0 });
        fits(&b.text, text);
        b.text
    }

    fn fits(rt: &RichText, text: &str) {
        assert_eq!(rt.text, text, "no text lost");
        assert_eq!(rt.runs_len(), text.len(), "runs cover the text: {:?}", rt.runs);
        let mut at = 0;
        for r in &rt.runs {
            assert!(r.len > 0, "no empty runs: {:?}", rt.runs);
            at += r.len;
            assert!(text.is_char_boundary(at), "run ends inside a character at {at}: {:?}", rt.runs);
        }
        for (r, _) in rt.spans() {
            let _ = &rt.text[r];
        }
    }

    #[test]
    fn runs_longer_than_the_text_are_cut_at_its_end() {
        let rt = read("hello", r#"[{"len":3,"bold":true},{"len":10}]"#);
        assert_eq!(rt.runs.iter().map(|r| (r.len, r.marks.bold)).collect::<Vec<_>>(), vec![(3, true), (2, false)]);
    }

    #[test]
    fn runs_shorter_than_the_text_end_with_plain_text() {
        let rt = read("hello world", r#"[{"len":5,"bold":true}]"#);
        assert_eq!(rt.runs.iter().map(|r| (r.len, r.marks.bold)).collect::<Vec<_>>(), vec![(5, true), (6, false)]);
    }

    #[test]
    fn a_run_ending_inside_a_character_moves_back_to_its_start() {
        // é and 好 are 2 and 3 bytes, ✅ is 3.
        for (text, cut) in [("café au lait", 4), ("你好吗", 4), ("done ✅ yes", 6)] {
            let json = format!(r#"[{{"len":{cut},"italic":true}},{{"len":100}}]"#);
            let rt = read(text, &json);
            assert!(rt.runs[0].len < cut && rt.runs[0].marks.italic, "{text}: {:?}", rt.runs);
        }
    }

    #[test]
    fn empty_runs_are_dropped() {
        let rt = read("abc", r#"[{"len":0,"bold":true},{"len":3},{"len":0}]"#);
        assert_eq!(rt.runs.len(), 1);
    }

    #[test]
    fn an_absurd_length_is_cut_too() {
        let rt = read("abc", &format!(r#"[{{"len":1}},{{"len":{}}},{{"len":{}}}]"#, u64::MAX, u64::MAX));
        assert_eq!(rt.runs.iter().map(|r| r.len).collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn a_table_cells_runs_are_fixed_the_same_way() {
        let attrs = format!(r#"{{"cols":["left","left"],"rows":[[{{"text":"好的","runs":[{{"len":4,"bold":true}}]}},{{"text":"ab","runs":[{{"len":{}}}]}}]]}}"#, u64::MAX);
        let b = row_to_block(RawBlockRow { id: 1, kind: "Table".into(), text: String::new(), runs_json: String::new(), attrs_json: attrs, depth: 0 });
        let BlockKind::Table(t) = &b.kind else { panic!("not a table") };
        fits(&t.rows[0][0].text, "好的");
        fits(&t.rows[0][1].text, "ab");
    }

    #[test]
    fn runs_that_fit_are_read_exactly_as_written() {
        let json = r#"[{"len":5,"bold":true},{"len":1},{"len":5,"link":"x"},{"len":4,"code":true}]"#;
        let rt = read("hello été ✅", json);
        assert_eq!(runs_to_json(&rt.runs), json);
    }
}
