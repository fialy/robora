//! In-memory types the editor draws. They mirror the file format closely so
//! that loading, editing and saving loses nothing. No GPUI, no serde: plain
//! std only so a format or editing engine can be tested without a window.

pub mod ai_access;
pub mod block;
pub mod document;
pub mod editor;
pub mod format;
#[cfg(feature = "highlight")]
pub mod highlight;
pub mod library;
pub mod links;
pub mod list;
pub mod search;
pub mod text;
pub mod tree_drop;
pub mod tree_nav;

pub use block::{Align, Block, BlockId, BlockKind, Color, Table, TableCell, clean_clip_name, clip_shown, give_new_ids};
pub use document::Document;
pub use editor::{Core, PastePlace, Pos, Sel};
pub use library::{CardState, Library};
pub use text::{DocId, Inline, Marks, RichText, Run};
