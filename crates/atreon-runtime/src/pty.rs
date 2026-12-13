//! Starting a program in a new pseudo-terminal.
//!
//! A PTY is a pair of connected devices: the program uses the "slave" side
//! as its terminal (stdin, stdout and stderr), and the supervisor holds the
//! "master" side to read what the program draws and write what the user
//! types.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use rustix::fs::OFlags;
use rustix::process::Signal;
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Winsize, tcsetwinsize};

use crate::TermSize;

/// What to start.
pub(crate) struct SpawnSpec<'a> {
    pub program: &'a Path,
    pub args: &'a [OsString],
    pub cwd: &'a Path,
    pub env: &'a [(OsString, OsString)],
    pub size: TermSize,
}

/// Sets the terminal size seen by the program. The kernel sends it
/// `SIGWINCH` so it can redraw.
pub(crate) fn set_size(master: impl AsFd, size: TermSize) -> io::Result<()> {
    tcsetwinsize(
        master,
        Winsize {
            ws_row: size.rows,
            ws_col: size.cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )
    .map_err(io::Error::from)
}

/// Starts `spec.program` with a new PTY as its controlling terminal, in a
/// new session and process group (so its process group ID equals its PID).
///
/// The child is configured to receive `SIGKILL` when the thread that spawned
/// it exits. Callers must therefore spawn from a thread that lives as long
/// as the supervisor (see `Supervisor`'s spawner thread).
pub(crate) fn spawn(spec: &SpawnSpec<'_>) -> io::Result<(Child, File)> {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
    grantpt(&master)?;
    unlockpt(&master)?;
    let name = ptsname(&master, Vec::new())?;
    set_size(&master, spec.size)?;

    let slave: OwnedFd = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(OFlags::NOCTTY.bits() as i32)
        .open(OsStr::from_bytes(name.as_bytes()))?
        .into();

    let parent = rustix::process::getpid();
    let mut cmd = Command::new(spec.program);
    cmd.args(spec.args)
        .current_dir(spec.cwd)
        .env_clear()
        .envs(spec.env.iter().map(|(k, v)| (k, v)))
        // Lets `atreon open-url` reach this terminal from any child, even
        // one without a controlling terminal.
        .env("ATREON_TTY", OsStr::from_bytes(name.as_bytes()))
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));

    // SAFETY: the closure runs in the forked child before exec. It only makes
    // async-signal-safe system calls (setsid, ioctl TIOCSCTTY, prctl
    // PR_SET_PDEATHSIG, getppid) through rustix, does not allocate, and does
    // not touch any lock or shared state from the parent.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(move || {
            // New session and process group; the child becomes their leader.
            rustix::process::setsid()?;
            // Make the PTY (already on fd 0) the controlling terminal, so
            // Ctrl+C and window-size changes reach the program.
            let stdin = BorrowedFd::borrow_raw(0);
            rustix::process::ioctl_tiocsctty(stdin)?;
            // Ask the kernel to kill the child if the spawning thread dies.
            rustix::process::set_parent_process_death_signal(Some(Signal::KILL))?;
            // If the parent already died before the line above, give up.
            if rustix::process::getppid() != Some(parent) {
                return Err(io::Error::other("parent exited during spawn"));
            }
            Ok(())
        });
    }

    let child = cmd.spawn()?;
    Ok((child, File::from(master)))
}
