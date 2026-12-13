//! `atreon open-url`: opens a link in the operator's own browser.
//!
//! Agents run on the server, where no browser can be opened. The hub sets
//! `BROWSER` to this command for every run, so a tool that opens a link
//! (Codex, `gh --web`, anything that honours `BROWSER`) calls it instead.
//! It writes a private OSC sequence to the run's terminal; the web UI
//! receives it with the terminal output and offers the link, which opens
//! on the operator's computer after a click (see `TerminalView.svelte`).
//! The link is data: only `http` and `https` are passed on, and nothing
//! opens without the operator's click.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};

/// The OSC number the web UI listens for. Private to Atreon Hub.
pub(crate) const OPEN_URL_OSC: u16 = 7717;

/// The longest link passed on, in bytes.
const MAX_URL_BYTES: usize = 4096;

/// The run's terminal, set by the supervisor (`/dev/pts/<n>`).
const TTY_ENV: &str = "ATREON_TTY";

pub(crate) fn run(url: &str) -> Result<ExitCode> {
    let sequence = sequence(url)?;
    let mut last_err = None;
    for path in terminals() {
        match write_to(&path, &sequence) {
            Ok(()) => return Ok(ExitCode::SUCCESS),
            Err(e) => last_err = Some(e.context(format!("could not write to {path}"))),
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("no terminal to send the link to")))
        .context("the link can only be opened from a run started by Atreon Hub")
}

/// The OSC sequence that asks the attached client to offer `url`.
pub(crate) fn sequence(url: &str) -> Result<Vec<u8>> {
    let url = url.trim();
    if url.len() > MAX_URL_BYTES {
        bail!("the link is longer than {MAX_URL_BYTES} bytes");
    }
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        bail!("only http and https links can be opened");
    }
    // Control characters (ESC, BEL, C1) would end or break the sequence.
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("the link contains spaces or control characters");
    }
    Ok(format!("\x1b]{OPEN_URL_OSC};{url}\x07").into_bytes())
}

/// Where to write: the run's own terminal first (it reaches the client even
/// from inside tmux or a detached child), then the controlling terminal.
fn terminals() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(tty) = std::env::var(TTY_ENV)
        && is_pts(&tty)
    {
        out.push(tty);
    }
    out.push("/dev/tty".to_owned());
    out
}

fn is_pts(path: &str) -> bool {
    path.strip_prefix("/dev/pts/")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn write_to(path: &str, bytes: &[u8]) -> Result<()> {
    let mut tty = OpenOptions::new()
        .write(true)
        .open(Path::new(path))
        .context("open")?;
    // One write, so the sequence is not split by the agent's own drawing.
    tty.write_all(bytes).context("write")?;
    tty.flush().context("flush")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_links_become_one_sequence() {
        let s = sequence(" https://github.com/o/r/pull/6?x=1&y=2#c \n").unwrap();
        assert_eq!(s, b"\x1b]7717;https://github.com/o/r/pull/6?x=1&y=2#c\x07");
    }

    #[test]
    fn other_links_are_refused() {
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ftp://example.com",
            "example.com",
            "https://a\x07b",
            "https://a\x1b]52;c;x",
            "https://a\u{9c}b",
            "https://a b",
        ] {
            assert!(sequence(bad).is_err(), "{bad:?}");
        }
        assert!(sequence(&format!("https://{}", "a".repeat(MAX_URL_BYTES))).is_err());
    }

    #[test]
    fn only_pts_paths_are_used() {
        assert!(is_pts("/dev/pts/12"));
        assert!(!is_pts("/dev/pts/"));
        assert!(!is_pts("/dev/pts/../sda"));
        assert!(!is_pts("/tmp/x"));
    }
}
