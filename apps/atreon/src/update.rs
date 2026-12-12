//! `atreon update`: helpers for updates from the web UI.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use atreon_instance::{Config, InstanceLock, ManagedRoot};
use atreon_store::Store;
use atreon_update::{JobState, JobStore, Paths};
use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub enum UpdateCommand {
    /// Run by the rollback unit when the instance fails to start: puts the
    /// previous version back if an update from the web UI is the cause, and
    /// fails otherwise (so the unit does not start the instance again).
    #[command(hide = true)]
    RollBackFailed,
}

pub fn run(config_path: &Path, cmd: UpdateCommand) -> Result<ExitCode> {
    match cmd {
        UpdateCommand::RollBackFailed => roll_back_failed(config_path),
    }
}

fn roll_back_failed(config_path: &Path) -> Result<ExitCode> {
    let config = Config::load(config_path).context("could not load config")?;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")?;
    let paths = Paths::new(&home, config.instance.name.as_str());
    let store = JobStore::new(&paths);
    let Some(mut job) = store.load().context("could not read the last update")? else {
        bail!("no update from the web UI is recorded; nothing to roll back");
    };
    if job.state != JobState::Restarting {
        bail!(
            "the last update is not waiting to start (it is {:?}); nothing to roll back",
            job.state
        );
    }
    let root = ManagedRoot::open(&config).context("managed root failed validation")?;
    // The instance is down; hold its lock so nothing starts meanwhile.
    let _lock = InstanceLock::acquire(&root)?;

    // The new version may have migrated the database before it failed. It
    // never served a request (the job is still `restarting`), so the backup
    // taken just before the swap is the current data.
    let db = root.database_path();
    let found = atreon_store::database_schema_version(&db)?;
    let supported = Store::supported_schema_version();
    let mut restored = None;
    if found > supported {
        let backup = job
            .backup
            .as_ref()
            .map(|dir| dir.join("manager.db"))
            .context("the database was migrated but the update recorded no backup")?;
        atreon_store::restore_database(&backup, &db)
            .with_context(|| format!("could not restore {}", backup.display()))?;
        restored = Some(backup);
    }
    atreon_update::rollback(&paths).context("could not put the previous version back")?;
    let mut why = format!(
        "the new version {} did not start; the previous version was put back",
        job.target
    );
    if let Some(backup) = &restored {
        why.push_str(&format!(
            " and the database restored from {}",
            backup.display()
        ));
    }
    job.set(JobState::Failed, Some(why.clone()));
    store.save(&job).context("could not record the rollback")?;
    println!("{why}.");
    Ok(ExitCode::SUCCESS)
}
