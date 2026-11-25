//! `ai-manager` command-line entry point.

use std::path::PathBuf;
use std::process::ExitCode;

use aim_core::InstanceName;
use aim_instance::{Config, InstanceLock, ManagedRoot};
use aim_store::Store;
use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "ai-manager", version, about = "AI Session Manager")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create or validate an instance.
    #[command(subcommand)]
    Instance(InstanceCommand),
}

#[derive(Debug, Subcommand)]
enum InstanceCommand {
    /// Create a new instance: config file, managed root and database.
    Init(InitArgs),
    /// Validate an existing instance without changing it.
    Check(CheckArgs),
}

#[derive(Debug, Args)]
struct InitArgs {
    /// Path of the config file to create (must not exist).
    #[arg(long)]
    config: PathBuf,
    /// Instance name, for example `dev` or `prod`.
    #[arg(long)]
    name: InstanceName,
    /// Absolute managed root (absent or an empty private directory).
    #[arg(long)]
    root: PathBuf,
    /// Loopback port for the server.
    #[arg(long)]
    port: u16,
    /// Absolute path the managed root must not overlap (repeatable), such as
    /// the other instance's root or the source checkout.
    #[arg(long = "exclude")]
    exclude: Vec<PathBuf>,
}

#[derive(Debug, Args)]
struct CheckArgs {
    /// Path of the instance config file.
    #[arg(long)]
    config: PathBuf,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Instance(InstanceCommand::Init(args)) => init(args),
        Command::Instance(InstanceCommand::Check(args)) => check(args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn init(args: InitArgs) -> Result<()> {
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
        .write_new(&args.config)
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
            args.config.display()
        )
    })?;

    println!(
        "Initialized instance {} ({})",
        config.instance.name, config.instance.id
    );
    println!("  config:       {}", args.config.display());
    println!("  managed root: {}", root.path().display());
    println!("  port:         {}", config.server.port);
    println!("  token:        stored in the config file (not printed)");
    Ok(())
}

fn check(args: CheckArgs) -> Result<()> {
    let config = Config::load(&args.config).context("could not load config")?;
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
    Ok(())
}
