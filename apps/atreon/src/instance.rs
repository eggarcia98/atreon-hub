//! `atreon instance init|check`.

use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};
use atreon_instance::{Config, InstanceLock, ManagedRoot};
use atreon_store::Store;

use crate::InitArgs;

pub fn init(config_path: &Path, args: InitArgs) -> Result<ExitCode> {
    let config = Config::generate(args.name, args.port, args.root, args.exclude)?;
    config
        .validate()
        .map_err(anyhow::Error::msg)
        .context("invalid arguments")?;

    // Validate the managed root before writing anything, so a bad root never
    // leaves an orphan config behind.
    ManagedRoot::preflight_create(&config).context("managed root failed validation")?;

    // Write the config next: it records intent, and `create_new` guarantees
    // an existing instance is never overwritten.
    config
        .write_new(config_path)
        .context("could not write config")?;

    let created = (|| -> Result<ManagedRoot> {
        let root = ManagedRoot::create(&config).context("could not create managed root")?;
        let _lock = InstanceLock::acquire(&root)?;
        let mut store =
            Store::create(&root.database_path()).context("could not create database")?;
        store.bind_instance(config.instance.id, &config.instance.name)?;
        Ok(root)
    })();

    let root = created.with_context(|| {
        format!(
            "instance initialization failed after writing {}; \
             inspect the managed root, then remove the config to retry",
            config_path.display()
        )
    })?;

    println!(
        "Initialized instance {} ({})",
        config.instance.name, config.instance.id
    );
    println!("  config:       {}", config_path.display());
    println!("  managed root: {}", root.path().display());
    println!("  port:         {}", config.server.port);
    println!("  token:        stored in the config file (not printed)");
    Ok(ExitCode::SUCCESS)
}

pub fn check(config_path: &Path) -> Result<ExitCode> {
    let config = Config::load(config_path).context("could not load config")?;
    let root = ManagedRoot::open(&config).context("managed root failed validation")?;
    let _lock = InstanceLock::acquire(&root)?;
    let store = Store::open_existing(&root.database_path())?;
    store.verify_instance(config.instance.id, &config.instance.name)?;

    println!(
        "Instance {} ({}) is valid",
        config.instance.name, config.instance.id
    );
    println!("  managed root:   {}", root.path().display());
    println!("  port:           {}", config.server.port);
    println!(
        "  schema version: {} (supported {})",
        store.schema_version()?,
        Store::supported_schema_version()
    );
    let pending = store.running_operations()?.len();
    if pending > 0 {
        println!("  unfinished operations: {pending} (reconciled on the next change)");
    }
    Ok(ExitCode::SUCCESS)
}

pub fn token(config_path: &Path) -> Result<ExitCode> {
    let config = Config::load(config_path).context("could not load config")?;
    println!("{}", config.auth.token.expose());
    Ok(ExitCode::SUCCESS)
}

pub fn active_runs(config_path: &Path, require_none: bool) -> Result<ExitCode> {
    let config = Config::load(config_path).context("could not load config")?;
    let root = ManagedRoot::open(&config).context("managed root failed validation")?;
    let count = atreon_store::unfinished_runs(&root.database_path())?;
    println!("{count}");
    if require_none && count > 0 {
        anyhow::bail!(
            "instance {} has {count} unfinished run(s); stop them before upgrading",
            config.instance.name
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// UTC time as `20261201T101500Z`, for backup directory names.
fn backup_stamp() -> String {
    use time::macros::format_description;
    time::OffsetDateTime::now_utc()
        .format(format_description!(
            "[year][month][day]T[hour][minute][second]Z"
        ))
        .unwrap_or_else(|_| "unknown-time".into())
}

pub fn backup(config_path: &Path, dest: Option<std::path::PathBuf>) -> Result<ExitCode> {
    use std::fs::DirBuilder;
    use std::os::unix::fs::DirBuilderExt;

    let config = Config::load(config_path).context("could not load config")?;
    let root = ManagedRoot::open(&config).context("managed root failed validation")?;
    let dest = match dest {
        Some(dest) => dest,
        None => {
            let home = std::env::var_os("HOME").context("HOME is not set")?;
            std::path::PathBuf::from(home)
                .join(".local/state/atreon")
                .join(config.instance.name.as_str())
                .join("backups")
                .join(backup_stamp())
        }
    };
    if let Some(parent) = dest.parent() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .with_context(|| format!("could not create {}", parent.display()))?;
    }
    // A new directory, so an earlier backup is never overwritten.
    DirBuilder::new()
        .mode(0o700)
        .create(&dest)
        .with_context(|| format!("could not create backup directory {}", dest.display()))?;
    atreon_store::backup_database(&root.database_path(), &dest.join("manager.db"))
        .context("database backup failed")?;
    let config_copy = dest.join("config.toml");
    std::fs::copy(config_path, &config_copy)
        .with_context(|| format!("could not copy {}", config_path.display()))?;
    std::fs::set_permissions(
        &config_copy,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )?;
    println!(
        "Backed up instance {} to {}",
        config.instance.name,
        dest.display()
    );
    Ok(ExitCode::SUCCESS)
}
