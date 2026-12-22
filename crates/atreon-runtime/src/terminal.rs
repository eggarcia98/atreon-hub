//! Per-run terminal state: emulator, output sequence, subscribers, control
//! lease and output log. Always used under the run's mutex.

use std::fmt;
use std::fs::File;
use std::io::Write;
use std::num::NonZeroU16;
use std::sync::Arc;

use atreon_core::RunState;
use tokio::sync::mpsc;

use crate::RuntimeError;

/// Largest accepted terminal dimension.
const MAX_DIMENSION: u16 = 1000;

/// Terminal size in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermSize {
    pub rows: u16,
    pub cols: u16,
}

impl TermSize {
    /// Validates a size between 1x1 and 1000x1000.
    pub fn new(rows: u16, cols: u16) -> Result<Self, RuntimeError> {
        if rows == 0 || cols == 0 || rows > MAX_DIMENSION || cols > MAX_DIMENSION {
            return Err(RuntimeError::InvalidSize { rows, cols });
        }
        Ok(Self { rows, cols })
    }

    fn non_zero(self) -> (NonZeroU16, NonZeroU16) {
        // `new` guarantees both values are at least 1.
        (
            NonZeroU16::new(self.rows).unwrap_or(NonZeroU16::MIN),
            NonZeroU16::new(self.cols).unwrap_or(NonZeroU16::MIN),
        )
    }
}

/// Identifies one attached client within this server process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClientId(pub(crate) u64);

impl fmt::Display for ClientId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "client-{}", self.0)
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    pub state: RunState,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
}

/// Something that happened in a run after the client's snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Terminal output, numbered consecutively after the snapshot's `seq`.
    Output { seq: u64, data: Arc<[u8]> },
    /// The controlling client changed the terminal size.
    Resized(TermSize),
    /// Control moved to another client, or was released.
    ControlChanged(Option<ClientId>),
    /// The process ended. No further events follow.
    Exited(RunOutcome),
}

/// The state a newly attached client starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Sequence number of the last output included; live events continue
    /// at `seq + 1`.
    pub seq: u64,
    pub size: TermSize,
    /// Escape sequences that reproduce the current screen on a terminal
    /// emulator of `size`: reset, main or alternate screen, contents,
    /// cursor and input modes.
    pub data: Vec<u8>,
    pub controller: Option<ClientId>,
    pub outcome: Option<RunOutcome>,
}

struct Subscriber {
    client: ClientId,
    tx: mpsc::Sender<Event>,
}

// Let the parser distinguish a bell from a BEL terminating an OSC string.
#[derive(Default)]
struct Notifications(u64);

impl vt100::Callbacks for Notifications {
    fn audible_bell(&mut self, _: &mut vt100::Screen) {
        self.0 += 1;
    }
}

/// Mutable state of one run.
pub(crate) struct LiveTerminal {
    parser: vt100::Parser<Notifications>,
    seq: u64,
    size: TermSize,
    subscribers: Vec<Subscriber>,
    controller: Option<ClientId>,
    pub(crate) outcome: Option<RunOutcome>,
    pub(crate) stop_requested: bool,
    log: Option<File>,
    log_bytes: u64,
    log_limit: u64,
    pub(crate) log_truncated: bool,
}

impl LiveTerminal {
    /// `log` is `None` for a terminal whose output must not be kept (a
    /// sign-in, which can show codes).
    pub(crate) fn new(
        size: TermSize,
        scrollback: usize,
        log: Option<File>,
        log_limit: u64,
    ) -> Self {
        let (rows, cols) = size.non_zero();
        Self {
            parser: vt100::Parser::new_with_callbacks(
                rows,
                cols,
                scrollback,
                Notifications::default(),
            ),
            seq: 0,
            size,
            subscribers: Vec::new(),
            controller: None,
            outcome: None,
            stop_requested: false,
            log,
            log_bytes: 0,
            log_limit,
            log_truncated: false,
        }
    }

    /// Records program output: updates the screen, appends to the log
    /// (until the limit) and forwards it to subscribers.
    pub(crate) fn output(&mut self, data: &[u8]) {
        self.parser.process(data);
        self.seq += 1;
        self.append_log(data);
        let event = Event::Output {
            seq: self.seq,
            data: Arc::from(data),
        };
        self.broadcast(&event);
    }

    pub(crate) fn bells(&self) -> u64 {
        self.parser.callbacks().0
    }

    fn append_log(&mut self, data: &[u8]) {
        let Some(log) = self.log.as_mut() else {
            return;
        };
        let room = self.log_limit.saturating_sub(self.log_bytes);
        let take = usize::try_from(room).unwrap_or(usize::MAX).min(data.len());
        if log.write_all(&data[..take]).is_err() {
            self.log = None;
            self.log_truncated = true;
            return;
        }
        self.log_bytes += take as u64;
        if take < data.len() {
            self.log = None;
            self.log_truncated = true;
        }
    }

    /// Sends `event` to every subscriber. A subscriber whose queue is full
    /// is dropped; its receiver then ends and the client must attach again
    /// to get a fresh snapshot, instead of silently missing output.
    fn broadcast(&mut self, event: &Event) {
        self.subscribers
            .retain(|s| s.tx.try_send(event.clone()).is_ok());
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        let screen = self.parser.screen();
        let mut data = Vec::new();
        // Full reset, then the right screen buffer, then the contents.
        data.extend_from_slice(b"\x1bc");
        if screen.alternate_screen() {
            data.extend_from_slice(b"\x1b[?1049h");
        }
        data.extend_from_slice(screen.state_formatted().as_bytes());
        Snapshot {
            seq: self.seq,
            size: self.size,
            data,
            controller: self.controller,
            outcome: self.outcome.clone(),
        }
    }

    pub(crate) fn screen_text(&self) -> String {
        self.parser.screen().contents()
    }

    pub(crate) fn subscribe(&mut self, client: ClientId, capacity: usize) -> mpsc::Receiver<Event> {
        let (tx, rx) = mpsc::channel(capacity.max(1));
        self.subscribers.push(Subscriber { client, tx });
        rx
    }

    /// Removes a client; releases control if it held it.
    pub(crate) fn detach(&mut self, client: ClientId) {
        self.subscribers.retain(|s| s.client != client);
        if self.controller == Some(client) {
            self.set_controller(None);
        }
    }

    pub(crate) fn controller(&self) -> Option<ClientId> {
        self.controller
    }

    pub(crate) fn set_controller(&mut self, client: Option<ClientId>) {
        if self.controller != client {
            self.controller = client;
            self.broadcast(&Event::ControlChanged(client));
        }
    }

    pub(crate) fn resize(&mut self, size: TermSize) {
        let (rows, cols) = size.non_zero();
        self.parser.set_size(rows, cols);
        self.size = size;
        self.broadcast(&Event::Resized(size));
    }

    /// Records the outcome and sends the final event. Subscribers are then
    /// dropped so their receivers end after `Exited`.
    pub(crate) fn finish(&mut self, outcome: RunOutcome) {
        self.outcome = Some(outcome.clone());
        self.controller = None;
        if let Some(log) = self.log.as_mut() {
            let _ = log.sync_all();
        }
        self.broadcast(&Event::Exited(outcome));
        self.subscribers.clear();
    }
}

#[test]
fn counts_bells_but_ignores_split_title_terminators() {
    let mut terminal = LiveTerminal::new(TermSize::new(24, 80).unwrap(), 0, None, 0);
    terminal.output(b"\x1b]0;working");
    terminal.output(b"\x07");
    assert_eq!(terminal.bells(), 0);
    terminal.output(b"\x07done\x07");
    assert_eq!(terminal.bells(), 2);
}
