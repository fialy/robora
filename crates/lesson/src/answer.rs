//! Claude's answer as the one JSON value the page asked for.

use serde_json::Value;

/// The value in `text`, read as claude.ai reads it for a page: all of it;
/// else what's in its one code fence; else from the first bracket to the
/// last. `None`: no JSON there.
pub fn value(text: &str) -> Option<Value> {
    let whole = |s: &str| serde_json::from_str::<Value>(s.trim()).ok();
    let fenced = || {
        let mut parts = text.split("```");
        let (_, inside, _) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        let word = inside.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(inside.len());
        whole(inside).or_else(|| whole(&inside[word..]))
    };
    let bracketed = || {
        let (from, to) = (text.find(['{', '['])?, text.rfind(['}', ']'])?);
        whole(text.get(from..=to)?)
    };
    whole(text).or_else(fenced).or_else(bracketed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_answer_is_one_json_value_or_none() {
        let a = json!({"have": "a", "n": [1, 2]});
        for text in [
            r#"{"have":"a","n":[1,2]}"#,
            "```json\n{\"have\":\"a\",\"n\":[1,2]}\n```",
            "Here it is:\n```\n{\"have\":\"a\",\"n\":[1,2]}\n```\nGood luck.",
            "Sure. {\"have\":\"a\",\"n\":[1,2]} Good luck.",
        ] {
            assert_eq!(value(text), Some(a.clone()), "{text}");
        }
        assert_eq!(value("[1]"), Some(json!([1])));
        for text in ["", "no", "{\"have\":", "{\"a\":1} and {\"b\":2}", "} {"] {
            assert_eq!(value(text), None, "{text}");
        }
    }

    #[test]
    fn script_in_an_answer_stays_text() {
        let v = value(r#"{"have":"</script><script>alert(1)</script>\u2028'"}"#).unwrap();
        assert_eq!(v["have"], "</script><script>alert(1)</script>\u{2028}'");
    }
}
