//! `atreon serve`.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use atreon_api::{AgentCli, AppState, InstanceInfo, Tools, UpdateChannel};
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
    // Default subagents and orchestrators, installed once; then each
    // orchestrator file follows its saved setting.
    for line in atreon_adapters::sync_agents_at_start(&atreon_adapters::AgentLayout {
        home: &tools.home,
        config_home: tools.config_home.as_deref(),
        data_dir: &workspace.root().data_dir(),
    }) {
        eprintln!("{line}");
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
        commit: Some(env!("ATREON_COMMIT").to_owned()).filter(|c| !c.is_empty()),
        dirty: env!("ATREON_DIRTY") == "1",
        update: update_channel(&config, config_path, &home, web_dir.as_deref()),
    };
    let instance_update = instance.update.clone();
    let instance_commit = instance.commit.clone();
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
        // Settle an update the previous process left. Only now, with the
        // database migrated and the port bound, does it count as started.
        if let UpdateChannel::Developer { paths, .. } = &instance_update {
            match atreon_update::reconcile(paths, instance_commit.as_deref()) {
                Ok(Some(job)) => match job.state {
                    atreon_update::JobState::Succeeded => {
                        eprintln!("Update to {} succeeded", job.target)
                    }
                    _ => eprintln!(
                        "Update to {} did not finish: {}",
                        job.target,
                        job.error.as_deref().unwrap_or("unknown reason")
                    ),
                },
                Ok(None) => {}
                Err(e) => eprintln!("warning: could not check the last update: {e}"),
            }
            state.set_update_job(atreon_update::JobStore::new(paths).load().ok().flatten());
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
        let restart = state.clone();
        let stop = async move {
            tokio::select! {
                () = shutdown_signal() => {}
                () = restart.restart_requested() => {}
            }
        };
        let server = atreon_api::serve(
            listener,
            atreon_api::router(state.clone(), web_dir),
            stop,
        );
        // After an update, open terminals and long requests get a few
        // seconds to close; the restart never waits on them for long.
        let waiting = state.clone();
        let deadline = async move {
            waiting.restart_requested().await;
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        };
        let result = tokio::select! {
            result = server => result.context("server failed"),
            () = deadline => {
                eprintln!("Restart: closing the remaining connections.");
                Ok(())
            }
        };
        state.shutdown_devices().await;
        result?;
        Ok::<_, anyhow::Error>(state.exit_code())
    })?
    .map_or_else(
        || {
            eprintln!("Server stopped; its agents were ended.");
            Ok(ExitCode::SUCCESS)
        },
        |code| {
            eprintln!("Server stopped to restart on the updated version; its agents were ended.");
            Ok(ExitCode::from(code))
        },
    )
}

/// Whether the web UI may update this instance: it needs an `[update]`
/// section, a systemd service to restart it, and the binary and web UI at
/// the paths `atreon install` uses, which the update replaces.
fn update_channel(
    config: &Config,
    config_path: &Path,
    home: &Path,
    web_dir: Option<&Path>,
) -> UpdateChannel {
    let Some(update) = &config.update else {
        return UpdateChannel::Unavailable(
            "Add an [update] section to the instance config to update from here.".into(),
        );
    };
    if std::env::var_os("INVOCATION_ID").is_none() {
        return UpdateChannel::Unavailable(
            "The server is not running as a systemd service, so it cannot restart itself.".into(),
        );
    }
    let paths = atreon_update::Paths::new(home, config.instance.name.as_str());
    let exe = std::env::current_exe().ok();
    if exe.as_deref() != Some(paths.bin.as_path()) {
        return UpdateChannel::Unavailable(format!(
            "The running binary is not {}; install it with `atreon install`.",
            paths.bin.display()
        ));
    }
    if web_dir != Some(paths.web.as_path()) {
        return UpdateChannel::Unavailable(format!(
            "The web UI is not served from {}.",
            paths.web.display()
        ));
    }
    let Ok(config) = config_path.canonicalize() else {
        return UpdateChannel::Unavailable("The config path could not be resolved.".into());
    };
    UpdateChannel::Developer {
        repository: update.repository.clone(),
        branch: update.branch.clone(),
        paths: Box::new(paths),
        config,
    }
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
