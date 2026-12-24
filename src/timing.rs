//! Timing marks for measuring the AI's turns (docs/tasks/agent-speed.md),
//! off unless asked for: `LSKILLS_TIMING=<file>` appends one line per
//! event, `<unix ms> <pid> <event>`, from the app and its `--mcp-server`
//! child alike. Events are names and tool names, never note text.

use std::io::Write;
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn file() -> Option<&'static std::path::Path> {
    static PATH: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| std::env::var_os("LSKILLS_TIMING").filter(|v| !v.is_empty()).map(Into::into)).as_deref()
}

pub fn on() -> bool {
    file().is_some()
}

pub fn mark(event: &str) {
    let Some(path) = file() else { return };
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    // One write per line: the app and its child append to the same file.
    let line = format!("{ms} {} {event}\n", std::process::id());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// Marks `<name> <ms>` with how long it lasted, when dropped.
pub struct Span(Option<(String, Instant)>);

pub fn span(name: impl Into<String>) -> Span {
    Span(on().then(|| (name.into(), Instant::now())))
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((name, at)) = self.0.take() {
            mark(&format!("{name} {:.1}ms", at.elapsed().as_secs_f64() * 1000.));
        }
    }
}
