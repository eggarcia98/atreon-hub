//! Links tool sessions to the native conversations they created, for tools
//! whose session ID cannot be chosen at launch (Codex).
//!
//! A background task looks every few seconds for recent sessions without a
//! native ID and asks the adapter which conversations the tool recorded in
//! that session's anchor worktree since it started. The earliest one not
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
/// Sessions older than this are no longer checked.
const WINDOW: time::Duration = time::Duration::hours(24);
/// Allowance for clock differences between the server and the tool.
const SKEW: time::Duration = time::Duration::seconds(5);

/// Starts the background linker on the current Tokio runtime.
pub fn spawn_session_linker(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(INTERVAL);
        loop {
            ticker.tick().await;
            let inner = state.inner.clone();
            let _ = tokio::task::spawn_blocking(move || link_native(&inner)).await;
        }
    });
}

/// One pass: link every pending Codex session whose conversation exists.
/// Returns how many sessions were linked.
pub(crate) fn link_native(inner: &StateInner) -> usize {
    let Ok(codex) = &inner.tools.codex else {
        return 0;
    };
    let now = OffsetDateTime::now_utc();
    let Ok(since) = (now - WINDOW).format(&Rfc3339) else {
        return 0;
    };
    // Collect under the lock, scan files without it, link under it again.
    let pending: Vec<_> = {
        let ws = inner.workspace();
        let Ok(sessions) = ws
            .store()
            .sessions_awaiting_native_id(atreon_adapters::CODEX, &since)
        else {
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
        let candidates = codex.sessions_started_in(&cwd, started - SKEW);
        if candidates.is_empty() {
            continue;
        }
        let mut ws = inner.workspace();
        for candidate in candidates {
            match ws.store_mut().link_native_session(session, &candidate.id) {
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
