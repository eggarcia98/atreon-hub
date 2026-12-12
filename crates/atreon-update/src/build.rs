//! Building a commit and staging the result.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::Paths;
use crate::job::create_private_dir;

/// Environment passed to the build tools; everything else is cleared.
const PASSTHROUGH_ENV: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "PATH",
    "LANG",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "PNPM_HOME",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "SSH_AUTH_SOCK",
];

#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("cancelled")]
    Cancelled,
    #[error("{tool} was not found in PATH")]
    ToolNotFound { tool: &'static str },
    #[error("{step} failed: {message}")]
    Step { step: String, message: String },
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: io::Error,
    },
}

fn io_err(context: impl Into<String>) -> impl FnOnce(io::Error) -> BuildError {
    let context = context.into();
    move |source| BuildError::Io { context, source }
}

/// Set to stop a running build: the current tool's process group is killed.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Absolute paths of the tools a build runs.
#[derive(Debug, Clone)]
pub struct Toolchain {
    pub git: PathBuf,
    pub cargo: PathBuf,
    pub pnpm: PathBuf,
    pub tar: PathBuf,
}

impl Toolchain {
    /// Resolves each tool in `PATH`, once, to an absolute path.
    pub fn discover() -> Result<Self, BuildError> {
        Ok(Self {
            git: find("git")?,
            cargo: find("cargo")?,
            pnpm: find("pnpm")?,
            tar: find("tar")?,
        })
    }
}

fn find(tool: &'static str) -> Result<PathBuf, BuildError> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(tool))
        .find(|candidate| candidate.is_file())
        .ok_or(BuildError::ToolNotFound { tool })
}

fn command(program: &Path, dir: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for key in PASSTHROUGH_ENV {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.env("LC_ALL", "C.UTF-8")
        .env("CI", "true")
        .env("CARGO_TERM_COLOR", "never")
        .env("NO_COLOR", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(dir)
        .stdin(Stdio::null())
        // Its own process group, so a cancel stops the tool's children too.
        .process_group(0);
    cmd
}

fn describe(cmd: &Command) -> String {
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(OsStr::to_string_lossy)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Waits for `children` (all must succeed), killing their process groups
/// when `cancel` is set.
fn wait_all(step: &str, children: &mut [Child], cancel: &Cancel) -> Result<(), BuildError> {
    let mut done = vec![None; children.len()];
    loop {
        for (child, status) in children.iter_mut().zip(done.iter_mut()) {
            if status.is_none() {
                *status = child.try_wait().map_err(io_err(step))?;
            }
        }
        if done.iter().all(Option::is_some) {
            break;
        }
        if cancel.is_cancelled() {
            for child in children.iter_mut() {
                if let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32) {
                    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
                }
                let _ = child.wait();
            }
            return Err(BuildError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    for status in done.into_iter().flatten() {
        if !status.success() {
            return Err(BuildError::Step {
                step: step.to_owned(),
                message: format!("exited with {status}; see the log"),
            });
        }
    }
    Ok(())
}

/// Runs `cmd` with its output appended to `log`.
fn run(mut cmd: Command, log: &mut File, cancel: &Cancel) -> Result<(), BuildError> {
    if cancel.is_cancelled() {
        return Err(BuildError::Cancelled);
    }
    let step = describe(&cmd);
    writeln!(log, "==> {step}").map_err(io_err("write log"))?;
    let out = log.try_clone().map_err(io_err("log"))?;
    let err = log.try_clone().map_err(io_err("log"))?;
    let child = cmd
        .stdout(out)
        .stderr(err)
        .spawn()
        .map_err(io_err(format!("could not run {step}")))?;
    wait_all(&step, &mut [child], cancel)
}

/// Removes `dir` if it exists; refuses a symlink in its place.
fn remove_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_dir() => fs::remove_dir_all(dir),
        Ok(_) => Err(io::Error::other(format!(
            "{} is not a directory; remove it by hand",
            dir.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Copies a directory tree of regular files; any symlink is refused.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let dst = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &dst)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &dst)?;
        } else {
            return Err(io::Error::other(format!(
                "unexpected entry {} in the built web UI",
                entry.path().display()
            )));
        }
    }
    Ok(())
}

/// Builds `commit` of the clone at `repo` and stages `atreon.new` and
/// `atreon-web.new`. Output goes to `log`.
pub fn build(
    tools: &Toolchain,
    repo: &Path,
    commit: &str,
    paths: &Paths,
    log: &mut File,
    cancel: &Cancel,
) -> Result<(), BuildError> {
    if !crate::is_commit(commit) {
        return Err(BuildError::Step {
            step: "check target".into(),
            message: format!("{commit:?} is not a full commit ID"),
        });
    }
    create_private_dir(&paths.dir).map_err(io_err("create update folder"))?;
    remove_dir(&paths.src).map_err(io_err("remove the previous source"))?;
    create_private_dir(&paths.src).map_err(io_err("create source folder"))?;

    // git archive <commit> | tar -x: the clone's checkout and refs are
    // never touched.
    let mut git = command(&tools.git, repo);
    git.args(["archive", "--format=tar", commit]);
    let mut tar = command(&tools.tar, &paths.src);
    tar.args(["-x", "-f", "-", "--no-same-owner"]);
    let step = format!("{} | {}", describe(&git), describe(&tar));
    writeln!(log, "==> {step}").map_err(io_err("write log"))?;
    let mut git_child = git
        .stdout(Stdio::piped())
        .stderr(log.try_clone().map_err(io_err("log"))?)
        .spawn()
        .map_err(io_err("could not run git archive"))?;
    let archive = git_child.stdout.take().expect("piped stdout");
    let tar_child = tar
        .stdin(archive)
        .stdout(log.try_clone().map_err(io_err("log"))?)
        .stderr(log.try_clone().map_err(io_err("log"))?)
        .spawn()
        .map_err(io_err("could not run tar"))?;
    wait_all(&step, &mut [git_child, tar_child], cancel)?;

    let mut cargo = command(&tools.cargo, &paths.src);
    cargo
        .args(["build", "--release", "--locked", "-p", "atreon"])
        .env("CARGO_TARGET_DIR", &paths.target)
        .env("ATREON_BUILD_COMMIT", commit);
    run(cargo, log, cancel)?;

    let mut install = command(&tools.pnpm, &paths.src);
    install.args(["install", "--frozen-lockfile"]);
    run(install, log, cancel)?;
    let mut web = command(&tools.pnpm, &paths.src);
    web.arg("web:build");
    run(web, log, cancel)?;

    // The new binary must report the commit it was built from.
    let built = paths.target.join("release/atreon");
    writeln!(log, "==> {} --version", built.display()).map_err(io_err("write log"))?;
    let out = command(&built, &paths.src)
        .arg("--version")
        .output()
        .map_err(io_err("could not run the new binary"))?;
    let version = String::from_utf8_lossy(&out.stdout);
    writeln!(log, "{}", version.trim()).map_err(io_err("write log"))?;
    if !out.status.success() || !version.contains(commit) {
        return Err(BuildError::Step {
            step: "check the new binary".into(),
            message: format!("it reports {:?}, not {commit}", version.trim()),
        });
    }
    let dist = paths.src.join("apps/web/dist");
    if !dist.join("index.html").is_file() {
        return Err(BuildError::Step {
            step: "check the web UI".into(),
            message: format!("{} has no index.html", dist.display()),
        });
    }

    writeln!(
        log,
        "==> stage {} and {}",
        paths.bin_new.display(),
        paths.web_new.display()
    )
    .map_err(io_err("write log"))?;
    crate::discard_staged(paths).map_err(io_err("remove earlier staged files"))?;
    fs::copy(&built, &paths.bin_new).map_err(io_err("stage the binary"))?;
    fs::set_permissions(&paths.bin_new, fs::Permissions::from_mode(0o755))
        .map_err(io_err("stage the binary"))?;
    copy_tree(&dist, &paths.web_new).map_err(io_err("stage the web UI"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_tree_refuses_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(src.join("assets")).unwrap();
        fs::write(src.join("index.html"), "x").unwrap();
        fs::write(src.join("assets/a.js"), "y").unwrap();
        copy_tree(&src, &tmp.path().join("ok")).unwrap();
        assert_eq!(
            fs::read_to_string(tmp.path().join("ok/assets/a.js")).unwrap(),
            "y"
        );
        std::os::unix::fs::symlink("/etc", src.join("link")).unwrap();
        assert!(copy_tree(&src, &tmp.path().join("bad")).is_err());
    }

    #[test]
    fn cancel_kills_the_running_tool() {
        let tmp = tempfile::tempdir().unwrap();
        let mut log = File::create(tmp.path().join("log")).unwrap();
        let cancel = Cancel::default();
        let c = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            c.cancel();
        });
        let mut cmd = command(Path::new("/bin/sleep"), tmp.path());
        cmd.arg("30");
        let started = std::time::Instant::now();
        assert!(matches!(
            run(cmd, &mut log, &cancel),
            Err(BuildError::Cancelled)
        ));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_failing_tool_is_a_step_error_with_its_output_logged() {
        let tmp = tempfile::tempdir().unwrap();
        let log_path = tmp.path().join("log");
        let mut log = File::create(&log_path).unwrap();
        let mut cmd = command(Path::new("/bin/sh"), tmp.path());
        cmd.args(["-c", "echo boom >&2; exit 3"]);
        let err = run(cmd, &mut log, &Cancel::default()).unwrap_err();
        assert!(matches!(err, BuildError::Step { .. }), "{err}");
        assert!(fs::read_to_string(&log_path).unwrap().contains("boom"));
    }
}

/// A real build of a commit, for checking the whole pipeline by hand:
/// `ATREON_UPDATE_E2E_REPO=<clone> ATREON_UPDATE_E2E_HOME=<empty dir>
/// cargo test -p atreon-update -- --ignored real_build`. Takes minutes.
#[cfg(test)]
mod e2e {
    use super::*;

    #[test]
    #[ignore = "builds the whole project; run by hand"]
    fn real_build_stages_a_binary_that_reports_the_commit() {
        let repo = PathBuf::from(std::env::var("ATREON_UPDATE_E2E_REPO").unwrap());
        let home = PathBuf::from(std::env::var("ATREON_UPDATE_E2E_HOME").unwrap());
        let out = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&repo)
            .output()
            .unwrap();
        let commit = String::from_utf8(out.stdout).unwrap().trim().to_owned();
        let paths = Paths::new(&home, "e2e");
        fs::create_dir_all(paths.bin.parent().unwrap()).unwrap();
        fs::create_dir_all(paths.web.parent().unwrap()).unwrap();
        create_private_dir(&paths.dir).unwrap();
        let mut log = File::create(&paths.log).unwrap();
        let tools = Toolchain::discover().unwrap();
        build(&tools, &repo, &commit, &paths, &mut log, &Cancel::default()).unwrap();
        assert!(paths.bin_new.is_file());
        assert!(paths.web_new.join("index.html").is_file());
        assert!(paths.web_new.join("version.json").is_file());
    }
}
