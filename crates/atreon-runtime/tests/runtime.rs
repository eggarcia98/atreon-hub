//! Phase P3 acceptance tests for the run supervisor, using a small
//! full-screen shell program instead of a real agent.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use atreon_core::{InstanceName, RepoId, RoomEvent, RoomId, RunId, RunState};
use atreon_instance::{Config, ManagedRoot};
use atreon_runtime::{
    Event, LaunchRequest, Launched, RuntimeConfig, RuntimeError, SignInRequest, Supervisor,
    TermSize,
};
use atreon_store::{NewMember, NewRoom, Store, StoreError};
use tempfile::TempDir;
use tokio::sync::mpsc::Receiver;

/// A minimal full-screen program: switches to the alternate screen, draws
/// at fixed positions and reacts to input lines.
const TUI: &str = r#"
printf '\033[?1049h\033[2J\033[H'
printf 'READY'
while IFS= read -r line; do
  case "$line" in
    size) printf '\033[3;1HSIZE:%s\033[K' "$(stty size)" ;;
    quit) exit 7 ;;
    *) printf '\033[5;1HGOT:%s\033[K' "$line" ;;
  esac
done
"#;

const TIMEOUT: Duration = Duration::from_secs(10);

struct Env {
    _tmp: TempDir,
    root: ManagedRoot,
    room: RoomId,
    cwd: PathBuf,
    home: PathBuf,
}

fn setup() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let config = Config::generate(
        InstanceName::new("dev").unwrap(),
        7401,
        tmp.path().join("root"),
        vec![],
    )
    .unwrap();
    let root = ManagedRoot::create(&config).unwrap();
    let mut store = Store::create(&root.database_path()).unwrap();
    store
        .bind_instance(config.instance.id, &config.instance.name)
        .unwrap();
    let repo = RepoId::new("frontend").unwrap();
    let op = store.begin_clone(&repo, "u", true).unwrap();
    store.finish_clone(op, &repo, Ok(())).unwrap();
    let (room, op) = store
        .create_room(
            &NewRoom::titled("t"),
            &[NewMember {
                repo_id: repo,
                base_ref: "main".into(),
                base_commit: "a".repeat(40),
            }],
        )
        .unwrap();
    store
        .apply_room_event(room, RoomEvent::ProvisionSucceeded, None)
        .unwrap();
    store.finish_operation(op, Ok(())).unwrap();

    let room_dir = root.rooms_dir().join(room.dir_name());
    let cwd = room_dir.join("frontend");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(room_dir.join(".atreon/sessions")).unwrap();
    let home = tmp.path().join("home");
    fs::create_dir(&home).unwrap();
    Env {
        _tmp: tmp,
        root,
        room,
        cwd,
        home,
    }
}

fn fast_config() -> RuntimeConfig {
    RuntimeConfig {
        stop_grace: Duration::from_millis(500),
        kill_wait: Duration::from_secs(5),
        exit_drain: Duration::from_millis(200),
        ..RuntimeConfig::default()
    }
}

fn start(env: &Env) -> (Supervisor, Vec<RunId>) {
    let store = Store::open_existing(&env.root.database_path()).unwrap();
    Supervisor::start(store, env.root.clone(), fast_config()).unwrap()
}

fn request(env: &Env, key: &str, script: &str) -> LaunchRequest {
    LaunchRequest {
        room: env.room,
        tool: "fake".into(),
        anchor: RepoId::new("frontend").unwrap(),
        scope: atreon_core::SessionScope::Room,
        session: None,
        native_session_id: None,
        tool_version: None,
        idempotency_key: key.into(),
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".into(), script.into()],
        cwd: env.cwd.clone(),
        env: vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("HOME".into(), env.home.clone().into_os_string()),
        ],
        size: TermSize::new(24, 80).unwrap(),
        console: false,
    }
}

fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_screen(sup: &Supervisor, run: RunId, text: &str) {
    wait_until(&format!("screen to contain {text:?}"), || {
        sup.screen_text(run).unwrap().contains(text)
    });
}

fn next_event(rx: &mut Receiver<Event>) -> Option<Event> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match rx.try_recv() {
            Ok(event) => return Some(event),
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => return None,
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                assert!(Instant::now() < deadline, "timed out waiting for an event");
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// Renders snapshot bytes plus later output in a fresh emulator, like a
/// client would.
fn render(rows: u16, cols: u16, chunks: &[&[u8]]) -> vt100::Parser {
    let mut parser = vt100::Parser::new(
        std::num::NonZeroU16::new(rows).unwrap(),
        std::num::NonZeroU16::new(cols).unwrap(),
        0,
    );
    for chunk in chunks {
        parser.process(chunk);
    }
    parser
}

fn launch(sup: &Supervisor, req: LaunchRequest) -> RunId {
    match sup.launch(req).unwrap() {
        Launched::Started(id) => id,
        Launched::Existing(id) => panic!("unexpected existing run {id}"),
    }
}

fn process_gone(pid: i64) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(_) => true,
        // A zombie has exited; it only waits to be reaped by its parent.
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .is_some_and(|s| s.trim_start().starts_with('Z')),
    }
}

fn db(env: &Env) -> Store {
    Store::open_existing(&env.root.database_path()).unwrap()
}

// ---------------------------------------------------------------------------

#[test]
fn run_survives_detach_and_new_client_sees_same_screen() {
    let env = setup();
    let (sup, _) = start(&env);
    let run = launch(&sup, request(&env, "k1", TUI));
    {
        let a = sup.attach(run).unwrap();
        a.take_control().unwrap();
        wait_for_screen(&sup, run, "READY");
        a.input(b"hello\r").unwrap();
        wait_for_screen(&sup, run, "GOT:hello");
    } // every client detached

    thread::sleep(Duration::from_millis(200));
    assert_eq!(sup.outcome(run).unwrap(), None, "the program keeps running");

    let b = sup.attach(run).unwrap();
    let snap = &b.snapshot;
    assert_eq!(snap.controller, None, "control was released on detach");
    let client_view = render(snap.size.rows, snap.size.cols, &[&snap.data]);
    let screen = client_view.screen();
    assert!(screen.alternate_screen(), "alternate screen restored");
    assert!(screen.contents().contains("READY"));
    assert!(screen.contents().contains("GOT:hello"));
    assert_eq!(screen.contents(), sup.screen_text(run).unwrap());

    // The new client can take over and keep working.
    b.take_control().unwrap();
    b.input(b"again\r").unwrap();
    wait_for_screen(&sup, run, "GOT:again");
}

#[test]
fn snapshot_plus_events_reproduce_screen_without_gaps() {
    let env = setup();
    let (sup, _) = start(&env);
    let run = launch(&sup, request(&env, "k1", TUI));
    wait_for_screen(&sup, run, "READY");

    let mut a = sup.attach(run).unwrap();
    a.take_control().unwrap();
    let snap = a.snapshot.clone();
    let mut chunks: Vec<Vec<u8>> = vec![snap.data.clone()];
    let mut expected_seq = snap.seq + 1;
    for word in ["one", "two", "three"] {
        a.input(format!("{word}\r").as_bytes()).unwrap();
    }
    wait_for_screen(&sup, run, "GOT:three");
    let rx = a.events.as_mut().unwrap();
    // Drain everything produced so far.
    thread::sleep(Duration::from_millis(100));
    while let Ok(event) = rx.try_recv() {
        if let Event::Output { seq, data } = event {
            assert_eq!(seq, expected_seq, "no gaps or duplicates");
            expected_seq += 1;
            chunks.push(data.to_vec());
        }
    }
    let refs: Vec<&[u8]> = chunks.iter().map(Vec::as_slice).collect();
    let view = render(snap.size.rows, snap.size.cols, &refs);
    assert_eq!(view.screen().contents(), sup.screen_text(run).unwrap());
}

#[test]
fn only_the_controller_can_type_or_resize() {
    let env = setup();
    let (sup, _) = start(&env);
    let run = launch(&sup, request(&env, "k1", TUI));
    wait_for_screen(&sup, run, "READY");
    let a = sup.attach(run).unwrap();
    let mut b = sup.attach(run).unwrap();
    let size = TermSize::new(30, 100).unwrap();

    assert!(matches!(
        a.input(b"x\r"),
        Err(RuntimeError::NotController(_))
    ));
    assert!(matches!(
        a.resize(size),
        Err(RuntimeError::NotController(_))
    ));

    a.take_control().unwrap();
    assert!(matches!(
        b.input(b"x\r"),
        Err(RuntimeError::NotController(_))
    ));
    a.input(b"from-a\r").unwrap();
    wait_for_screen(&sup, run, "GOT:from-a");

    // Explicit transfer: B takes control; A loses it.
    b.take_control().unwrap();
    assert!(matches!(
        a.input(b"x\r"),
        Err(RuntimeError::NotController(_))
    ));
    b.resize(size).unwrap();
    b.input(b"size\r").unwrap();
    wait_for_screen(&sup, run, "SIZE:30 100");

    // B saw the control changes and the resize.
    let b_client = b.client();
    let rx = b.events.as_mut().unwrap();
    let mut saw_control = false;
    let mut saw_resize = false;
    while !(saw_control && saw_resize) {
        match next_event(rx).expect("event") {
            Event::ControlChanged(Some(c)) if c == b_client => saw_control = true,
            Event::Resized(s) if s == size => saw_resize = true,
            _ => {}
        }
    }

    drop(b);
    let c = sup.attach(run).unwrap();
    assert_eq!(c.snapshot.controller, None, "control is free after detach");
    assert_eq!(c.snapshot.size, size);
}

#[test]
fn exit_status_is_recorded_and_streamed() {
    let env = setup();
    let (sup, _) = start(&env);
    let run = launch(&sup, request(&env, "k1", TUI));
    wait_for_screen(&sup, run, "READY");
    let mut a = sup.attach(run).unwrap();
    a.take_control().unwrap();
    a.input(b"quit\r").unwrap();

    let rx = a.events.as_mut().unwrap();
    let outcome = loop {
        match next_event(rx) {
            Some(Event::Exited(outcome)) => break outcome,
            Some(_) => {}
            None => panic!("stream ended without Exited"),
        }
    };
    assert_eq!(outcome.state, RunState::Failed);
    assert_eq!(outcome.exit_code, Some(7));
    assert!(next_event(rx).is_none(), "stream ends after Exited");

    let rec = db(&env).run(run).unwrap().unwrap();
    assert_eq!(rec.state, RunState::Failed);
    assert_eq!(rec.exit_code, Some(7));
    assert!(rec.ended_at.is_some());
    assert!(matches!(a.input(b"x"), Err(RuntimeError::RunFinished(_))));

    // A successful program, after the first run finished.
    let ok = launch(&sup, request(&env, "k2", "printf done"));
    wait_until("success", || sup.outcome(ok).unwrap().is_some());
    assert_eq!(sup.outcome(ok).unwrap().unwrap().state, RunState::Succeeded);
    let late = sup.attach(ok).unwrap();
    assert!(late.events.is_none(), "finished runs have no live stream");
    assert!(late.snapshot.outcome.is_some());
}

#[test]
fn stop_ends_the_whole_process_group() {
    let env = setup();
    let (sup, _) = start(&env);
    let script = r#"sleep 1000 & printf 'CHILD:%s:' "$!"; wait"#;
    let run = launch(&sup, request(&env, "k1", script));
    wait_for_screen(&sup, run, "CHILD:");
    let text = sup.screen_text(run).unwrap();
    let child: i64 = text.split(':').nth(1).unwrap().trim().parse().unwrap();
    assert!(!process_gone(child));

    let outcome = sup.stop(run).unwrap();
    assert_eq!(outcome.state, RunState::Stopped);
    wait_until("background child to end", || process_gone(child));
    assert_eq!(db(&env).run(run).unwrap().unwrap().state, RunState::Stopped);
    // Stopping again just reports the outcome.
    assert_eq!(sup.stop(run).unwrap().state, RunState::Stopped);
}

#[test]
fn stop_escalates_to_sigkill() {
    let env = setup();
    let (sup, _) = start(&env);
    let script = r#"trap '' TERM HUP; printf 'STUBBORN'; while :; do sleep 0.05; done"#;
    let run = launch(&sup, request(&env, "k1", script));
    wait_for_screen(&sup, run, "STUBBORN");
    let started = Instant::now();
    let outcome = sup.stop(run).unwrap();
    assert_eq!(outcome.state, RunState::Stopped);
    assert_eq!(outcome.exit_signal, Some(9));
    assert!(
        started.elapsed() >= Duration::from_millis(400),
        "grace period honored"
    );
}

#[test]
fn launch_is_idempotent_and_one_run_per_room() {
    let env = setup();
    let (sup, _) = start(&env);
    let run = launch(&sup, request(&env, "same-key", TUI));
    assert_eq!(
        sup.launch(request(&env, "same-key", TUI)).unwrap(),
        Launched::Existing(run)
    );
    assert!(matches!(
        sup.launch(request(&env, "other-key", TUI)),
        Err(RuntimeError::Store(StoreError::ActiveRun { .. }))
    ));
    assert_eq!(db(&env).runs_for_room(env.room).unwrap().len(), 1);
    assert_eq!(sup.live_runs(), vec![run]);
}

#[test]
fn launch_refuses_wrong_directory_and_closed_room() {
    let env = setup();
    let (sup, _) = start(&env);
    let room_root = env.cwd.parent().unwrap().to_owned();
    for cwd in [
        room_root.clone(),
        room_root.join(".atreon"),
        PathBuf::from("/tmp"),
    ] {
        let mut req = request(&env, "k", TUI);
        req.cwd = cwd.clone();
        assert!(
            matches!(sup.launch(req), Err(RuntimeError::InvalidRequest(_))),
            "{}",
            cwd.display()
        );
    }
    let mut req = request(&env, "k", TUI);
    req.program = PathBuf::from("sh");
    assert!(matches!(
        sup.launch(req),
        Err(RuntimeError::InvalidRequest(_))
    ));

    db(&env)
        .apply_room_event(env.room, RoomEvent::Close, None)
        .unwrap();
    assert!(matches!(
        sup.launch(request(&env, "k", TUI)),
        Err(RuntimeError::Store(StoreError::RoomNotReady { .. }))
    ));
    assert!(db(&env).runs_for_room(env.room).unwrap().is_empty());
}

#[test]
fn server_restart_marks_runs_interrupted_without_rerun() {
    let env = setup();
    let (sup, interrupted) = start(&env);
    assert!(interrupted.is_empty());
    let run = launch(&sup, request(&env, "k1", "printf UP; sleep 1000"));
    wait_for_screen(&sup, run, "UP");
    let pid = db(&env).run(run).unwrap().unwrap().pid.unwrap();
    assert!(!process_gone(pid));

    drop(sup); // like the server process ending
    wait_until("agent to end with the server", || process_gone(pid));
    assert_eq!(
        db(&env).run(run).unwrap().unwrap().state,
        RunState::Running,
        "a dead server cannot record anything"
    );

    let (sup, interrupted) = start(&env);
    assert_eq!(interrupted, vec![run]);
    let rec = db(&env).run(run).unwrap().unwrap();
    assert_eq!(rec.state, RunState::Interrupted);
    assert!(rec.error.unwrap().contains("server stopped"));
    assert_eq!(
        db(&env).runs_for_room(env.room).unwrap().len(),
        1,
        "no rerun"
    );
    assert!(sup.live_runs().is_empty());
    assert!(matches!(sup.attach(run), Err(RuntimeError::RunNotLive(_))));
    // The room is free for a new, explicit launch.
    launch(&sup, request(&env, "k2", "true"));
}

#[test]
fn output_is_logged_privately_with_a_size_limit() {
    let env = setup();
    let store = Store::open_existing(&env.root.database_path()).unwrap();
    let cfg = RuntimeConfig {
        log_limit_bytes: 10,
        ..fast_config()
    };
    let (sup, _) = Supervisor::start(store, env.root.clone(), cfg).unwrap();
    let run = launch(&sup, request(&env, "k1", "printf 'HELLO-WORLD-0123456789'"));
    wait_until("exit", || sup.outcome(run).unwrap().is_some());

    let rec = db(&env).run(run).unwrap().unwrap();
    assert!(rec.log_truncated);
    let log = env
        .cwd
        .parent()
        .unwrap()
        .join(".atreon/sessions")
        .join(rec.session_id.to_string())
        .join(run.to_string())
        .join("output.log");
    assert_eq!(fs::read(&log).unwrap(), b"HELLO-WORL");
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&log), 0o600);
    assert_eq!(mode(log.parent().unwrap()), 0o700);
}

#[test]
fn sign_in_runs_outside_rooms_and_leaves_no_record() {
    let env = setup();
    let (sup, _) = start(&env);
    let sign_in = |script: &str| SignInRequest {
        tool: "fake".into(),
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".into(), script.into()],
        cwd: env.home.clone(),
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        size: TermSize::new(24, 80).unwrap(),
    };
    let first = sup.sign_in(sign_in(TUI)).unwrap();
    let Launched::Started(run) = first else {
        panic!("expected a new sign-in")
    };
    wait_for_screen(&sup, run, "READY");

    // One per tool: asking again returns the running one.
    assert!(matches!(sup.sign_in(sign_in(TUI)).unwrap(), Launched::Existing(r) if r == run));

    // Clients attach and type as with any run.
    let att = sup.attach(run).unwrap();
    att.take_control().unwrap();
    att.input(b"code-123\n").unwrap();
    wait_for_screen(&sup, run, "GOT:code-123");
    drop(att);

    let outcome = sup.stop_sign_in("fake").unwrap().unwrap();
    assert_eq!(outcome.state, RunState::Stopped);
    let (id, ended) = sup.sign_in_status("fake").unwrap();
    assert_eq!(id, run);
    assert!(ended.is_some());

    // Nothing in the store, and no output log anywhere under the root.
    assert!(db(&env).run(run).unwrap().is_none());
    let logs = walk(env.root.rooms_dir().as_path());
    assert!(logs.iter().all(|p| !p.ends_with("output.log")), "{logs:?}");

    // After it ended, a new sign-in starts.
    assert!(matches!(sup.sign_in(sign_in(TUI)).unwrap(), Launched::Started(r) if r != run));
    assert!(sup.stop_sign_in("other").unwrap().is_none());
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn stop_hangs_up_a_shell_that_ignores_sigterm() {
    // An interactive shell ignores SIGTERM; the hang-up ends it at once.
    let env = setup();
    let (sup, _) = start(&env);
    let script = r#"trap '' TERM; printf 'SHELL'; while :; do sleep 0.05; done"#;
    let run = launch(&sup, request(&env, "k1", script));
    wait_for_screen(&sup, run, "SHELL");
    let outcome = sup.stop(run).unwrap();
    assert_eq!(outcome.state, RunState::Stopped);
    assert_eq!(outcome.exit_signal, Some(1));
}
