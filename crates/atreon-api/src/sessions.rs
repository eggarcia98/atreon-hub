//! Links tool sessions to the native conversations they created, for tools
//! whose session ID cannot be chosen at launch (Codex, OpenCode).
//!
//! A background task looks every few seconds for recent sessions without a
//! native ID and asks the adapter which conversations the tool recorded in
//! that session's anchor worktree since it started (Codex: its session
//! files; OpenCode: `opencode session list --format json` in that
//! directory). The earliest one not
//! already linked to another session is recorded. One task has at most one
//! active run and every anchor is a distinct directory, so the match is
//! unambiguous in practice. Nothing is read from terminal output.

use std::time::Duration;

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::AppState;
use crate::state::StateInner;

/// How often pending sessions are checked.
const INTERVAL: Duration = Duration::from_secs(3);
/// Codex is checked by reading files: every tick, for a day.
const CODEX_WINDOW: time::Duration = time::Duration::hours(24);
/// OpenCode is asked with a command: every fourth tick, for two hours.
const OPENCODE_EVERY: u64 = 4;
const OPENCODE_WINDOW: time::Duration = time::Duration::hours(2);
/// Allowance for clock differences between the server and the tool.
const SKEW: time::Duration = time::Duration::seconds(5);

/// Starts the background linker on the current Tokio runtime.
pub fn spawn_session_linker(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(INTERVAL);
        let mut tick: u64 = 0;
        loop {
            ticker.tick().await;
            let inner = state.inner.clone();
            let n = tick;
            let _ = tokio::task::spawn_blocking(move || link_native(&inner, n)).await;
            tick = tick.wrapping_add(1);
        }
    });
}

/// One pass over the tools whose session IDs are learned after launch.
/// Returns how many sessions were linked.
pub(crate) fn link_native(inner: &StateInner, tick: u64) -> usize {
    let mut linked = 0;
    if let Ok(codex) = &inner.tools.codex {
        linked += link_tool(inner, atreon_adapters::CODEX, CODEX_WINDOW, |cwd, since| {
            codex
                .sessions_started_in(cwd, since)
                .into_iter()
                .map(|s| s.id)
                .collect()
        });
    }
    if let Ok(opencode) = &inner.tools.opencode
        && tick.is_multiple_of(OPENCODE_EVERY)
    {
        linked += link_tool(
            inner,
            atreon_adapters::OPENCODE,
            OPENCODE_WINDOW,
            |cwd, since| {
                opencode
                    .sessions_started_in(cwd, since)
                    .into_iter()
                    .map(|s| s.id)
                    .collect()
            },
        );
    }
    linked
}

/// Links each pending session of `tool` created within `window` to the
/// earliest conversation `find` reports for its anchor that no other
/// session owns.
fn link_tool(
    inner: &StateInner,
    tool: &str,
    window: time::Duration,
    find: impl Fn(&std::path::Path, OffsetDateTime) -> Vec<String>,
) -> usize {
    let now = OffsetDateTime::now_utc();
    let Ok(since) = (now - window).format(&Rfc3339) else {
        return 0;
    };
    // Collect under the lock, ask the tool without it, link under it again.
    let pending: Vec<_> = {
        let ws = inner.workspace();
        let Ok(sessions) = ws.store().sessions_awaiting_native_id(tool, &since) else {
            return 0;
        };
        sessions
            .into_iter()
            .filter_map(|s| {
                let started = OffsetDateTime::parse(&s.created_at, &Rfc3339).ok()?;
                Some((s.id, ws.worktree_path(s.task_id, &s.anchor_repo), started))
            })
            .collect()
    };
    let mut linked = 0;
    for (session, cwd, started) in pending {
        let candidates = find(&cwd, started - SKEW);
        if candidates.is_empty() {
            continue;
        }
        let mut ws = inner.workspace();
        for id in candidates {
            match ws.store_mut().link_native_session(session, &id) {
                Ok(true) => {
                    linked += 1;
                    break;
                }
                Ok(false) => continue,
                Err(_) => break,
            }
        }
    }
    linked
}
