//! `atreon serve`.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use atreon_api::{AgentCli, AppState, InstanceInfo, Tools};
use atreon_instance::Config;
use atreon_runtime::{RuntimeConfig, Supervisor};
use atreon_store::Store;
use tokio::net::TcpListener;

pub fn run(config_path: &Path, web_dir: Option<PathBuf>) -> Result<ExitCode> {
    let config = Config::load(config_path).context("could not load config")?;
    let web_dir = match web_dir {
        Some(dir) => {
            let dir = dir
                .canonicalize()
                .with_context(|| format!("web UI directory {}", dir.display()))?;
            if !dir.join("index.html").is_file() {
                bail!("{} has no index.html; build the UI first", dir.display());
            }
            Some(dir)
        }
        None => None,
    };

    // Takes the instance lock for the server's lifetime and reconciles
    // operations a previous process left unfinished.
    let workspace = crate::open_workspace(config_path)?;
    let root = workspace.root().clone();
    let store = Store::open_existing(&root.database_path())?;
    let (supervisor, interrupted) = Supervisor::start(store, root, RuntimeConfig::default())?;
    for run in interrupted {
        eprintln!("run {run} was unfinished when the previous server stopped; marked interrupted");
    }

    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set for the service user")?;
    // Agents record findings with this same binary and config.
    let agent_cli = AgentCli {
        program: std::env::current_exe().context("could not locate the atreon binary")?,
        config: config_path
            .canonicalize()
            .with_context(|| format!("config {}", config_path.display()))?,
    };
    let tools = Tools::detect(&home, Some(agent_cli));
    // Every agent, OpenCode included (it takes no system-prompt text),
    // learns the plan rules from this managed skill.
    if let Some(cli) = &tools.agent_cli {
        // The handoff now comes from the plan: remove the skill earlier
        // versions installed (only the hub's own, marker-tagged copies).
        match atreon_adapters::remove_managed_skill(
            &tools.home,
            tools.config_home.as_deref(),
            atreon_findings::OLD_HANDOFF_SKILL_NAME,
        ) {
            Ok(dirs) if !dirs.is_empty() => {
                eprintln!("Removed the old handoff skill at {}", dirs.join(", "))
            }
            Ok(_) => {}
            Err(why) => eprintln!("warning: old handoff skill not removed: {why}"),
        }
        let skills = [
            (
                "Plan",
                atreon_findings::PLAN_SKILL_NAME,
                atreon_findings::PLAN_SKILL_DESCRIPTION,
                atreon_findings::plan_skill_body(&cli.program),
            ),
            (
                "Pre-room",
                atreon_findings::PRE_ROOM_SKILL_NAME,
                atreon_findings::PRE_ROOM_SKILL_DESCRIPTION,
                atreon_findings::pre_room_skill_body(&cli.program),
            ),
        ];
        for (label, name, description, body) in &skills {
            match atreon_adapters::install_managed_skill(
                &tools.home,
                tools.config_home.as_deref(),
                &atreon_adapters::ManagedSkill {
                    name,
                    description,
                    body,
                },
            ) {
                Ok(dirs) => eprintln!("{label} skill at {}", dirs.join(", ")),
                Err(why) => eprintln!("warning: {label} skill not installed: {why}"),
            }
        }
    }
    match &tools.claude {
        Ok(claude) => {
            let status = claude.status();
            eprintln!(
                "Claude Code {} at {}{}",
                claude.version(),
                claude.program().display(),
                status
                    .problem
                    .map(|p| format!(" (warning: {p})"))
                    .unwrap_or_default()
            );
        }
        Err(why) => eprintln!("Claude Code unavailable: {why}"),
    }
    match &tools.codex {
        Ok(codex) => {
            let status = codex.status();
            eprintln!(
                "Codex {} at {}{}",
                codex.version(),
                codex.program().display(),
                status
                    .problem
                    .map(|p| format!(" (warning: {p})"))
                    .unwrap_or_default()
            );
        }
        Err(why) => eprintln!("Codex unavailable: {why}"),
    }
    match &tools.opencode {
        Ok(opencode) => {
            let status = opencode.status();
            eprintln!(
                "OpenCode {} at {}{}",
                opencode.version(),
                opencode.program().display(),
                status
                    .problem
                    .map(|p| format!(" (warning: {p})"))
                    .unwrap_or_default()
            );
        }
        Err(why) => eprintln!("OpenCode unavailable: {why}"),
    }

    let instance = InstanceInfo {
        name: config.instance.name.clone(),
        id: config.instance.id,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        docs_url: config.docs.as_ref().map(|d| d.url()),
    };
    let state = AppState::new(
        workspace,
        supervisor,
        config.auth.token.clone(),
        instance,
        tools,
    );

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("could not start async runtime")?;
    runtime.block_on(async move {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.server.port))
            .await
            .with_context(|| format!("could not listen on 127.0.0.1:{}", config.server.port))?;
        eprintln!(
            "Instance {} ({}) listening on http://127.0.0.1:{}",
            config.instance.name, config.instance.id, config.server.port
        );
        if web_dir.is_none() {
            eprintln!("No --web-dir given: only the API is available.");
        }
        if let Some(docs) = &config.docs {
            match TcpListener::bind((Ipv4Addr::LOCALHOST, docs.port)).await {
                Ok(listener) => {
                    eprintln!(
                        "Room docs listening on http://127.0.0.1:{} (read-only, no token; publish it only behind an authenticating proxy such as Cloudflare Access)",
                        docs.port
                    );
                    let router = atreon_api::docs_router(state.clone());
                    tokio::spawn(async move {
                        if let Err(e) = atreon_api::serve(listener, router, shutdown_signal()).await {
                            eprintln!("warning: room docs server failed: {e}");
                        }
                    });
                }
                Err(e) => eprintln!(
                    "warning: room docs not served: could not listen on 127.0.0.1:{}: {e}",
                    docs.port
                ),
            }
        }
        atreon_api::spawn_session_linker(state.clone());
        atreon_api::serve(
            listener,
            atreon_api::router(state, web_dir),
            shutdown_signal(),
        )
        .await
        .context("server failed")
    })?;
    eprintln!("Server stopped; its agents were ended.");
    Ok(ExitCode::SUCCESS)
}

/// Completes on Ctrl+C or SIGTERM.
async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        _ = ctrl_c => {}
        () = term => {}
    }
}
