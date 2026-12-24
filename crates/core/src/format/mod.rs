//! Format readers and writers. Each sub-module targets one format.
//!
//! - `markdown` — parse markdown into blocks and write blocks back out as
//!   markdown. Also home to small helpers like `strip_markdown` that
//!   understand markdown tokens.
//! - `export` — a note, or a note and the notes under it, planned as
//!   Markdown files and the copies beside them (export-markdown.md).
//! - `html` — a note as one self-contained page to print to PDF
//!   (export-pdf.md).

pub mod export;
pub mod html;
pub mod markdown;

pub mod spoken;
