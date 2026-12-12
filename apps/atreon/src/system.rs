//! `atreon install | upgrade | uninstall`: run an instance as a systemd
//! service under a Linux user.
//!
//! Each command first builds a plan of explicit steps from the current state
//! of the system, then prints it (`--dry-run`) or executes it in order. The
//! plan never overwrites an instance's config, managed root, findings or
//! backups; uninstall removes only the service, the binary and the web UI.
//!
//! Layout for user `<u>` (home `<h>`) and instance `<i>`:
//!
//! ```text
//! <h>/.local/bin/atreon                  binary (atreon.prev after an upgrade)
//! <h>/.local/share/atreon-web/           built web UI (atreon-web.prev)
//! <h>/.config/atreon/<i>.toml            instance config (0600)
//! <h>/.local/share/atreon/<i>/           managed root
//! <h>/.local/state/atreon/<i>/backups/   backups
//! /etc/systemd/system/atreon@.service                    shared template
//! /etc/systemd/system/atreon@<i>.service.d/10-instance.conf  user and paths
//! /etc/systemd/system/atreon-rollback@.service           rollback template
//! /etc/systemd/system/atreon-rollback@<i>.service.d/10-instance.conf
//! ```
//!
//! The rollback unit runs when the instance fails to start repeatedly
//! (`OnFailure=`). It puts back the previous version only when an update
//! from the web UI is the cause (see `atreon update roll-back-failed`), as
//! the instance user; as root it runs only `runuser` and `systemctl`.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail};
use atreon_core::InstanceName;
use clap::Args;

/// Minimum Git version (linked worktree features used by the workspace).
const MIN_GIT: (u32, u32) = (2, 36);
/// Where systemd reads administrator unit files.
const SYSTEMD_DIR: &str = "/etc/systemd/system";
/// Native tools reported (not required) at install time, relative to home.
const TOOL_PATHS: [(&str, &str); 3] = [
    ("Claude Code", ".local/bin/claude"),
    ("Codex", ".local/bin/codex"),
    ("OpenCode", ".opencode/bin/opencode"),
];

#[derive(Debug, Args)]
pub(crate) struct InstallArgs {
    /// Instance name, for example `prod`. The service is `atreon@<name>`.
    #[arg(long)]
    pub instance: InstanceName,
    /// Linux user that runs the instance. Defaults to the user who invoked
    /// sudo. A user given here is created if it does not exist.
    #[arg(long)]
    pub user: Option<String>,
    /// Loopback port of the server.
    #[arg(long, default_value_t = 7400)]
    pub port: u16,
    /// Directory with the built web UI (apps/web/dist).
    #[arg(long)]
    pub web_dir: PathBuf,
    /// Absolute path the managed root must not overlap (repeatable).
    #[arg(long = "exclude")]
    pub exclude: Vec<PathBuf>,
    /// Print the plan without changing anything.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub(crate) struct UpgradeArgs {
    #[arg(long)]
    pub instance: InstanceName,
    /// Linux user that runs the instance (default: the user who invoked sudo).
    #[arg(long)]
    pub user: Option<String>,
    /// Also replace the web UI with this built directory.
    #[arg(long)]
    pub web_dir: Option<PathBuf>,
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, Args)]
pub(crate) struct UninstallArgs {
    #[arg(long)]
    pub instance: InstanceName,
    /// Linux user that runs the instance (default: the user who invoked sudo).
    #[arg(long)]
    pub user: Option<String>,
    #[arg(long)]
    pub dry_run: bool,
}

/// A Linux account from the user database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Account {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: PathBuf,
}

/// Parses one `getent passwd` line: `name:x:uid:gid:gecos:home:shell`.
fn parse_passwd(line: &str) -> Option<Account> {
    let f: Vec<&str> = line.trim_end().split(':').collect();
    if f.len() < 7 {
        return None;
    }
    Some(Account {
        name: f[0].to_owned(),
        uid: f[2].parse().ok()?,
        gid: f[3].parse().ok()?,
        home: PathBuf::from(f[5]),
    })
}

fn lookup_user(name: &str) -> Result<Option<Account>> {
    let out = Command::new("getent")
        .args(["passwd", name])
        .output()
        .context("could not run getent")?;
    if !out.status.success() {
        return Ok(None);
    }
    Ok(parse_passwd(&String::from_utf8_lossy(&out.stdout)))
}

/// Parses `git version 2.43.0` into (2, 43).
fn parse_git_version(text: &str) -> Option<(u32, u32)> {
    let version = text.split_whitespace().nth(2)?;
    let mut parts = version.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Every path an instance uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    pub bin: PathBuf,
    pub bin_prev: PathBuf,
    pub bin_new: PathBuf,
    pub web: PathBuf,
    pub web_prev: PathBuf,
    pub web_new: PathBuf,
    pub config: PathBuf,
    pub root: PathBuf,
    pub state: PathBuf,
    pub template: PathBuf,
    pub dropin_dir: PathBuf,
    pub dropin: PathBuf,
    pub rollback_template: PathBuf,
    pub rollback_dropin_dir: PathBuf,
    pub rollback_dropin: PathBuf,
}

impl Layout {
    pub fn new(home: &Path, instance: &InstanceName, systemd_dir: &Path) -> Self {
        let i = instance.as_str();
        let bin_dir = home.join(".local/bin");
        let share = home.join(".local/share");
        let dropin_dir = systemd_dir.join(format!("atreon@{i}.service.d"));
        let rollback_dropin_dir = systemd_dir.join(format!("atreon-rollback@{i}.service.d"));
        Self {
            bin: bin_dir.join("atreon"),
            bin_prev: bin_dir.join("atreon.prev"),
            bin_new: bin_dir.join("atreon.new"),
            web: share.join("atreon-web"),
            web_prev: share.join("atreon-web.prev"),
            web_new: share.join("atreon-web.new"),
            config: home.join(".config/atreon").join(format!("{i}.toml")),
            root: share.join("atreon").join(i),
            state: home.join(".local/state/atreon").join(i),
            template: systemd_dir.join("atreon@.service"),
            dropin: dropin_dir.join("10-instance.conf"),
            dropin_dir,
            rollback_template: systemd_dir.join("atreon-rollback@.service"),
            rollback_dropin: rollback_dropin_dir.join("10-instance.conf"),
            rollback_dropin_dir,
        }
    }
}

/// The shared unit template; instance settings come from the drop-in.
pub(crate) fn render_template() -> String {
    "# Managed by `atreon install`. Instance settings (user, paths) live in\n\
     # atreon@<instance>.service.d/10-instance.conf.\n\
     [Unit]\n\
     Description=Atreon Hub instance %i\n\
     After=network.target\n\
     # Four failed starts in two minutes: give up, and let the rollback\n\
     # unit undo an update from the web UI if that is the cause.\n\
     StartLimitIntervalSec=120\n\
     StartLimitBurst=4\n\
     OnFailure=atreon-rollback@%i.service\n\
     \n\
     [Service]\n\
     Type=simple\n\
     Restart=on-failure\n\
     RestartSec=5\n\
     TimeoutStopSec=30\n\
     # The server exits with 75 after installing an update: start it again.\n\
     SuccessExitStatus=75\n\
     RestartForceExitStatus=75\n\
     \n\
     [Install]\n\
     WantedBy=multi-user.target\n"
        .to_owned()
}

/// The shared rollback template; the command comes from its drop-in.
pub(crate) fn render_rollback_template() -> String {
    "# Managed by `atreon install`. Started by atreon@%i.service when it fails;\n\
     # the command lives in atreon-rollback@<instance>.service.d/10-instance.conf.\n\
     [Unit]\n\
     Description=Roll back a failed update of Atreon Hub instance %i\n\
     \n\
     [Service]\n\
     Type=oneshot\n"
        .to_owned()
}

/// Finds a system tool in the standard system folders.
fn system_tool(name: &str) -> PathBuf {
    ["/usr/sbin", "/usr/bin", "/sbin", "/bin"]
        .iter()
        .map(|dir| Path::new(dir).join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| Path::new("/usr/bin").join(name))
}

/// The per-instance rollback drop-in. `roll-back-failed` exits non-zero
/// when no update caused the failure, so the instance is then not started
/// again by this unit.
pub(crate) fn render_rollback_dropin(
    account: &Account,
    layout: &Layout,
    instance: &InstanceName,
) -> String {
    let systemctl = system_tool("systemctl");
    format!(
        "# Managed by `atreon install`.\n\
         [Service]\n\
         ExecStart={runuser} -u {user} -- {prev} --config {config} update roll-back-failed\n\
         ExecStartPost={systemctl} reset-failed atreon@{instance}.service\n\
         ExecStartPost={systemctl} start --no-block atreon@{instance}.service\n",
        runuser = system_tool("runuser").display(),
        user = account.name,
        prev = layout.bin_prev.display(),
        config = layout.config.display(),
        systemctl = systemctl.display(),
    )
}

/// Writes the unit files that differ; returns whether systemd must reload.
fn unit_steps(
    steps: &mut Vec<Step>,
    account: &Account,
    layout: &Layout,
    instance: &InstanceName,
) -> bool {
    let l = layout;
    let mut changed = write_if_changed(steps, &l.template, render_template());
    if !exists(&l.dropin_dir) || !exists(&l.rollback_dropin_dir) {
        changed = true;
    }
    changed |= write_if_changed(steps, &l.dropin, render_dropin(account, l));
    changed |= write_if_changed(steps, &l.rollback_template, render_rollback_template());
    changed |= write_if_changed(
        steps,
        &l.rollback_dropin,
        render_rollback_dropin(account, l, instance),
    );
    changed
}

/// The per-instance drop-in: which user runs it and with which files.
/// `PATH` covers the usual per-user tool locations, because agents and
/// their shell commands inherit it; add a later drop-in (`systemctl edit`)
/// for anything else.
pub(crate) fn render_dropin(account: &Account, layout: &Layout) -> String {
    let home = account.home.display();
    format!(
        "# Managed by `atreon install`.\n\
         [Service]\n\
         User={user}\n\
         Group={gid}\n\
         WorkingDirectory={home}\n\
         Environment=PATH={home}/.local/bin:{home}/.cargo/bin:{home}/.local/share/pnpm/bin:{home}/.opencode/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\n\
         Environment=LANG=C.UTF-8\n\
         ExecStart={bin} --config {config} serve --web-dir {web}\n",
        user = account.name,
        gid = account.gid,
        bin = layout.bin.display(),
        config = layout.config.display(),
        web = layout.web.display(),
    )
}

/// One explicit action of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// `useradd --create-home --user-group --shell /bin/bash <name>`.
    CreateUser(String),
    /// Runs `argv` as `user` (via `runuser`), so files get its ownership.
    AsUser {
        user: String,
        argv: Vec<OsString>,
    },
    /// Copies a file and gives it to the account (`install -o -g -m`).
    InstallFile {
        src: PathBuf,
        dst: PathBuf,
        mode: u32,
    },
    /// Copies a directory tree and gives it to the account.
    CopyDir {
        src: PathBuf,
        dst: PathBuf,
    },
    /// Writes a root-owned system file (mode 0644).
    WriteFile {
        path: PathBuf,
        content: String,
    },
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    RemoveFile(PathBuf),
    RemoveDir(PathBuf),
    Systemctl(Vec<String>),
    /// Information only.
    Note(String),
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Step::CreateUser(u) => write!(f, "create user {u}"),
            Step::AsUser { user, argv } => {
                let cmd: Vec<_> = argv.iter().map(|a| a.to_string_lossy()).collect();
                write!(f, "as {user}: {}", cmd.join(" "))
            }
            Step::InstallFile { src, dst, mode } => {
                write!(
                    f,
                    "install {} -> {} ({mode:o})",
                    src.display(),
                    dst.display()
                )
            }
            Step::CopyDir { src, dst } => {
                write!(f, "copy {}/ -> {}/", src.display(), dst.display())
            }
            Step::WriteFile { path, .. } => write!(f, "write {}", path.display()),
            Step::Rename { from, to } => {
                write!(f, "rename {} -> {}", from.display(), to.display())
            }
            Step::RemoveFile(p) => write!(f, "remove {}", p.display()),
            Step::RemoveDir(p) => write!(f, "remove {}/", p.display()),
            Step::Systemctl(args) => write!(f, "systemctl {}", args.join(" ")),
            Step::Note(text) => write!(f, "note: {text}"),
        }
    }
}

fn as_user(account: &Account, argv: &[&dyn AsRef<std::ffi::OsStr>]) -> Step {
    Step::AsUser {
        user: account.name.clone(),
        argv: argv.iter().map(|a| a.as_ref().to_owned()).collect(),
    }
}

fn mkdir_private(account: &Account, dir: &Path) -> Step {
    as_user(account, &[&"mkdir", &"-p", &"-m", &"0700", &dir])
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Writes `content` to `path` unless it already holds exactly that.
fn write_if_changed(steps: &mut Vec<Step>, path: &Path, content: String) -> bool {
    if fs::read_to_string(path).ok().as_deref() == Some(content.as_str()) {
        return false;
    }
    steps.push(Step::WriteFile {
        path: path.to_owned(),
        content,
    });
    true
}

/// Inputs of an install plan, separated from the live system for tests.
pub(crate) struct InstallInputs<'a> {
    pub account: &'a Account,
    pub create_user: bool,
    pub instance: &'a InstanceName,
    pub port: u16,
    pub binary: &'a Path,
    pub web_dir: &'a Path,
    pub exclude: &'a [PathBuf],
    pub systemd_dir: &'a Path,
}

pub(crate) fn plan_install(i: &InstallInputs<'_>) -> Vec<Step> {
    let a = i.account;
    let l = Layout::new(&a.home, i.instance, i.systemd_dir);
    let mut steps = Vec::new();
    if i.create_user {
        steps.push(Step::CreateUser(a.name.clone()));
        steps.push(Step::AsUser {
            user: a.name.clone(),
            argv: vec!["chmod".into(), "0700".into(), a.home.clone().into()],
        });
    }

    if exists(&l.bin) {
        steps.push(Step::Note(format!(
            "{} exists; kept (use `atreon upgrade` to replace it)",
            l.bin.display()
        )));
    } else {
        steps.push(mkdir_private(a, l.bin.parent().expect("bin has a parent")));
        steps.push(Step::InstallFile {
            src: i.binary.to_owned(),
            dst: l.bin.clone(),
            mode: 0o755,
        });
    }

    if exists(&l.web) {
        steps.push(Step::Note(format!("{} exists; kept", l.web.display())));
    } else {
        steps.push(mkdir_private(a, l.web.parent().expect("web has a parent")));
        steps.push(Step::CopyDir {
            src: i.web_dir.to_owned(),
            dst: l.web.clone(),
        });
    }

    if exists(&l.config) {
        steps.push(Step::Note(format!(
            "{} exists; the instance and its data are kept",
            l.config.display()
        )));
    } else {
        steps.push(mkdir_private(
            a,
            l.config.parent().expect("config has a parent"),
        ));
        let port = i.port.to_string();
        let mut argv: Vec<OsString> = vec![
            l.bin.clone().into(),
            "--config".into(),
            l.config.clone().into(),
            "instance".into(),
            "init".into(),
            "--name".into(),
            i.instance.as_str().into(),
            "--port".into(),
            port.into(),
            "--root".into(),
            l.root.clone().into(),
        ];
        for path in i.exclude {
            argv.push("--exclude".into());
            argv.push(path.clone().into());
        }
        steps.push(Step::AsUser {
            user: a.name.clone(),
            argv,
        });
    }
    steps.push(mkdir_private(a, &l.state.join("backups")));

    if unit_steps(&mut steps, a, &l, i.instance) {
        steps.push(Step::Systemctl(vec!["daemon-reload".into()]));
    }
    let unit = format!("atreon@{}", i.instance);
    steps.push(Step::Systemctl(vec![
        "enable".into(),
        "--now".into(),
        unit.clone(),
    ]));
    steps.push(Step::Note(format!(
        "token: sudo -u {} {} --config {} instance token",
        a.name,
        l.bin.display(),
        l.config.display()
    )));
    steps.push(Step::Note(format!(
        "status: systemctl status {unit}; logs: journalctl -u {unit}"
    )));
    steps
}

pub(crate) fn plan_upgrade(
    account: &Account,
    instance: &InstanceName,
    binary: &Path,
    web_dir: Option<&Path>,
    systemd_dir: &Path,
) -> Result<Vec<Step>> {
    let a = account;
    let l = Layout::new(&a.home, instance, systemd_dir);
    if !exists(&l.dropin) || !exists(&l.bin) {
        bail!(
            "instance {instance} is not installed for {} (missing {} or {}); use `atreon install`",
            a.name,
            l.dropin.display(),
            l.bin.display()
        );
    }
    let unit = format!("atreon@{instance}");
    let mut steps = vec![
        // Stage the new binary where the service user can run it.
        Step::InstallFile {
            src: binary.to_owned(),
            dst: l.bin_new.clone(),
            mode: 0o755,
        },
        // Refuses (non-zero exit) while any run is unfinished.
        as_user(
            a,
            &[
                &l.bin_new,
                &"--config",
                &l.config,
                &"instance",
                &"active-runs",
                &"--require-none",
            ],
        ),
        as_user(a, &[&l.bin_new, &"--config", &l.config, &"backup"]),
        Step::Systemctl(vec!["stop".into(), unit.clone()]),
        Step::Rename {
            from: l.bin.clone(),
            to: l.bin_prev.clone(),
        },
        Step::Rename {
            from: l.bin_new.clone(),
            to: l.bin.clone(),
        },
    ];
    if let Some(web_dir) = web_dir {
        if exists(&l.web_prev) {
            steps.push(Step::RemoveDir(l.web_prev.clone()));
        }
        if exists(&l.web) {
            steps.push(Step::Rename {
                from: l.web.clone(),
                to: l.web_prev.clone(),
            });
        }
        steps.push(Step::CopyDir {
            src: web_dir.to_owned(),
            dst: l.web.clone(),
        });
    }
    // Unit files from an older version gain the update and rollback
    // settings the web UI's Update button relies on.
    if unit_steps(&mut steps, a, &l, instance) {
        steps.push(Step::Systemctl(vec!["daemon-reload".into()]));
    }
    steps.push(Step::Systemctl(vec!["start".into(), unit.clone()]));
    steps.push(Step::Note(format!(
        "rollback: systemctl stop {unit}; restore the backup in {}; move {} back to {}; \
         systemctl start {unit}",
        l.state.join("backups").display(),
        l.bin_prev.display(),
        l.bin.display()
    )));
    Ok(steps)
}

pub(crate) fn plan_uninstall(
    account: &Account,
    instance: &InstanceName,
    systemd_dir: &Path,
) -> Vec<Step> {
    let l = Layout::new(&account.home, instance, systemd_dir);
    let unit = format!("atreon@{instance}");
    let mut steps = vec![Step::Systemctl(vec![
        "disable".into(),
        "--now".into(),
        unit,
    ])];
    for dir in [&l.dropin_dir, &l.rollback_dropin_dir] {
        if exists(dir) {
            steps.push(Step::RemoveDir(dir.clone()));
        }
    }
    // Keep the shared template while another instance still uses it.
    let others = fs::read_dir(systemd_dir)
        .map(|entries| {
            entries.flatten().any(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.starts_with("atreon@")
                    && name.ends_with(".service.d")
                    && e.path() != l.dropin_dir
            })
        })
        .unwrap_or(false);
    if !others {
        for file in [&l.template, &l.rollback_template] {
            if exists(file) {
                steps.push(Step::RemoveFile(file.clone()));
            }
        }
    }
    steps.push(Step::Systemctl(vec!["daemon-reload".into()]));
    for file in [&l.bin, &l.bin_prev, &l.bin_new] {
        if exists(file) {
            steps.push(Step::RemoveFile(file.clone()));
        }
    }
    for dir in [&l.web, &l.web_prev, &l.web_new] {
        if exists(dir) {
            steps.push(Step::RemoveDir(dir.clone()));
        }
    }
    steps.push(Step::Note(format!(
        "kept: {} (config), {} (repositories, rooms, findings, database), {} (backups), \
         and native agent state in {}",
        l.config.display(),
        l.root.display(),
        l.state.display(),
        account.home.display()
    )));
    steps
}

// ----- execution ---------------------------------------------------------------

fn run_command(cmd: &mut Command) -> Result<()> {
    let status = cmd
        .status()
        .with_context(|| format!("could not run {cmd:?}"))?;
    if !status.success() {
        bail!("{cmd:?} failed ({status})");
    }
    Ok(())
}

fn execute(steps: &[Step], account: &Account) -> Result<()> {
    let owner = format!("{}:{}", account.uid, account.gid);
    for step in steps {
        println!("→ {step}");
        match step {
            Step::CreateUser(name) => run_command(Command::new("useradd").args([
                "--create-home",
                "--user-group",
                "--shell",
                "/bin/bash",
                name,
            ]))?,
            Step::AsUser { user, argv } => run_command(
                Command::new("runuser")
                    .args(["-u", user, "--"])
                    .args(argv)
                    .current_dir("/"),
            )?,
            Step::InstallFile { src, dst, mode } => run_command(
                Command::new("install")
                    .args([
                        "-o",
                        &account.uid.to_string(),
                        "-g",
                        &account.gid.to_string(),
                    ])
                    .arg("-m")
                    .arg(format!("{mode:o}"))
                    .arg(src)
                    .arg(dst),
            )?,
            Step::CopyDir { src, dst } => {
                run_command(Command::new("cp").arg("-r").arg(src).arg(dst))?;
                run_command(Command::new("chown").arg("-R").arg(&owner).arg(dst))?;
            }
            Step::WriteFile { path, content } => {
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir)
                        .with_context(|| format!("could not create {}", dir.display()))?;
                }
                fs::write(path, content)
                    .with_context(|| format!("could not write {}", path.display()))?;
            }
            Step::Rename { from, to } => fs::rename(from, to).with_context(|| {
                format!("could not rename {} to {}", from.display(), to.display())
            })?,
            Step::RemoveFile(p) => {
                fs::remove_file(p).with_context(|| format!("could not remove {}", p.display()))?
            }
            Step::RemoveDir(p) => fs::remove_dir_all(p)
                .with_context(|| format!("could not remove {}", p.display()))?,
            Step::Systemctl(args) => run_command(Command::new("systemctl").args(args))?,
            Step::Note(text) => println!("  {text}"),
        }
    }
    Ok(())
}

fn print_plan(steps: &[Step]) {
    println!("Plan (dry run; nothing was changed):");
    for step in steps {
        println!("  {step}");
    }
}

fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

/// The account to use: `--user`, else the user who invoked sudo. Returns
/// whether it must be created (only an explicitly named user is created).
fn resolve_account(explicit: Option<&str>, may_create: bool) -> Result<(Account, bool)> {
    let (name, explicit) = match explicit {
        Some(name) => (name.to_owned(), true),
        None => match std::env::var("SUDO_USER") {
            Ok(name) if !name.is_empty() => (name, false),
            _ if !is_root() => (
                std::env::var("USER").context("cannot tell which user to use; pass --user")?,
                false,
            ),
            _ => bail!(
                "cannot tell which user to use; run with sudo from your account or pass --user"
            ),
        },
    };
    if name == "root" {
        bail!("an instance never runs as root; pass --user");
    }
    match lookup_user(&name)? {
        Some(account) => Ok((account, false)),
        None if explicit && may_create => Ok((
            Account {
                home: PathBuf::from("/home").join(&name),
                name,
                uid: 0,
                gid: 0,
            },
            true,
        )),
        None => bail!("user {name} does not exist"),
    }
}

fn require_root(dry_run: bool) -> Result<()> {
    if !dry_run && !is_root() {
        bail!("this command changes system files; run it with sudo (or add --dry-run)");
    }
    Ok(())
}

fn check_prerequisites() -> Result<()> {
    let out = Command::new("git")
        .arg("--version")
        .output()
        .context("git is not installed")?;
    let text = String::from_utf8_lossy(&out.stdout);
    match parse_git_version(&text) {
        Some(v) if v >= MIN_GIT => {}
        _ => bail!(
            "git {}.{} or newer is required (found: {})",
            MIN_GIT.0,
            MIN_GIT.1,
            text.trim()
        ),
    }
    for tool in ["systemctl", "runuser", "install", "useradd"] {
        let found = Command::new("sh")
            .args(["-c", "command -v \"$1\" >/dev/null", "sh", tool])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !found {
            bail!("{tool} is required but was not found");
        }
    }
    Ok(())
}

pub(crate) fn install(args: InstallArgs) -> Result<ExitCode> {
    require_root(args.dry_run)?;
    check_prerequisites()?;
    let web_dir = args
        .web_dir
        .canonicalize()
        .with_context(|| format!("web UI directory {}", args.web_dir.display()))?;
    if !web_dir.join("index.html").is_file() {
        bail!(
            "{} has no index.html; run `pnpm web:build` first",
            web_dir.display()
        );
    }
    let binary = std::env::current_exe().context("could not locate this binary")?;
    let (account, create_user) = resolve_account(args.user.as_deref(), true)?;
    for (tool, rel) in TOOL_PATHS {
        if !account.home.join(rel).exists() {
            println!(
                "warning: {tool} not found at {} (agents using it will be unavailable)",
                account.home.join(rel).display()
            );
        }
    }
    let steps = plan_install(&InstallInputs {
        account: &account,
        create_user,
        instance: &args.instance,
        port: args.port,
        binary: &binary,
        web_dir: &web_dir,
        exclude: &args.exclude,
        systemd_dir: Path::new(SYSTEMD_DIR),
    });
    if args.dry_run {
        print_plan(&steps);
        return Ok(ExitCode::SUCCESS);
    }
    // A new user's uid/gid exist only after creation.
    let account = if create_user {
        execute(&steps[..1], &account)?;
        let created = lookup_user(&account.name)?.context("the new user was not created")?;
        execute(&steps[1..], &created)?;
        created
    } else {
        execute(&steps, &account)?;
        account
    };
    println!(
        "Installed instance {} for {} (atreon@{}).",
        args.instance, account.name, args.instance
    );
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn upgrade(args: UpgradeArgs) -> Result<ExitCode> {
    require_root(args.dry_run)?;
    let binary = std::env::current_exe().context("could not locate this binary")?;
    let web_dir = match &args.web_dir {
        Some(dir) => {
            let dir = dir
                .canonicalize()
                .with_context(|| format!("web UI directory {}", dir.display()))?;
            if !dir.join("index.html").is_file() {
                bail!("{} has no index.html", dir.display());
            }
            Some(dir)
        }
        None => None,
    };
    let (account, _) = resolve_account(args.user.as_deref(), false)?;
    let steps = plan_upgrade(
        &account,
        &args.instance,
        &binary,
        web_dir.as_deref(),
        Path::new(SYSTEMD_DIR),
    )?;
    if args.dry_run {
        print_plan(&steps);
        return Ok(ExitCode::SUCCESS);
    }
    let staged = Layout::new(&account.home, &args.instance, Path::new(SYSTEMD_DIR)).bin_new;
    if let Err(e) = execute(&steps, &account) {
        // Nothing is stopped or replaced before the staged binary passes the
        // checks; drop it so a retry starts clean.
        let _ = fs::remove_file(&staged);
        return Err(e.context("upgrade stopped"));
    }
    println!("Upgraded instance {} for {}.", args.instance, account.name);
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn uninstall(args: UninstallArgs) -> Result<ExitCode> {
    require_root(args.dry_run)?;
    let (account, _) = resolve_account(args.user.as_deref(), false)?;
    let steps = plan_uninstall(&account, &args.instance, Path::new(SYSTEMD_DIR));
    if args.dry_run {
        print_plan(&steps);
        return Ok(ExitCode::SUCCESS);
    }
    execute(&steps, &account)?;
    println!(
        "Uninstalled the service of instance {}; data was kept.",
        args.instance
    );
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(home: &Path) -> Account {
        Account {
            name: "atreon".into(),
            uid: 995,
            gid: 985,
            home: home.to_owned(),
        }
    }

    fn prod() -> InstanceName {
        InstanceName::new("prod").unwrap()
    }

    #[test]
    fn parses_system_tool_output() {
        assert_eq!(
            parse_passwd("atreon:x:995:985:Erick:/home/atreon:/bin/bash\n"),
            Some(Account {
                name: "atreon".into(),
                uid: 995,
                gid: 985,
                home: "/home/atreon".into()
            })
        );
        assert_eq!(parse_passwd("broken"), None);
        assert_eq!(parse_git_version("git version 2.43.0\n"), Some((2, 43)));
        assert!(parse_git_version("git version 2.35.1").unwrap() < MIN_GIT);
    }

    #[test]
    fn dropin_runs_the_instance_as_its_user() {
        let a = account(Path::new("/home/atreon"));
        let l = Layout::new(&a.home, &prod(), Path::new("/etc/systemd/system"));
        let dropin = render_dropin(&a, &l);
        assert!(dropin.contains("User=atreon\nGroup=985\n"));
        assert!(dropin.contains(
            "ExecStart=/home/atreon/.local/bin/atreon --config /home/atreon/.config/atreon/prod.toml serve --web-dir /home/atreon/.local/share/atreon-web\n"
        ));
        assert_eq!(l.root, Path::new("/home/atreon/.local/share/atreon/prod"));
        assert_eq!(
            l.dropin,
            Path::new("/etc/systemd/system/atreon@prod.service.d/10-instance.conf")
        );
        assert!(render_template().contains("WantedBy=multi-user.target"));
    }

    #[test]
    fn units_restart_after_an_update_and_roll_back_a_failed_one() {
        let t = render_template();
        assert!(t.contains("SuccessExitStatus=75\n"));
        assert!(t.contains("RestartForceExitStatus=75\n"));
        assert!(t.contains("OnFailure=atreon-rollback@%i.service\n"));
        assert!(t.contains("StartLimitBurst=4\n"));
        assert_eq!(
            atreon_update::RESTART_EXIT_CODE,
            75,
            "the unit template names the same code"
        );

        let home = PathBuf::from("/home/atreon");
        let a = account(&home);
        let l = Layout::new(&home, &prod(), Path::new("/etc/systemd/system"));
        let d = render_rollback_dropin(&a, &l, &prod());
        let exec = d
            .lines()
            .find(|l| l.starts_with("ExecStart="))
            .expect("ExecStart");
        // Root runs only runuser; the instance user runs the old binary.
        assert!(exec.contains("runuser -u "), "{exec}");
        assert!(exec.contains(&format!(" -- {} --config ", l.bin_prev.display())));
        assert!(exec.ends_with(" update roll-back-failed"));
        assert!(d.contains("reset-failed atreon@prod.service"));
        assert!(d.contains("start --no-block atreon@prod.service"));
    }

    #[test]
    fn fresh_install_plan_and_idempotent_rerun() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let systemd = tmp.path().join("systemd");
        fs::create_dir_all(&systemd).unwrap();
        let a = account(&home);
        let inputs = InstallInputs {
            account: &a,
            create_user: false,
            instance: &prod(),
            port: 7400,
            binary: Path::new("/src/target/release/atreon"),
            web_dir: Path::new("/src/apps/web/dist"),
            exclude: &[PathBuf::from(
                "/home/ai-manager-dev/.local/share/ai-manager",
            )],
            systemd_dir: &systemd,
        };
        let plan: Vec<String> = plan_install(&inputs)
            .iter()
            .map(ToString::to_string)
            .collect();
        let text = plan.join("\n");
        for expected in [
            "install /src/target/release/atreon -> ",
            "copy /src/apps/web/dist/ -> ",
            "instance init --name prod --port 7400 --root ",
            "--exclude /home/ai-manager-dev/.local/share/ai-manager",
            "write ",
            "systemctl daemon-reload",
            "systemctl enable --now atreon@prod",
        ] {
            assert!(text.contains(expected), "{expected:?} not in\n{text}");
        }

        // Simulate the result of that install; a rerun only enables.
        let l = Layout::new(&home, &prod(), &systemd);
        for p in [&l.bin, &l.config] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        fs::create_dir_all(&l.web).unwrap();
        fs::write(&l.template, render_template()).unwrap();
        fs::create_dir_all(&l.dropin_dir).unwrap();
        fs::write(&l.dropin, render_dropin(&a, &l)).unwrap();
        fs::write(&l.rollback_template, render_rollback_template()).unwrap();
        fs::create_dir_all(&l.rollback_dropin_dir).unwrap();
        fs::write(&l.rollback_dropin, render_rollback_dropin(&a, &l, &prod())).unwrap();
        let rerun = plan_install(&inputs);
        assert!(
            rerun
                .iter()
                .all(|s| matches!(s, Step::Note(_) | Step::AsUser { .. } | Step::Systemctl(_))),
            "{rerun:?}"
        );
        assert!(
            !rerun
                .iter()
                .any(|s| s.to_string().contains("instance init"))
        );
        assert!(
            !rerun
                .iter()
                .any(|s| s.to_string().contains("daemon-reload"))
        );
        assert!(
            rerun
                .iter()
                .any(|s| s.to_string().contains("instance and its data are kept"))
        );
    }

    #[test]
    fn upgrade_checks_runs_and_backs_up_before_stopping() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let systemd = tmp.path().join("systemd");
        let a = account(&home);
        let bin = Path::new("/src/atreon");
        assert!(plan_upgrade(&a, &prod(), bin, None, &systemd).is_err());

        let l = Layout::new(&home, &prod(), &systemd);
        fs::create_dir_all(l.bin.parent().unwrap()).unwrap();
        fs::write(&l.bin, "old").unwrap();
        fs::create_dir_all(&l.dropin_dir).unwrap();
        fs::write(&l.dropin, "x").unwrap();
        fs::create_dir_all(&l.web).unwrap();
        let steps: Vec<String> =
            plan_upgrade(&a, &prod(), bin, Some(Path::new("/src/dist")), &systemd)
                .unwrap()
                .iter()
                .map(ToString::to_string)
                .collect();
        let pos = |needle: &str| {
            steps
                .iter()
                .position(|s| s.contains(needle))
                .unwrap_or_else(|| panic!("{needle:?} not in {steps:#?}"))
        };
        assert!(pos("active-runs --require-none") < pos(" backup"));
        assert!(pos(" backup") < pos("systemctl stop atreon@prod"));
        assert!(pos("systemctl stop") < pos("atreon.prev"));
        assert!(pos("atreon-web.prev") < pos("copy /src/dist/"));
        assert!(pos("copy /src/dist/") < pos("systemctl start atreon@prod"));
    }

    #[test]
    fn uninstall_keeps_data_and_shared_template_in_use() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let systemd = tmp.path().join("systemd");
        let a = account(&home);
        let l = Layout::new(&home, &prod(), &systemd);
        fs::create_dir_all(&l.dropin_dir).unwrap();
        fs::write(&l.template, "t").unwrap();
        fs::create_dir_all(systemd.join("atreon@other.service.d")).unwrap();
        fs::create_dir_all(l.bin.parent().unwrap()).unwrap();
        fs::write(&l.bin, "b").unwrap();
        let steps: Vec<String> = plan_uninstall(&a, &prod(), &systemd)
            .iter()
            .map(ToString::to_string)
            .collect();
        let text = steps.join("\n");
        assert!(text.contains("systemctl disable --now atreon@prod"));
        assert!(text.contains(&format!("remove {}", l.bin.display())));
        assert!(!text.contains(&format!("remove {}", l.template.display())));
        assert!(!text.contains(&format!("remove {}", l.config.display())));
        assert!(!text.contains(&format!("remove {}", l.root.display())));
        assert!(text.contains("kept: "));
    }
}
