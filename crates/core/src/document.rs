//! A `Document` owns its blocks. Dates are Unix seconds so core stays
//! chrono-free; the UI formats them. Loaders fill them from storage, the
//! save path keeps them in sync. Zero on a freshly-constructed doc means
//! "not yet saved" — callers that care set both at creation time.

use crate::block::Block;
use crate::text::RichText;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Document {
    pub title: RichText,
    pub icon: Option<String>,
    pub cover: Option<String>,
    pub blocks: Vec<Block>,
    /// Unix seconds; 0 until a loader or save path fills it in.
    pub created_at: i64,
    pub modified_at: i64,
}

#[cfg(test)]
mod tests {
    use crate::*;

    #[test]
    fn empty_document_defaults() {
        let d = Document::default();
        assert!(d.blocks.is_empty());
        assert_eq!(d.title.text, "");
        assert_eq!(d.title.runs_len(), 0);
    }

    #[test]
    fn rich_text_plain_covers_text() {
        let t = RichText::plain("hello");
        assert_eq!(t.runs.len(), 1);
        assert_eq!(t.runs_len(), t.text.len());
    }

    #[test]
    fn block_tree_builds() {
        let mut quote = Block::new(BlockId(1), BlockKind::Quote);
        quote.children.push(Block::new(BlockId(2), BlockKind::Text));
        quote.children.push(Block::new(BlockId(3), BlockKind::Bullet));
        assert!(quote.kind.nests());
        assert_eq!(quote.children.len(), 2);
    }

    #[test]
    fn leaf_blocks_do_not_nest() {
        for kind in [
            BlockKind::Text,
            BlockKind::Heading { level: 1 },
            BlockKind::Bullet,
            BlockKind::Todo { done: false },
            BlockKind::Code { lang: None },
        ] {
            assert!(!kind.nests(), "{kind:?} should not nest");
        }
    }

    #[test]
    fn inline_mark_carries_object() {
        let mut t = RichText::plain("x");
        t.runs[0].marks.inline = Some(Inline::Equation("a^2".into()));
        assert_eq!(t.runs_len(), t.text.len());
    }
}
