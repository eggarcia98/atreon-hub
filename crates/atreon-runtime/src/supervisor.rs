//! The supervisor: launches runs, owns their PTYs and process groups, and
//! hands out attachments.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc as std_mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use atreon_core::{RepoId, RoomId, RunEvent, RunId, RunState, SessionId, SessionScope};
use atreon_instance::ManagedRoot;
use atreon_store::{BeginRun, NewRun, RunEnd, Store};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions};
use tokio::sync::mpsc;

use crate::pty::{self, SpawnSpec};
use crate::terminal::LiveTerminal;
use crate::{ClientId, RunOutcome, RuntimeError, Snapshot, TermSize};

/// Maximum idempotency key length, in bytes.
const MAX_KEY_LEN: usize = 128;

/// Supervisor settings.
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    /// Time between `SIGTERM` and `SIGKILL` on Stop.
    pub stop_grace: Duration,
    /// Time to wait for exit after `SIGKILL`.
    pub kill_wait: Duration,
    /// Time to wait for remaining output after the process exits.
    pub exit_drain: Duration,
    /// Maximum bytes written to each run's `output.log`.
    pub log_limit_bytes: u64,
    /// Scrollback lines kept by the in-memory terminal emulator.
    pub scrollback_lines: usize,
    /// Events buffered per client before it is dropped as too slow.
    pub subscriber_capacity: usize,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            stop_grace: Duration::from_secs(5),
            kill_wait: Duration::from_secs(5),
            exit_drain: Duration::from_millis(500),
            log_limit_bytes: 50 * 1024 * 1024,
            scrollback_lines: 1000,
            subscriber_capacity: 4096,
        }
    }
}

/// A request to start an agent (or any program) for a room.
#[derive(Debug, Clone)]
pub struct LaunchRequest {
    pub room: RoomId,
    /// Adapter name recorded with the session, for example `claude-code`.
    pub tool: String,
    /// The anchor repository; `cwd` must be exactly its room worktree.
    pub anchor: RepoId,
    pub scope: SessionScope,
    /// Existing session to continue (native resume), or `None` for a new
    /// session.
    pub session: Option<SessionId>,
    /// Provider-native conversation ID recorded with a new session.
    pub native_session_id: Option<String>,
    /// Version of `program`, recorded with the run.
    pub tool_version: Option<String>,
    /// Client-generated key; a repeated request returns the same run.
    pub idempotency_key: String,
    /// Absolute path of the executable.
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    /// Complete environment for the program. `TERM` defaults to
    /// `xterm-256color` when absent.
    pub env: Vec<(OsString, OsString)>,
    pub size: TermSize,
    /// A console (the manual shell beside the agent) rather than an agent
    /// run; each room may have one of each running.
    pub console: bool,
}

/// Result of [`Supervisor::launch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launched {
    /// A new process was started.
    Started(RunId),
    /// The idempotency key matched an existing run; nothing was started.
    Existing(RunId),
}

impl Launched {
    pub fn run_id(self) -> RunId {
        match self {
            Self::Started(id) | Self::Existing(id) => id,
        }
    }
}

struct Run {
    id: RunId,
    /// Recorded in the store. A sign-in terminal is not.
    record: bool,
    /// Process group ID, equal to the leader's PID. Only signaled while the
    /// leader has not been reaped (checked under `live`), so the ID cannot
    /// have been reused.
    pgid: Pid,
    master: Mutex<File>,
    live: Mutex<LiveTerminal>,
    exited: Condvar,
    activity: Mutex<ActivityClock>,
}

/// What an agent appears to be doing, judged only from when its terminal
/// produced output and when the operator last typed. The output itself is
/// never read for this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    /// The program wrote to its terminal in the last few seconds, other than
    /// echoing a keystroke or redrawing after a resize.
    Working,
    /// The program worked after the operator's last input, then went quiet,
    /// and the operator has not looked at it since: it has probably
    /// finished and is waiting for review.
    Waiting,
    /// Running, with nothing the operator has not seen.
    Idle,
}

impl Activity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Idle => "idle",
        }
    }
}

/// Output this soon after a keystroke or resize is taken as its echo or
/// redraw, not as the program working.
const ECHO_WINDOW: Duration = Duration::from_millis(400);
/// Output this recent means the program is working.
const WORKING_WINDOW: Duration = Duration::from_secs(3);

#[derive(Default)]
struct ActivityClock {
    last_input: Option<Instant>,
    last_resize: Option<Instant>,
    /// The last output that was not an echo or redraw.
    last_work: Option<Instant>,
    /// Work happened since the operator last typed or looked at the run.
    /// Work before the first input (the welcome screen) does not count.
    unseen: bool,
}

impl ActivityClock {
    fn output(&mut self, now: Instant) {
        let echo = [self.last_input, self.last_resize]
            .into_iter()
            .flatten()
            .any(|t| now.duration_since(t) < ECHO_WINDOW);
        if !echo {
            self.last_work = Some(now);
            if self.last_input.is_some() {
                self.unseen = true;
            }
        }
    }

    fn input(&mut self, now: Instant) {
        self.last_input = Some(now);
        self.unseen = false;
    }

    /// The operator opened or interacted with the run's view.
    fn seen(&mut self) {
        self.unseen = false;
    }

    fn activity(&self, now: Instant) -> Activity {
        if self
            .last_work
            .is_some_and(|t| now.duration_since(t) < WORKING_WINDOW)
        {
            Activity::Working
        } else if self.unseen {
            Activity::Waiting
        } else {
            Activity::Idle
        }
    }
}

impl Run {
    fn lock(&self) -> MutexGuard<'_, LiveTerminal> {
        // A panic while holding the lock leaves consistent-enough state for
        // reporting; recover instead of propagating the poison.
        self.live.lock().unwrap_or_else(|p| p.into_inner())
    }
}

struct Inner {
    store: Mutex<Store>,
    root: ManagedRoot,
    config: RuntimeConfig,
    runs: Mutex<HashMap<RunId, Arc<Run>>>,
    /// The latest sign-in terminal of each tool, by tool name. Kept after
    /// it ends so clients see how it ended; replaced by the next one.
    sign_ins: Mutex<HashMap<String, Arc<Run>>>,
    next_client: AtomicU64,
    shutting_down: AtomicBool,
}

impl Inner {
    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn sign_ins(&self) -> MutexGuard<'_, HashMap<String, Arc<Run>>> {
        self.sign_ins.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A live run or a sign-in terminal, to attach to or read. Stopping a
    /// sign-in goes through [`Supervisor::stop_sign_in`].
    fn viewable_run(&self, id: RunId) -> Result<Arc<Run>, RuntimeError> {
        let sign_in = self.sign_ins().values().find(|r| r.id == id).cloned();
        match sign_in {
            Some(run) => Ok(run),
            None => self.live_run(id),
        }
    }

    fn live_run(&self, id: RunId) -> Result<Arc<Run>, RuntimeError> {
        if let Some(run) = self.runs.lock().unwrap_or_else(|p| p.into_inner()).get(&id) {
            return Ok(run.clone());
        }
        match self.store().run(id)? {
            Some(_) => Err(RuntimeError::RunNotLive(id)),
            None => Err(RuntimeError::RunNotFound(id)),
        }
    }
}

/// What to start in a new PTY.
struct Spawn<'a> {
    program: &'a std::path::Path,
    args: &'a [OsString],
    cwd: &'a std::path::Path,
    env: &'a [(OsString, OsString)],
    size: TermSize,
}

/// A tool's native sign-in, started outside any room.
#[derive(Debug, Clone)]
pub struct SignInRequest {
    /// Adapter name, for example `claude-code`.
    pub tool: String,
    /// Absolute path of the executable.
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// The service user's home.
    pub cwd: PathBuf,
    /// Complete environment. `TERM` defaults to `xterm-256color`.
    pub env: Vec<(OsString, OsString)>,
    pub size: TermSize,
}

struct SpawnJob {
    program: PathBuf,
    args: Vec<OsString>,
    cwd: PathBuf,
    env: Vec<(OsString, OsString)>,
    size: TermSize,
    reply: std_mpsc::Sender<io::Result<(Child, File)>>,
}

/// Owns every run started by this server process.
///
/// Dropping the supervisor ends all its agents: children are spawned from a
/// dedicated thread with `PR_SET_PDEATHSIG`, and that thread exits on drop.
/// Their records stay unfinished and are marked `interrupted` by the next
/// [`Supervisor::start`], exactly as after a crash.
pub struct Supervisor {
    inner: Arc<Inner>,
    spawner: Option<std_mpsc::Sender<SpawnJob>>,
    spawner_thread: Option<JoinHandle<()>>,
}

impl Supervisor {
    /// Starts the supervisor. Marks every run left unfinished by a previous
    /// server process as `interrupted` and returns their IDs. Never reruns
    /// anything.
    pub fn start(
        mut store: Store,
        root: ManagedRoot,
        config: RuntimeConfig,
    ) -> Result<(Self, Vec<RunId>), RuntimeError> {
        let interrupted = store.interrupt_unfinished_runs()?;
        let (tx, rx) = std_mpsc::channel::<SpawnJob>();
        let spawner_thread = thread::Builder::new()
            .name("atreon-spawner".into())
            .spawn(move || {
                for job in rx {
                    let spec = SpawnSpec {
                        program: &job.program,
                        args: &job.args,
                        cwd: &job.cwd,
                        env: &job.env,
                        size: job.size,
                    };
                    let _ = job.reply.send(pty::spawn(&spec));
                }
            })
            .map_err(|e| RuntimeError::io("could not start spawner thread", e))?;
        let supervisor = Self {
            inner: Arc::new(Inner {
                store: Mutex::new(store),
                root,
                config,
                runs: Mutex::new(HashMap::new()),
                sign_ins: Mutex::new(HashMap::new()),
                next_client: AtomicU64::new(1),
                shutting_down: AtomicBool::new(false),
            }),
            spawner: Some(tx),
            spawner_thread: Some(spawner_thread),
        };
        Ok((supervisor, interrupted))
    }

    fn validate(&self, req: &LaunchRequest) -> Result<(), RuntimeError> {
        let bad = |m: String| Err(RuntimeError::InvalidRequest(m));
        if req.tool.is_empty() || req.tool.len() > 64 || req.tool.chars().any(char::is_control) {
            return bad("tool name must be 1-64 printable characters".into());
        }
        if req.idempotency_key.is_empty()
            || req.idempotency_key.len() > MAX_KEY_LEN
            || !req.idempotency_key.bytes().all(|b| b.is_ascii_graphic())
        {
            return bad(format!(
                "idempotency key must be 1-{MAX_KEY_LEN} printable ASCII characters"
            ));
        }
        if !req.program.is_absolute() || !req.program.is_file() {
            return bad(format!(
                "program must be an absolute path to a file: {}",
                req.program.display()
            ));
        }
        // Agents run only in the anchor worktree: never the room root, a
        // base checkout or any other directory.
        let expected = self
            .inner
            .root
            .rooms_dir()
            .join(self.inner.store().room_dir_name(req.room)?)
            .join(req.anchor.as_str());
        if req.cwd != expected || !req.cwd.is_dir() {
            return bad(format!(
                "working directory must be the anchor worktree {}",
                expected.display()
            ));
        }
        Ok(())
    }

    /// Records and starts a run. A repeated request with the same room and
    /// idempotency key returns the existing run without starting anything.
    pub fn launch(&self, req: LaunchRequest) -> Result<Launched, RuntimeError> {
        if self.inner.shutting_down.load(Ordering::SeqCst) {
            return Err(RuntimeError::ShuttingDown);
        }
        self.validate(&req)?;
        let begin = self.inner.store().begin_run(&NewRun {
            room: req.room,
            tool: req.tool.clone(),
            anchor_repo: req.anchor.clone(),
            scope: req.scope,
            session: req.session,
            native_session_id: req.native_session_id.clone(),
            tool_version: req.tool_version.clone(),
            idempotency_key: req.idempotency_key.clone(),
            program: req.program.to_string_lossy().into_owned(),
            cwd: req.cwd.to_string_lossy().into_owned(),
            console: req.console,
        })?;
        let (run_id, session_id) = match begin {
            BeginRun::Existing(rec) => return Ok(Launched::Existing(rec.id)),
            BeginRun::Created { run, session } => (run, session),
        };

        match self.start_process(&req, run_id, session_id) {
            Ok(()) => Ok(Launched::Started(run_id)),
            Err(e) => {
                let end = RunEnd {
                    error: Some(e.to_string()),
                    ..RunEnd::default()
                };
                self.inner
                    .store()
                    .apply_run_event(run_id, RunEvent::SpawnFailed, None, &end)?;
                Err(e)
            }
        }
    }

    fn start_process(
        &self,
        req: &LaunchRequest,
        run_id: RunId,
        session_id: atreon_core::SessionId,
    ) -> Result<(), RuntimeError> {
        let log_dir = self
            .inner
            .root
            .rooms_dir()
            .join(self.inner.store().room_dir_name(req.room)?)
            .join(".atreon/sessions")
            .join(session_id.to_string())
            .join(run_id.to_string());
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&log_dir)
            .map_err(|e| RuntimeError::io(format!("create {}", log_dir.display()), e))?;
        let log_path = log_dir.join("output.log");
        let log = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&log_path)
            .map_err(|e| RuntimeError::io(format!("create {}", log_path.display()), e))?;

        let inner = self.inner.clone();
        self.spawn(
            run_id,
            true,
            Spawn {
                program: &req.program,
                args: &req.args,
                cwd: &req.cwd,
                env: &req.env,
                size: req.size,
            },
            Some(log),
            |run| {
                inner
                    .runs
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(run_id, run.clone());
                inner.store().apply_run_event(
                    run_id,
                    RunEvent::Spawned,
                    Some(i64::from(run.pgid.as_raw_nonzero().get())),
                    &RunEnd::default(),
                )?;
                Ok(())
            },
        )?;
        Ok(())
    }

    /// Starts `spec` in a new PTY. `register` runs before the reader and
    /// waiter threads start, so nothing about the run's end can be recorded
    /// before it.
    fn spawn(
        &self,
        id: RunId,
        record: bool,
        spec: Spawn<'_>,
        log: Option<File>,
        register: impl FnOnce(&Arc<Run>) -> Result<(), RuntimeError>,
    ) -> Result<Arc<Run>, RuntimeError> {
        let mut env = spec.env.to_vec();
        if !env.iter().any(|(k, _)| k == "TERM") {
            env.push(("TERM".into(), "xterm-256color".into()));
        }
        let (reply_tx, reply_rx) = std_mpsc::channel();
        self.spawner
            .as_ref()
            .ok_or(RuntimeError::ShuttingDown)?
            .send(SpawnJob {
                program: spec.program.to_path_buf(),
                args: spec.args.to_vec(),
                cwd: spec.cwd.to_path_buf(),
                env,
                size: spec.size,
                reply: reply_tx,
            })
            .map_err(|_| RuntimeError::ShuttingDown)?;
        let (child, master) = reply_rx
            .recv()
            .map_err(|_| RuntimeError::ShuttingDown)?
            .map_err(|source| RuntimeError::Spawn {
                program: spec.program.to_path_buf(),
                source,
            })?;

        let pgid = Pid::from_child(&child);
        let reader = master
            .try_clone()
            .map_err(|e| RuntimeError::io("clone PTY master", e))?;
        let run = Arc::new(Run {
            id,
            record,
            pgid,
            master: Mutex::new(master),
            live: Mutex::new(LiveTerminal::new(
                spec.size,
                self.inner.config.scrollback_lines,
                log,
                self.inner.config.log_limit_bytes,
            )),
            exited: Condvar::new(),
            activity: Mutex::new(ActivityClock::default()),
        });
        register(&run)?;

        let (done_tx, done_rx) = std_mpsc::channel();
        let reader_run = run.clone();
        thread::Builder::new()
            .name(format!("atreon-read-{id}"))
            .spawn(move || read_loop(&reader_run, reader, &done_tx))
            .map_err(|e| RuntimeError::io("start reader thread", e))?;
        let inner = self.inner.clone();
        let waiter_run = run.clone();
        thread::Builder::new()
            .name(format!("atreon-wait-{id}"))
            .spawn(move || wait_loop(&inner, &waiter_run, child, &done_rx))
            .map_err(|e| RuntimeError::io("start waiter thread", e))?;
        Ok(run)
    }

    /// Starts the native sign-in of `req.tool` in a terminal of its own,
    /// outside any room: not recorded in the store and without an output
    /// log, because the screen can show sign-in codes. A tool has at most
    /// one running; asking again returns it.
    pub fn sign_in(&self, req: SignInRequest) -> Result<Launched, RuntimeError> {
        if self.inner.shutting_down.load(Ordering::SeqCst) {
            return Err(RuntimeError::ShuttingDown);
        }
        let bad = |m: String| Err(RuntimeError::InvalidRequest(m));
        if req.tool.is_empty() || req.tool.len() > 64 || req.tool.chars().any(char::is_control) {
            return bad("tool name must be 1-64 printable characters".into());
        }
        if !req.program.is_absolute() || !req.program.is_file() {
            return bad(format!(
                "program must be an absolute path to a file: {}",
                req.program.display()
            ));
        }
        if !req.cwd.is_absolute() || !req.cwd.is_dir() {
            return bad(format!(
                "working directory must be an absolute directory: {}",
                req.cwd.display()
            ));
        }
        // Held while starting, so two requests never start two sign-ins.
        let mut sign_ins = self.inner.sign_ins();
        if let Some(run) = sign_ins.get(&req.tool)
            && run.lock().outcome.is_none()
        {
            return Ok(Launched::Existing(run.id));
        }
        let id = RunId::generate();
        let run = self.spawn(
            id,
            false,
            Spawn {
                program: &req.program,
                args: &req.args,
                cwd: &req.cwd,
                env: &req.env,
                size: req.size,
            },
            None,
            |_| Ok(()),
        )?;
        sign_ins.insert(req.tool, run);
        Ok(Launched::Started(id))
    }

    /// The latest sign-in terminal of `tool`, running or ended, and how it
    /// ended.
    pub fn sign_in_status(&self, tool: &str) -> Option<(RunId, Option<RunOutcome>)> {
        let sign_ins = self.inner.sign_ins();
        let run = sign_ins.get(tool)?;
        let outcome = run.lock().outcome.clone();
        Some((run.id, outcome))
    }

    /// Stops the sign-in terminal of `tool`, if one is running.
    pub fn stop_sign_in(&self, tool: &str) -> Result<Option<RunOutcome>, RuntimeError> {
        let run = self.inner.sign_ins().get(tool).cloned();
        match run {
            Some(run) => self.stop_live(&run).map(Some),
            None => Ok(None),
        }
    }

    /// Attaches a new client: returns the current screen and, while the run
    /// is live, a stream of everything that happens after it.
    pub fn attach(&self, run: RunId) -> Result<Attachment, RuntimeError> {
        let run = self.inner.viewable_run(run)?;
        let client = ClientId(self.inner.next_client.fetch_add(1, Ordering::SeqCst));
        let mut live = run.lock();
        let snapshot = live.snapshot();
        let events = live
            .outcome
            .is_none()
            .then(|| live.subscribe(client, self.inner.config.subscriber_capacity));
        drop(live);
        Ok(Attachment {
            client,
            snapshot,
            events,
            run,
        })
    }

    /// Stops a run: `SIGTERM` to its process group, then `SIGKILL` after the
    /// grace period. Returns how it ended. Blocks until then.
    pub fn stop(&self, run: RunId) -> Result<RunOutcome, RuntimeError> {
        let run = self.inner.live_run(run)?;
        self.stop_live(&run)
    }

    fn stop_live(&self, run: &Run) -> Result<RunOutcome, RuntimeError> {
        let cfg = &self.inner.config;
        let mut live = run.lock();
        if let Some(outcome) = &live.outcome {
            return Ok(outcome.clone());
        }
        live.stop_requested = true;
        // A hang-up too, as when a terminal closes: an interactive shell
        // ignores SIGTERM but exits on SIGHUP, so a console ends at once
        // instead of after the grace period.
        signal_group(run.pgid, Signal::TERM);
        signal_group(run.pgid, Signal::HUP);
        let (live, _) = run
            .exited
            .wait_timeout_while(live, cfg.stop_grace, |l| l.outcome.is_none())
            .unwrap_or_else(|p| p.into_inner());
        if let Some(outcome) = &live.outcome {
            return Ok(outcome.clone());
        }
        // Still holding the lock and no outcome: the leader is not reaped,
        // so the process group ID is still ours.
        signal_group(run.pgid, Signal::KILL);
        let (live, _) = run
            .exited
            .wait_timeout_while(live, cfg.kill_wait, |l| l.outcome.is_none())
            .unwrap_or_else(|p| p.into_inner());
        live.outcome
            .clone()
            .ok_or(RuntimeError::StopTimeout(run.id))
    }

    /// Plain-text contents of a live run's current screen.
    pub fn screen_text(&self, run: RunId) -> Result<String, RuntimeError> {
        Ok(self.inner.viewable_run(run)?.lock().screen_text())
    }

    /// How a live run ended, or `None` while it is running.
    pub fn outcome(&self, run: RunId) -> Result<Option<RunOutcome>, RuntimeError> {
        Ok(self.inner.viewable_run(run)?.lock().outcome.clone())
    }

    /// What a live run appears to be doing; `None` once it has ended.
    pub fn activity(&self, run: RunId) -> Option<Activity> {
        self.attention(run).map(|(activity, _)| activity)
    }

    /// Current activity and cumulative terminal bells for a live run.
    pub fn attention(&self, run: RunId) -> Option<(Activity, u64)> {
        let run = self.inner.live_run(run).ok()?;
        let bells = {
            let terminal = run.lock();
            if terminal.outcome.is_some() {
                return None;
            }
            terminal.bells()
        };
        let clock = run.activity.lock().unwrap_or_else(|p| p.into_inner());
        Some((clock.activity(Instant::now()), bells))
    }

    /// Records that the operator opened or interacted with a live run's view,
    /// so finished work stops waiting for review.
    pub fn mark_seen(&self, run: RunId) -> Result<(), RuntimeError> {
        let run = self.inner.live_run(run)?;
        run.activity
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .seen();
        Ok(())
    }

    /// Runs started by this server process.
    pub fn live_runs(&self) -> Vec<RunId> {
        self.inner
            .runs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .copied()
            .collect()
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        // Behave like a process exit: stop recording results, then end the
        // spawner thread so the kernel kills every child (PDEATHSIG).
        self.inner.shutting_down.store(true, Ordering::SeqCst);
        self.spawner = None;
        if let Some(handle) = self.spawner_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Sends a signal to a process group, ignoring "no such process".
fn signal_group(pgid: Pid, signal: Signal) {
    let _ = rustix::process::kill_process_group(pgid, signal);
}

fn read_loop(run: &Run, mut reader: File, done: &std_mpsc::Sender<()>) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                run.activity
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .output(Instant::now());
                run.lock().output(&buf[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            // EIO: every process closed the terminal.
            Err(_) => break,
        }
    }
    let _ = done.send(());
}

fn wait_loop(inner: &Inner, run: &Run, mut child: Child, reader_done: &std_mpsc::Receiver<()>) {
    // Wait for exit without reaping, so the PID (and process group ID)
    // stays reserved until the outcome is recorded under the run lock.
    while let Err(Errno::INTR) = rustix::process::waitid(
        WaitId::Pid(run.pgid),
        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
    ) {}
    // Give the reader a moment to drain the remaining output.
    let _ = reader_done.recv_timeout(inner.config.exit_drain);

    let mut live = run.lock();
    let status = child.wait().ok();
    let exit_code = status.and_then(|s| s.code());
    let exit_signal = status.and_then(|s| s.signal());
    let event = if live.stop_requested {
        RunEvent::StopCompleted
    } else {
        RunEvent::Exited {
            success: exit_code == Some(0),
        }
    };
    let state = RunState::Running.apply(event).unwrap_or(RunState::Failed);
    if run.record && !inner.shutting_down.load(Ordering::SeqCst) {
        let end = RunEnd {
            exit_code,
            exit_signal,
            error: None,
            log_truncated: live.log_truncated,
        };
        if let Err(e) = inner.store().apply_run_event(run.id, event, None, &end) {
            eprintln!("could not record the end of run {}: {e}", run.id);
        }
    }
    live.finish(RunOutcome {
        state,
        exit_code,
        exit_signal,
    });
    run.exited.notify_all();
}

/// One client's connection to a run.
///
/// Dropping it detaches the client; if it held control, control is
/// released. The run keeps going.
pub struct Attachment {
    client: ClientId,
    /// Screen state at the moment of attaching.
    pub snapshot: Snapshot,
    /// Everything after the snapshot, in order; `None` if the run had
    /// already finished. The stream ends after [`crate::Event::Exited`], or
    /// early if this client fell too far behind (attach again).
    pub events: Option<mpsc::Receiver<crate::Event>>,
    run: Arc<Run>,
}

impl Attachment {
    pub fn client(&self) -> ClientId {
        self.client
    }

    /// Makes this client the only one allowed to type and resize.
    pub fn take_control(&self) -> Result<(), RuntimeError> {
        let mut live = self.run.lock();
        if live.outcome.is_some() {
            return Err(RuntimeError::RunFinished(self.run.id));
        }
        live.set_controller(Some(self.client));
        Ok(())
    }

    /// Releases this client's lease. A stale release leaves the new controller alone.
    pub fn release_control(&self) {
        let mut live = self.run.lock();
        if live.controller() == Some(self.client) {
            live.set_controller(None);
        }
    }

    fn require_control(&self, live: &LiveTerminal) -> Result<(), RuntimeError> {
        if live.outcome.is_some() {
            return Err(RuntimeError::RunFinished(self.run.id));
        }
        if live.controller() != Some(self.client) {
            return Err(RuntimeError::NotController(self.run.id));
        }
        Ok(())
    }

    /// Sends keystrokes to the program. Only the controller may type.
    pub fn input(&self, data: &[u8]) -> Result<(), RuntimeError> {
        {
            let live = self.run.lock();
            self.require_control(&live)?;
        }
        self.run
            .activity
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .input(Instant::now());
        self.run
            .master
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .write_all(data)
            .map_err(|e| RuntimeError::io("write to terminal", e))
    }

    /// Changes the terminal size. Only the controller may resize.
    pub fn resize(&self, size: TermSize) -> Result<(), RuntimeError> {
        let mut live = self.run.lock();
        self.require_control(&live)?;
        {
            let master = self.run.master.lock().unwrap_or_else(|p| p.into_inner());
            pty::set_size(&*master, size).map_err(|e| RuntimeError::io("resize terminal", e))?;
        }
        live.resize(size);
        self.run
            .activity
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .last_resize = Some(Instant::now());
        Ok(())
    }
}

impl Drop for Attachment {
    fn drop(&mut self) {
        self.run.lock().detach(self.client);
    }
}

#[cfg(test)]
mod activity_tests {
    use super::*;

    #[test]
    fn judges_activity_from_timing_only() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut c = ActivityClock::default();
        assert_eq!(c.activity(t0), Activity::Idle);
        // The welcome screen: working, then idle (nobody asked anything).
        c.output(at(0));
        assert_eq!(c.activity(at(100)), Activity::Working);
        assert_eq!(c.activity(at(5_000)), Activity::Idle);
        // A keystroke's echo is not work.
        c.input(at(10_000));
        c.output(at(10_050));
        assert_eq!(c.activity(at(10_100)), Activity::Idle);
        // The answer: working, then waiting for the operator.
        c.output(at(11_000));
        assert_eq!(c.activity(at(11_500)), Activity::Working);
        assert_eq!(c.activity(at(20_000)), Activity::Waiting);
        // Looking at it clears it.
        c.seen();
        assert_eq!(c.activity(at(21_000)), Activity::Idle);
        // So does typing.
        c.output(at(22_000));
        assert_eq!(c.activity(at(30_000)), Activity::Waiting);
        c.input(at(31_000));
        assert_eq!(c.activity(at(35_000)), Activity::Idle);
    }
}
