//! `atreon repo clone|fetch|list|retry|remove`.

use std::process::ExitCode;

use anyhow::{Context, Result};
use atreon_core::RepoId;
use atreon_workspace::Workspace;

use crate::RepoCommand;

pub fn run(ws: &mut Workspace, cmd: RepoCommand) -> Result<ExitCode> {
    match cmd {
        RepoCommand::Clone { id, url, frontend } => {
            let id = match id {
                Some(id) => id,
                None => RepoId::from_remote_url(&url).with_context(|| {
                    format!("could not derive a repository ID from {url:?}; pass --id")
                })?,
            };
            let rec = ws.clone_repository(id, &url, frontend)?;
            println!(
                "Cloned {} into {}",
                rec.id,
                ws.repository_path(&rec.id).display()
            );
        }
        RepoCommand::Retry { id, url } => {
            let rec = ws.retry_clone(&id, url.as_deref())?;
            println!("Cloned {} from {}", rec.id, rec.remote_url);
        }
        RepoCommand::Remove { id } => {
            ws.remove_repository(&id)?;
            println!("Removed {id} from the catalog");
        }
        RepoCommand::Fetch { id } => {
            ws.fetch_repository(&id)?;
            println!("Fetched {id}");
        }
        RepoCommand::List => {
            let repos = ws.repositories()?;
            if repos.is_empty() {
                println!("No repositories.");
            }
            for rec in repos {
                let label = if rec.is_frontend { " [frontend]" } else { "" };
                let base = ws
                    .default_base(&rec.id)
                    .ok()
                    .flatten()
                    .map(|b| format!("  default {b}"))
                    .unwrap_or_default();
                println!("{}{label}  {}  {}{base}", rec.id, rec.state, rec.remote_url);
                if let Some(err) = rec.last_error {
                    println!("    last error: {err}");
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
