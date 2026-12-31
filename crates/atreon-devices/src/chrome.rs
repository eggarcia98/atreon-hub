//! Starting the installed Google Chrome with its debugging pipe.

use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::process::{Child, Command};

/// Where Google's package puts the browser itself.
const SYSTEM_PROGRAM: &str = "/opt/google/chrome/chrome";

/// How long `--version` may take.
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// Chrome reads commands on descriptor 3 and answers on 4. The shell only
/// moves its pipes there; the program and its arguments are its parameters.
const PIPE_SCRIPT: &str = r#"exec "$@" 3<&0 4>&1 </dev/null >/dev/null"#;

/// The flags of every launch. Chrome's sandbox stays on.
const FLAGS: &[&str] = &[
    "--headless=new",
    "--remote-debugging-pipe",
    "--no-first-run",
    "--no-default-browser-check",
    "--password-store=basic",
    "--disable-breakpad",
    "--disable-background-networking",
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
    "--disable-background-timer-throttling",
];

/// Environment variables passed through, as for other launches.
const BASE_ENV: &[&str] = &["HOME", "USER", "LOGNAME", "PATH", "LANG"];

/// A started browser: its debugging pipe and its process.
pub struct Connection {
    pub reader: Box<dyn AsyncRead + Send + Unpin>,
    pub writer: Box<dyn AsyncWrite + Send + Unpin>,
    /// `None` for a stand-in that is not a process.
    pub process: Option<Process>,
}

/// Finds and starts a browser.
pub trait Launcher: Send + Sync + std::fmt::Debug + 'static {
    fn installed(&self) -> bool;
    /// May run the program, so call it off the async threads.
    fn version(&self) -> Option<String>;
    /// Starts the browser with its profile in `profile`, adding the `extra`
    /// flags to its own.
    fn launch(&self, profile: &Path, extra: &[String]) -> io::Result<Connection>;
}

#[derive(Debug, Clone)]
pub struct Chrome {
    program: PathBuf,
    /// The last version read, and the file it was read from.
    version: Arc<Mutex<Option<(Stamp, String)>>>,
}

/// Modification time and size of the program.
type Stamp = (SystemTime, u64);

impl Chrome {
    pub fn system() -> Self {
        Self::at(SYSTEM_PROGRAM.into())
    }

    pub fn at(program: PathBuf) -> Self {
        Self {
            program,
            version: Arc::default(),
        }
    }
}

fn env() -> impl Iterator<Item = (&'static str, OsString)> {
    BASE_ENV
        .iter()
        .filter_map(|k| std::env::var_os(k).map(|v| (*k, v)))
}

impl Launcher for Chrome {
    fn installed(&self) -> bool {
        std::fs::metadata(&self.program)
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }

    fn version(&self) -> Option<String> {
        if !self.installed() {
            return None;
        }
        let meta = std::fs::metadata(&self.program).ok()?;
        let stamp = (meta.modified().ok()?, meta.len());
        let mut cached = self.version.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((read, version)) = cached.as_ref()
            && *read == stamp
        {
            return Some(version.clone());
        }
        // Only an answer is kept: a failure is tried again.
        let version = read_version(&self.program, VERSION_TIMEOUT)?;
        *cached = Some((stamp, version.clone()));
        Some(version)
    }

    fn launch(&self, profile: &Path, extra: &[String]) -> io::Result<Connection> {
        let mut data_dir = OsString::from("--user-data-dir=");
        data_dir.push(profile);
        let mut child = Command::new("/bin/sh")
            .args(["-c", PIPE_SCRIPT, "sh"])
            .arg(&self.program)
            .args(FLAGS)
            .args(extra)
            .arg(data_dir)
            .arg("about:blank")
            .env_clear()
            .envs(env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()?;
        let (Some(stdin), Some(stdout), Some(mut stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(io::Error::other("Chrome started without its pipes"));
        };
        // Chrome is noisy, so only the end of what it says is kept, and
        // shown when it exits with an error (for example, no sandbox).
        tokio::spawn(async move {
            let (mut tail, mut buf) = (Vec::new(), [0u8; 4096]);
            while let Ok(n @ 1..) = stderr.read(&mut buf).await {
                tail.extend_from_slice(&buf[..n]);
                let over = tail.len().saturating_sub(2048);
                tail.drain(..over);
                if String::from_utf8_lossy(&buf[..n]).contains("FATAL") {
                    eprintln!("Chrome: {}", String::from_utf8_lossy(&tail));
                }
            }
        });
        Ok(Connection {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            process: Some(Process {
                group: child.id().and_then(|id| Pid::from_raw(id as i32)),
                child,
            }),
        })
    }
}

/// Asks the program for its version, killing it after `limit`.
fn read_version(program: &Path, limit: Duration) -> Option<String> {
    let mut child = std::process::Command::new(program)
        .arg("--version")
        .env_clear()
        .envs(env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    let deadline = Instant::now() + limit;
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= deadline {
            if let Some(group) = Pid::from_raw(child.id() as i32) {
                let _ = kill_process_group(group, Signal::KILL);
            }
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    out.split_whitespace()
        .find(|t| {
            t.contains('.')
                && t.split('.')
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(str::to_owned)
}

/// The browser process and the group it leads.
pub struct Process {
    child: Child,
    group: Option<Pid>,
}

impl Process {
    fn kill(&mut self) {
        if let Some(group) = self.group.take() {
            let _ = kill_process_group(group, Signal::KILL);
        }
    }

    /// Waits `grace` for the browser to leave, then ends its whole group.
    pub(crate) async fn stop(mut self, grace: Duration) {
        let _ = tokio::time::timeout(grace, self.child.wait()).await;
        self.kill();
        let _ = self.child.wait().await;
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // Only while the child is unreaped is the group surely still ours.
        if self.child.id().is_some() {
            self.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_version_once_per_file_and_gives_up_on_a_silent_one() {
        let tmp = tempfile::tempdir().unwrap();
        let program = tmp.path().join("chrome");
        let runs = tmp.path().join("runs");
        let write = |body: &str| {
            let script = format!("#!/bin/sh\necho >>'{}'\n{body}\n", runs.display());
            std::fs::write(&program, script).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        let count = || std::fs::read_to_string(&runs).map_or(0, |r| r.lines().count());
        let chrome = Chrome::at(program.clone());

        write("exit 1");
        assert_eq!(chrome.version(), None);
        assert_eq!(chrome.version(), None);
        assert_eq!(count(), 2, "a failure is not kept");

        write("echo Google Chrome 159.0.1.2");
        assert_eq!(chrome.version().as_deref(), Some("159.0.1.2"));
        assert_eq!(chrome.version().as_deref(), Some("159.0.1.2"));
        assert_eq!(count(), 3);
        write("echo Google Chrome 160.0.10.20");
        assert_eq!(chrome.version().as_deref(), Some("160.0.10.20"));

        write("sleep 30");
        let started = Instant::now();
        assert_eq!(read_version(&program, Duration::from_millis(200)), None);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
