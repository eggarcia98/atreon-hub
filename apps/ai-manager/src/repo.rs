//! `ai-manager repo clone|fetch|list`.

use std::process::ExitCode;

use aim_core::RepoId;
use aim_workspace::Workspace;
use anyhow::{Context, Result};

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
                println!("{}{label}  {}  {}", rec.id, rec.state, rec.remote_url);
                if let Some(err) = rec.last_error {
                    println!("    last error: {err}");
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
