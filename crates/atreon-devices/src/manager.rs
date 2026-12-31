//! The instance's devices and the clients that see them. Chrome starts with
//! the first device and stops with the last. A room's browser is a manager of
//! its own, with one desktop device.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::browsers::{BROWSER_LIMIT, Place, Places};
use crate::cdp::{Cdp, Event};
use crate::chrome::{Launcher, Process};
use crate::device::{Command, Custom, Device, Layout, Meta, ProfileId, Size, address};
use crate::protocol::{ClientMessage, TouchPoint};
use crate::{DeviceError, profile};

/// Devices at once, in the whole instance.
pub const LIMIT: usize = 2;

const NAVIGATE: Duration = Duration::from_secs(30);
const HIT: Duration = Duration::from_secs(3);
/// Time Chrome is given to leave before its processes are killed.
const CLOSE_GRACE: Duration = Duration::from_secs(3);
/// Messages kept for a client that does not read.
const QUEUE: usize = 64;
const MAX_TEXT_BYTES: usize = 64 * 1024;
const HIT_SCRIPT: &str = include_str!("hit.js");
const COPY_SCRIPT: &str = include_str!("copy.js");
/// The most a page's selection may take to a client's clipboard.
const MAX_COPY_BYTES: usize = 1024 * 1024;
const MAX_KEY_BYTES: usize = 64;
/// A key types one character, or a few code points.
const MAX_KEY_TEXT_BYTES: usize = 32;
/// Modifier bits, as Chrome numbers them.
const ALT: u32 = 1;
const CTRL: u32 = 2;
const META: u32 = 4;
const MODS: u32 = 15;

/// A room holding devices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoomDevices {
    pub id: u64,
    pub name: String,
    pub devices: usize,
}

/// What goes to a client: JSON, or a device id followed by a JPEG.
#[derive(Debug)]
pub enum Outgoing {
    Text(String),
    Frame(Arc<Vec<u8>>),
}

/// What a device's task says about it.
pub(crate) struct View {
    pub(crate) profile: ProfileId,
    pub(crate) standalone: bool,
    pub(crate) layout: Layout,
    pub(crate) meta: Option<Meta>,
    pub(crate) url: String,
    pub(crate) popup: bool,
}

struct Dialog {
    session: String,
    message: Value,
}

struct Slot {
    uid: u64,
    room: u64,
    room_name: String,
    /// Shown to clients once its first page is set up.
    ready: bool,
    context: Option<String>,
    commands: Option<mpsc::UnboundedSender<Command>>,
    view: Option<View>,
    /// Sessions of its pages; the last is on top.
    sessions: Vec<String>,
    last_frame: Option<Arc<Vec<u8>>>,
    watched: bool,
    /// Clients lending it their screen size.
    holders: HashSet<u64>,
    /// The client whose size a room browser has.
    sized_by: Option<u64>,
    dialog: Option<Dialog>,
    /// Its room's place among the open browsers, freed with the slot.
    _place: Option<Place>,
}

struct Client {
    room: u64,
    watch: Option<usize>,
    /// The client's copy of the state is out of date.
    dirty: bool,
    queue: VecDeque<String>,
    /// The newest frame not yet sent, and whether one awaits its ack.
    next: [Option<Arc<Vec<u8>>>; LIMIT],
    busy: [bool; LIMIT],
    /// The size of its browser tab.
    size: Option<Size>,
    /// Selections still being read, and the keys waiting for them: Chrome
    /// handles input ahead of scripts, so a cut would take the text first.
    copying: u32,
    held: Vec<Input>,
    wake: Arc<Notify>,
}

impl Client {
    fn say(&mut self, message: &Value) {
        if self.queue.len() >= QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(message.to_string());
        self.wake.notify_one();
    }
}

/// A command for a page, kept to be sent later.
struct Input {
    method: &'static str,
    params: Value,
    session: String,
}

struct State {
    enabled: bool,
    closing: bool,
    cdp: Option<Cdp>,
    ids: u64,
    slots: [Option<Slot>; LIMIT],
    clients: HashMap<u64, Client>,
}

impl State {
    fn next_id(&mut self) -> u64 {
        self.ids += 1;
        self.ids
    }

    fn index(&self, uid: u64) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.uid == uid))
    }

    fn slot(&mut self, uid: u64) -> Option<&mut Slot> {
        self.slots.iter_mut().flatten().find(|s| s.uid == uid)
    }

    fn by_session(&self, session: &str) -> Option<usize> {
        self.slots.iter().position(|s| {
            s.as_ref()
                .is_some_and(|s| s.sessions.iter().any(|x| x == session))
        })
    }

    fn changed(&mut self) {
        for client in self.clients.values_mut() {
            client.dirty = true;
            client.wake.notify_one();
        }
    }

    /// Tells the clients watching device `index`.
    fn tell_watching(&mut self, index: usize, message: &Value) {
        for client in self.clients.values_mut() {
            if client.watch == Some(index) {
                client.say(message);
            }
        }
    }

    /// Tells each device whether anybody watches it, when that changed.
    fn update_watched(&mut self) {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let Some(slot) = slot else { continue };
            let watched = self
                .clients
                .values()
                .any(|c| c.room == slot.room && c.watch == Some(index));
            if watched != slot.watched {
                slot.watched = watched;
                if let Some(commands) = &slot.commands {
                    let _ = commands.send(Command::Watched);
                }
            }
        }
    }

    /// Takes a device away and returns its browser context, to dispose of.
    fn remove(&mut self, index: usize) -> Option<String> {
        let slot = self.slots[index].take()?;
        if slot.dialog.is_some() {
            self.tell_watching(index, &json!({"t": "dialog_closed", "id": index}));
        }
        for client in self.clients.values_mut() {
            if client.watch == Some(index) {
                client.watch = None;
            }
            client.next[index] = None;
            client.busy[index] = false;
        }
        self.changed();
        slot.context
    }

    fn remove_where(&mut self, matches: impl Fn(&Slot) -> bool) -> (bool, Vec<String>) {
        let mut removed = false;
        let mut contexts = Vec::new();
        for index in 0..LIMIT {
            if self.slots[index].as_ref().is_some_and(&matches) {
                removed = true;
                contexts.extend(self.remove(index));
            }
        }
        (removed, contexts)
    }

    /// Gives up the sizes `viewer` lent. A browser takes the size of another
    /// client that watches it.
    fn release_lent(&mut self, viewer: u64) {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let Some(slot) = slot else { continue };
            if slot.sized_by == Some(viewer) {
                let next = self
                    .clients
                    .iter()
                    .filter(|(id, c)| **id != viewer && c.watch == Some(index))
                    .filter_map(|(id, c)| c.size.map(|size| (*id, size)))
                    .max_by_key(|(id, _)| *id);
                slot.sized_by = next.map(|(id, _)| id);
                if let Some((_, size)) = next
                    && let Some(commands) = &slot.commands
                {
                    let _ = commands.send(Command::Size {
                        size,
                        reveal: false,
                    });
                }
            }
            if slot.holders.remove(&viewer)
                && slot.holders.is_empty()
                && let Some(commands) = &slot.commands
            {
                let _ = commands.send(Command::Restore);
            }
        }
    }
}

struct Running {
    cdp: Cdp,
    process: Option<Process>,
}

/// What a manager is for.
enum Kind {
    Simulator,
    Browser(Arc<Places>),
}

pub(crate) struct Shared {
    data_dir: PathBuf,
    /// Chrome's profile.
    dir: PathBuf,
    kind: Kind,
    launcher: Arc<dyn Launcher>,
    state: Mutex<State>,
    /// Held while the switch is saved and applied, so that the file and
    /// `enabled` agree.
    switch: Mutex<()>,
    /// Held while Chrome starts or stops.
    browser: tokio::sync::Mutex<Option<Running>>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// How the log names it.
    pub(crate) fn label(&self) -> &'static str {
        match self.kind {
            Kind::Simulator => "device simulator",
            Kind::Browser(_) => "room browser",
        }
    }

    fn browser_kind(&self) -> bool {
        matches!(self.kind, Kind::Browser(_))
    }

    pub(crate) fn publish(&self, uid: u64, view: View, sessions: Vec<String>) {
        let mut state = self.lock();
        let Some(index) = state.index(uid) else {
            return;
        };
        let Some(slot) = state.slots[index].as_mut() else {
            return;
        };
        if slot.sessions.last() != sessions.last() {
            slot.last_frame = None;
        }
        slot.view = Some(view);
        slot.sessions = sessions;
        // A dialog goes away with its page.
        if slot
            .dialog
            .as_ref()
            .is_some_and(|d| !slot.sessions.contains(&d.session))
        {
            slot.dialog = None;
            state.tell_watching(index, &json!({"t": "dialog_closed", "id": index}));
        }
        state.changed();
    }

    pub(crate) fn watched(&self, uid: u64) -> bool {
        self.lock().slot(uid).is_some_and(|s| s.watched)
    }

    /// The device closed itself (its last page is gone).
    pub(crate) fn gone(self: Arc<Self>, uid: u64) {
        let context = {
            let mut state = self.lock();
            let Some(index) = state.index(uid) else {
                return;
            };
            state.remove(index)
        };
        tokio::spawn(self.tidy(context.into_iter().collect()));
    }

    /// Disposes of closed devices' contexts, or stops Chrome when none is
    /// left.
    async fn tidy(self: Arc<Self>, contexts: Vec<String>) {
        let mut browser = self.browser.lock().await;
        let idle = self.lock().slots.iter().all(Option::is_none);
        if idle {
            self.stop(&mut browser).await;
        } else if let Some(running) = browser.as_ref() {
            for context in contexts {
                let _ = running
                    .cdp
                    .call(
                        "Target.disposeBrowserContext",
                        json!({"browserContextId": context}),
                        None,
                    )
                    .await;
            }
        }
    }

    /// Takes away the devices of a Chrome that ended, and says why.
    fn lost(&self, matches: impl Fn(&Slot) -> bool) {
        let mut state = self.lock();
        let (removed, _) = state.remove_where(matches);
        if removed {
            let message = if self.browser_kind() {
                "Chrome stopped. Open the browser to start it again."
            } else {
                "Chrome stopped. Open a device to start it again."
            };
            for client in state.clients.values_mut() {
                client.say(&json!({"t": "error", "message": message}));
            }
        }
    }

    async fn stop(&self, browser: &mut Option<Running>) {
        let Some(running) = browser.take() else {
            return;
        };
        self.lock().cdp = None;
        running.cdp.send("Browser.close", json!({}), None);
        if let Some(process) = running.process {
            process.stop(CLOSE_GRACE).await;
        }
        let dir = self.dir.clone();
        match tokio::task::spawn_blocking(move || profile::wipe(&dir)).await {
            Ok(Err(e)) => eprintln!("{}: {e}", self.label()),
            Err(e) => eprintln!("{}: {e}", self.label()),
            Ok(Ok(())) => {}
        }
    }

    /// The running Chrome, started if needed.
    async fn start(self: &Arc<Self>, browser: &mut Option<Running>) -> Result<Cdp, DeviceError> {
        if let Some(running) = browser.as_ref()
            && !running.cdp.is_closed()
        {
            return Ok(running.cdp.clone());
        }
        // A Chrome that died before `route` noticed: its devices go now.
        // A device still being opened has no context yet, and stays.
        if browser.is_some() {
            self.lost(|s| s.context.is_some());
        }
        self.stop(browser).await;
        let dir = self.dir.clone();
        let (launcher, desktop) = (self.launcher.clone(), self.browser_kind());
        let extra = tokio::task::spawn_blocking(move || {
            profile::prepare(&dir)?;
            if !desktop {
                return Ok(vec!["--hide-scrollbars".to_owned()]);
            }
            // May run the program, so it is asked here.
            let version = launcher
                .version()
                .ok_or_else(|| DeviceError::Chrome("its version could not be read".into()))?;
            Ok(vec![user_agent(&version)])
        })
        .await
        .map_err(|e| DeviceError::Io {
            path: self.dir.clone(),
            source: std::io::Error::other(e),
        })??;
        let connection =
            self.launcher
                .launch(&self.dir, &extra)
                .map_err(|source| DeviceError::Io {
                    path: self.dir.clone(),
                    source,
                })?;
        let (cdp, events) = Cdp::new(connection.reader, connection.writer);
        *browser = Some(Running {
            cdp: cdp.clone(),
            process: connection.process,
        });
        self.lock().cdp = Some(cdp.clone());
        let deny = cdp.request(
            "Browser.setDownloadBehavior",
            json!({"behavior": "deny"}),
            None,
        );
        let discover = cdp.request("Target.setDiscoverTargets", json!({"discover": true}), None);
        tokio::spawn(self.clone().route(cdp.clone(), events));
        for pending in [deny, discover] {
            if let Err(e) = pending.within(crate::cdp::TIMEOUT).await {
                self.stop(browser).await;
                return Err(e);
            }
        }
        Ok(cdp)
    }

    /// Hands Chrome's events to the devices, until Chrome ends.
    async fn route(self: Arc<Self>, cdp: Cdp, mut events: mpsc::UnboundedReceiver<Event>) {
        while let Some(event) = events.recv().await {
            self.event(&cdp, event);
        }
        let mut browser = self.browser.lock().await;
        // Stopped on purpose, or already replaced.
        if !browser.as_ref().is_some_and(|r| r.cdp.is_closed()) {
            return;
        }
        self.lost(|_| true);
        self.stop(&mut browser).await;
    }

    fn event(&self, cdp: &Cdp, event: Event) {
        let Event {
            method,
            params,
            session,
        } = event;
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let session = session.unwrap_or_default();
        match method.as_str() {
            "Page.screencastFrame" => {
                cdp.send(
                    "Page.screencastFrameAck",
                    json!({"sessionId": params["sessionId"]}),
                    Some(&session),
                );
                let Some(data) = params["data"].as_str() else {
                    return;
                };
                let mut state = self.lock();
                let Some(index) = state.by_session(&session) else {
                    return;
                };
                let Some(slot) = state.slots[index].as_mut() else {
                    return;
                };
                if slot.sessions.last() != Some(&session) {
                    return;
                }
                let mut frame = vec![index as u8];
                if B64.decode_vec(data, &mut frame).is_err() {
                    return;
                }
                let frame = Arc::new(frame);
                slot.last_frame = Some(frame.clone());
                let room = slot.room;
                for client in state.clients.values_mut() {
                    if client.room == room && client.watch == Some(index) {
                        client.next[index] = Some(frame.clone());
                        client.wake.notify_one();
                    }
                }
            }
            "Page.domContentEventFired" | "Page.loadEventFired" => {
                let state = self.lock();
                if let Some(slot) = state
                    .by_session(&session)
                    .and_then(|i| state.slots[i].as_ref())
                    && let Some(commands) = &slot.commands
                {
                    let settled = method == "Page.loadEventFired";
                    let _ = commands.send(Command::Loaded { session, settled });
                }
            }
            "Target.targetCreated" if params["targetInfo"]["type"] == "page" => {
                // A sign-in popup, or the device's own first page, which
                // its task already knows.
                let info = &params["targetInfo"];
                let state = self.lock();
                for slot in state.slots.iter().flatten() {
                    if slot.ready
                        && slot.context.as_deref() == info["browserContextId"].as_str()
                        && let Some(commands) = &slot.commands
                    {
                        let _ = commands.send(Command::Popup {
                            target: text(&info["targetId"]),
                            url: text(&info["url"]),
                        });
                    }
                }
            }
            "Target.targetInfoChanged" | "Target.targetDestroyed" => {
                let state = self.lock();
                for commands in state
                    .slots
                    .iter()
                    .flatten()
                    .filter_map(|s| s.commands.as_ref())
                {
                    let _ = commands.send(if method == "Target.targetDestroyed" {
                        Command::Destroyed(text(&params["targetId"]))
                    } else {
                        Command::Url {
                            target: text(&params["targetInfo"]["targetId"]),
                            url: text(&params["targetInfo"]["url"]),
                        }
                    });
                }
            }
            "Page.javascriptDialogOpening" => {
                let mut state = self.lock();
                let Some(index) = state.by_session(&session) else {
                    return;
                };
                let message = json!({"t": "dialog", "id": index, "kind": params["type"],
                    "message": params["message"],
                    "value": params["defaultPrompt"].as_str().unwrap_or_default()});
                if let Some(slot) = state.slots[index].as_mut() {
                    slot.dialog = Some(Dialog {
                        session,
                        message: message.clone(),
                    });
                }
                state.tell_watching(index, &message);
            }
            "Page.javascriptDialogClosed" => {
                let mut state = self.lock();
                let Some(index) = state.by_session(&session) else {
                    return;
                };
                let open = state.slots[index]
                    .as_mut()
                    .and_then(|s| s.dialog.take_if(|d| d.session == session));
                if open.is_some() {
                    state.tell_watching(index, &json!({"t": "dialog_closed", "id": index}));
                }
            }
            _ => {}
        }
    }

    fn state_message(&self, state: &State, room: u64) -> String {
        let profiles: serde_json::Map<String, Value> = [ProfileId::Iphone, ProfileId::Pixel]
            .into_iter()
            .map(|id| {
                let p = id.get();
                let value = json!({"name": p.name, "w": p.w, "h": p.h, "dpr": p.dpr,
                    "top": p.top, "bottom": p.bottom, "inset": p.inset, "android": p.android});
                (id.name().to_owned(), value)
            })
            .collect();
        let devices: Vec<Value> = state
            .slots
            .iter()
            .enumerate()
            .filter_map(|(id, slot)| {
                let slot = slot.as_ref().filter(|s| s.room == room && s.ready)?;
                let v = slot.view.as_ref()?;
                Some(
                    json!({"id": id, "profile": v.profile.name(), "standalone": v.standalone,
                    "w": v.layout.w, "h": v.layout.h, "rt": v.layout.rt, "rb": v.layout.rb,
                    "under": v.layout.under,
                    "color": v.meta.as_ref().map(|m| m.color),
                    "bg": v.meta.as_ref().map(|m| m.bg),
                    "url": v.url, "popup": v.popup}),
                )
            })
            .collect();
        let others: Vec<RoomDevices> = rooms(state).into_iter().filter(|r| r.id != room).collect();
        let limit = if self.browser_kind() {
            BROWSER_LIMIT
        } else {
            LIMIT
        };
        json!({"t": "state", "enabled": state.enabled, "installed": self.launcher.installed(),
            "limit": limit, "in_use": state.slots.iter().flatten().count(), "others": others,
            "profiles": profiles, "devices": devices})
        .to_string()
    }
}

fn rooms(state: &State) -> Vec<RoomDevices> {
    let mut out: Vec<RoomDevices> = Vec::new();
    for slot in state.slots.iter().flatten() {
        match out.iter_mut().find(|r| r.id == slot.room) {
            Some(room) => room.devices += 1,
            None => out.push(RoomDevices {
                id: slot.room,
                name: slot.room_name.clone(),
                devices: 1,
            }),
        }
    }
    out
}

/// Chrome's own user agent, without the "Headless" it would add. As a flag it
/// covers a popup's first request too.
fn user_agent(version: &str) -> String {
    let major = version.split('.').next().unwrap_or_default();
    format!(
        "--user-agent=Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
         Chrome/{major}.0.0.0 Safari/537.36"
    )
}

/// The editing a key does in a field, which Chrome is told apart.
fn editing(key: &str, mods: u32) -> Option<&'static str> {
    if mods & (ALT | CTRL | META) != CTRL {
        return None;
    }
    let shift = mods & 8 != 0;
    match key.to_ascii_lowercase().as_str() {
        "a" => Some("selectAll"),
        "z" if shift => Some("redo"),
        "z" => Some("undo"),
        "y" => Some("redo"),
        "x" => Some("cut"),
        _ => None,
    }
}

/// Goes to `url` apart, and tells `viewer` if it could not.
fn navigate(shared: &Arc<Shared>, viewer: u64, cdp: &Cdp, session: &str, url: String) {
    let pending = cdp.request("Page.navigate", json!({"url": url}), Some(session));
    let shared = shared.clone();
    tokio::spawn(async move {
        let problem = match pending.within(NAVIGATE).await {
            // Another navigation replaced this one.
            Ok(r) => r["errorText"]
                .as_str()
                .filter(|e| *e != "net::ERR_ABORTED")
                .map(str::to_owned),
            Err(e) => Some(e.to_string()),
        };
        if let Some(problem) = problem
            && let Some(client) = shared.lock().clients.get_mut(&viewer)
        {
            client.say(&json!({"t": "error", "message": format!("{url}: {problem}")}));
        }
    });
}

/// The instance's device simulator.
#[derive(Clone)]
pub struct Manager {
    shared: Arc<Shared>,
}

impl Manager {
    /// The simulator of the instance whose data is in `data_dir`. Removes a
    /// profile a previous process left.
    pub fn new(data_dir: PathBuf, launcher: Arc<dyn Launcher>) -> Self {
        let enabled =
            profile::load_enabled(&data_dir, profile::SIMULATOR_SETTINGS).unwrap_or_else(|e| {
                eprintln!("device simulator: off, its setting could not be read: {e}");
                false
            });
        let dir = profile::simulator_dir(&data_dir);
        if let Err(e) = profile::wipe(&dir) {
            eprintln!("device simulator: {e}");
        }
        Self::with(data_dir, dir, Kind::Simulator, launcher, enabled, false)
    }

    /// The browser of one room.
    pub(crate) fn browser(
        data_dir: PathBuf,
        room: u64,
        launcher: Arc<dyn Launcher>,
        places: Arc<Places>,
        enabled: bool,
        closing: bool,
    ) -> Self {
        let dir = profile::browsers_dir(&data_dir).join(room.to_string());
        let kind = Kind::Browser(places);
        Self::with(data_dir, dir, kind, launcher, enabled, closing)
    }

    fn with(
        data_dir: PathBuf,
        dir: PathBuf,
        kind: Kind,
        launcher: Arc<dyn Launcher>,
        enabled: bool,
        closing: bool,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                data_dir,
                dir,
                kind,
                launcher,
                state: Mutex::new(State {
                    enabled,
                    closing,
                    cdp: None,
                    ids: 0,
                    slots: Default::default(),
                    clients: HashMap::new(),
                }),
                switch: Mutex::new(()),
                browser: tokio::sync::Mutex::new(None),
            }),
        }
    }

    pub fn enabled(&self) -> bool {
        self.shared.lock().enabled
    }

    pub fn installed(&self) -> bool {
        self.shared.launcher.installed()
    }

    /// Runs the browser, so call it off the async threads.
    pub fn version(&self) -> Option<String> {
        self.shared.launcher.version()
    }

    /// The rooms holding devices now.
    pub fn rooms(&self) -> Vec<RoomDevices> {
        rooms(&self.shared.lock())
    }

    /// Saves the switch. Turning it off closes every device. Writes to disk,
    /// so call it off the async threads, inside the runtime.
    pub fn set_enabled(&self, enabled: bool) -> Result<(), DeviceError> {
        if enabled && !self.installed() {
            return Err(DeviceError::NotInstalled);
        }
        let _switch = self.shared.switch.lock().unwrap_or_else(|p| p.into_inner());
        profile::save_enabled(&self.shared.data_dir, profile::SIMULATOR_SETTINGS, enabled)?;
        self.apply_enabled(enabled);
        Ok(())
    }

    pub(crate) fn apply_enabled(&self, enabled: bool) {
        // A device reserved while the file was written is removed here.
        let (removed, contexts) = {
            let mut state = self.shared.lock();
            state.enabled = enabled;
            state.changed();
            if enabled {
                (false, Vec::new())
            } else {
                state.remove_where(|_| true)
            }
        };
        if removed {
            tokio::spawn(self.shared.clone().tidy(contexts));
        }
    }

    /// Closes the devices of a room that was closed or removed. Does not
    /// wait for Chrome.
    pub fn close_room(&self, room: u64) {
        let (removed, contexts) = self.shared.lock().remove_where(|s| s.room == room);
        if removed {
            tokio::spawn(self.shared.clone().tidy(contexts));
        }
    }

    /// Closes everything and stops Chrome, for the server's exit.
    pub async fn shutdown(&self) {
        {
            let mut state = self.shared.lock();
            state.closing = true;
            state.remove_where(|_| true);
        }
        let mut browser = self.shared.browser.lock().await;
        self.shared.stop(&mut browser).await;
    }

    /// A client of one room's devices. It watches none until it says so.
    pub fn attach(&self, room: u64) -> Viewer {
        let wake = Arc::new(Notify::new());
        let mut state = self.shared.lock();
        let id = state.next_id();
        state.clients.insert(
            id,
            Client {
                room,
                watch: None,
                dirty: true,
                queue: VecDeque::new(),
                next: Default::default(),
                busy: Default::default(),
                size: None,
                copying: 0,
                held: Vec::new(),
                wake: wake.clone(),
            },
        );
        Viewer {
            shared: self.shared.clone(),
            id,
            room,
            wake,
        }
    }
}

/// One connected client. Dropping it detaches it.
pub struct Viewer {
    shared: Arc<Shared>,
    id: u64,
    room: u64,
    wake: Arc<Notify>,
}

/// A place reserved for a device that is being opened; freed if dropped.
pub struct Ticket {
    shared: Arc<Shared>,
    viewer: u64,
    uid: u64,
    done: bool,
}

impl Viewer {
    /// The next thing to send; `None` once detached. One consumer only.
    pub async fn next(&self) -> Option<Outgoing> {
        loop {
            {
                let mut state = self.shared.lock();
                let client = state.clients.get_mut(&self.id)?;
                if std::mem::take(&mut client.dirty) {
                    return Some(Outgoing::Text(self.shared.state_message(&state, self.room)));
                }
                if let Some(message) = client.queue.pop_front() {
                    return Some(Outgoing::Text(message));
                }
                for index in 0..LIMIT {
                    if !client.busy[index]
                        && let Some(frame) = client.next[index].take()
                    {
                        client.busy[index] = true;
                        return Some(Outgoing::Frame(frame));
                    }
                }
            }
            self.wake.notified().await;
        }
    }

    pub fn error(&self, message: impl Into<String>) {
        self.say(&json!({"t": "error", "message": message.into()}));
    }

    fn say(&self, message: &Value) {
        if let Some(client) = self.shared.lock().clients.get_mut(&self.id) {
            client.say(message);
        }
    }

    /// Takes one of the instance's places for a device of this room. The
    /// caller checks the room again before [`Ticket::open`], so a room
    /// closed meanwhile takes the place away.
    pub fn reserve(&self, room_name: &str) -> Result<Ticket, DeviceError> {
        let installed = self.shared.launcher.installed();
        let mut state = self.shared.lock();
        if !state.enabled || state.closing {
            return Err(match self.shared.kind {
                Kind::Simulator => DeviceError::Disabled,
                Kind::Browser(_) => DeviceError::BrowserDisabled,
            });
        }
        if !installed {
            return Err(DeviceError::NotInstalled);
        }
        if self.shared.browser_kind() && state.slots.iter().any(Option::is_some) {
            return Err(DeviceError::Invalid(
                "This room's browser is already open.".into(),
            ));
        }
        let index = state
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(DeviceError::Limit(LIMIT))?;
        let place = match &self.shared.kind {
            Kind::Browser(places) => Some(places.take(self.room, room_name)?),
            Kind::Simulator => None,
        };
        let uid = state.next_id();
        state.slots[index] = Some(Slot {
            uid,
            room: self.room,
            room_name: room_name.to_owned(),
            ready: false,
            context: None,
            commands: None,
            view: None,
            sessions: Vec::new(),
            last_frame: None,
            watched: false,
            holders: HashSet::new(),
            sized_by: None,
            dialog: None,
            _place: place,
        });
        state.changed();
        Ok(Ticket {
            shared: self.shared.clone(),
            viewer: self.id,
            uid,
            done: false,
        })
    }

    /// Stops this client; lent sizes are given back.
    pub fn detach(&self) {
        let mut state = self.shared.lock();
        if let Some(client) = state.clients.remove(&self.id) {
            client.wake.notify_one();
            state.release_lent(self.id);
            state.update_watched();
        }
    }

    fn watch(&self, id: Option<u8>) {
        let mut state = self.shared.lock();
        let index = id.map(usize::from).filter(|&i| {
            state
                .slots
                .get(i)
                .and_then(Option::as_ref)
                .is_some_and(|s| s.room == self.room && s.ready)
        });
        let (frame, dialog) = index
            .and_then(|i| state.slots[i].as_ref())
            .map(|s| {
                (
                    s.last_frame.clone(),
                    s.dialog.as_ref().map(|d| d.message.clone()),
                )
            })
            .unwrap_or_default();
        let Some(client) = state.clients.get_mut(&self.id) else {
            return;
        };
        if client.watch != index {
            client.watch = index;
            client.next = Default::default();
            if let Some(i) = index {
                // A frame sent before it stopped watching may never be
                // acknowledged.
                client.busy[i] = false;
                client.next[i] = frame;
            }
            if let Some(dialog) = dialog {
                client.say(&dialog);
            }
            client.wake.notify_one();
        }
        if id.is_none() {
            state.release_lent(self.id);
        }
        state.update_watched();
    }

    /// Acts on a client message. `open` and `auth` belong to the caller.
    /// Messages about devices this room does not have are ignored.
    pub fn handle(&self, message: ClientMessage) {
        use ClientMessage as M;
        let id = match &message {
            M::Auth { .. } | M::Open { .. } => return,
            M::Watch { id } => return self.watch(*id),
            M::Ack { id } => {
                let mut state = self.shared.lock();
                if let Some(client) = state.clients.get_mut(&self.id)
                    && let Some(busy) = client.busy.get_mut(usize::from(*id))
                {
                    *busy = false;
                    client.wake.notify_one();
                }
                return;
            }
            M::Close { id }
            | M::Go { id, .. }
            | M::Reload { id }
            | M::Back { id }
            | M::Clear { id }
            | M::Profile { id, .. }
            | M::Touch { id, .. }
            | M::Wheel { id, .. }
            | M::Text { id, .. }
            | M::Key { id, .. }
            | M::Hit { id, .. }
            | M::Dialog { id, .. }
            | M::Size { id, .. }
            | M::Mouse { id, .. }
            | M::Stroke { id, .. }
            | M::Forward { id }
            | M::Copy { id } => usize::from(*id),
        };
        let browser = self.shared.browser_kind();
        // A browser has no phone to choose, and a phone no mouse.
        let foreign = match message {
            M::Profile { .. } => browser,
            M::Size { .. }
            | M::Mouse { .. }
            | M::Stroke { .. }
            | M::Forward { .. }
            | M::Copy { .. } => !browser,
            _ => false,
        };
        if foreign {
            return;
        }

        let mut state = self.shared.lock();
        let Some(slot) = state
            .slots
            .get_mut(id)
            .and_then(Option::as_mut)
            .filter(|s| s.room == self.room && s.ready)
        else {
            return;
        };
        if matches!(message, M::Close { .. }) {
            let context = state.remove(id);
            drop(state);
            tokio::spawn(self.shared.clone().tidy(context.into_iter().collect()));
            return;
        }
        if let M::Profile {
            profile,
            standalone,
            reveal,
            custom,
            ..
        } = message
        {
            let profile = ProfileId::parse(&profile);
            let custom = custom.map(Custom::from);
            if profile == Some(ProfileId::Screen) {
                if custom.is_none() {
                    drop(state);
                    return self.error("This screen needs its size.");
                }
                slot.holders.insert(self.id);
            } else {
                slot.holders.remove(&self.id);
            }
            if let Some(commands) = &slot.commands {
                let _ = commands.send(Command::Profile {
                    profile,
                    standalone,
                    reveal,
                    custom,
                });
            }
            return;
        }
        // In the device's task: it may close the page on top.
        if matches!(message, M::Back { .. } | M::Forward { .. }) {
            if let Some(commands) = &slot.commands {
                let _ = commands.send(match message {
                    M::Back { .. } => Command::Back,
                    _ => Command::Forward,
                });
            }
            return;
        }
        if let M::Size {
            w, h, dpr, reveal, ..
        } = message
        {
            let size = Size::clamped(w, h, dpr);
            slot.sized_by = Some(self.id);
            if let Some(commands) = &slot.commands {
                let _ = commands.send(Command::Size { size, reveal });
            }
            if let Some(client) = state.clients.get_mut(&self.id) {
                client.size = Some(size);
            }
            return;
        }
        let Some(session) = slot.sessions.last().cloned() else {
            return;
        };
        let url = slot
            .view
            .as_ref()
            .map(|v| v.url.clone())
            .unwrap_or_default();
        let dialog = match &message {
            M::Dialog { .. } => slot.dialog.take(),
            _ => None,
        };
        if dialog.is_some() {
            state.tell_watching(id, &json!({"t": "dialog_closed", "id": id}));
        }
        let Some(cdp) = state.cdp.clone() else {
            return;
        };
        drop(state);
        if let Err(e) = self.input(&cdp, &session, url, dialog, message) {
            self.error(e.to_string());
        }
    }

    /// Messages for the top page. Nothing here waits for Chrome.
    fn input(
        &self,
        cdp: &Cdp,
        session: &str,
        url: String,
        dialog: Option<Dialog>,
        message: ClientMessage,
    ) -> Result<(), DeviceError> {
        use ClientMessage as M;
        let invalid = |m: &str| DeviceError::Invalid(m.to_owned());
        let at = |n: f64| n.clamp(-10_000.0, 10_000.0);
        let send = |method: &str, params: Value| cdp.send(method, params, Some(session));
        match message {
            M::Go { url, .. } => navigate(&self.shared, self.id, cdp, session, address(&url)?),
            M::Reload { .. } => send("Page.reload", json!({})),
            M::Clear { id } => self.clear(cdp, session, url, id),
            M::Touch { kind, points, .. } => {
                if !["touchStart", "touchMove", "touchEnd", "touchCancel"].contains(&kind.as_str())
                    || points.len() > 10
                {
                    return Err(invalid("invalid touch"));
                }
                let points: Vec<Value> = points
                    .iter()
                    .map(|p: &TouchPoint| {
                        json!({"x": at(p.x), "y": at(p.y), "id": p.id.clamp(-1e9, 1e9).round()})
                    })
                    .collect();
                send(
                    "Input.dispatchTouchEvent",
                    json!({"type": kind, "touchPoints": points}),
                );
            }
            M::Wheel {
                x, y, dx, dy, mods, ..
            } => {
                let mut event = json!({"type": "mouseWheel", "x": at(x), "y": at(y),
                    "deltaX": at(dx), "deltaY": at(dy)});
                if self.shared.browser_kind() {
                    event["modifiers"] = (mods & MODS).into();
                }
                send("Input.dispatchMouseEvent", event);
            }
            M::Mouse {
                kind,
                x,
                y,
                button,
                buttons,
                clicks,
                mods,
                ..
            } => {
                let kind = match kind.as_str() {
                    "move" => "mouseMoved",
                    "down" => "mousePressed",
                    "up" => "mouseReleased",
                    _ => return Err(invalid("invalid mouse event")),
                };
                if !["none", "left", "middle", "right"].contains(&button.as_str()) {
                    return Err(invalid("invalid mouse button"));
                }
                send(
                    "Input.dispatchMouseEvent",
                    json!({"type": kind, "x": at(x), "y": at(y), "button": button,
                           "buttons": buttons & 7, "clickCount": clicks.min(3),
                           "modifiers": mods & MODS}),
                );
            }
            M::Stroke {
                down,
                key,
                code,
                vk,
                mods,
                repeat,
                location,
                text,
                ..
            } => {
                let text = text.unwrap_or_default();
                if key.len() > MAX_KEY_BYTES
                    || code.len() > MAX_KEY_BYTES
                    || text.len() > MAX_KEY_TEXT_BYTES
                {
                    return Err(invalid("invalid key"));
                }
                let mods = mods & MODS;
                let location = location.min(3);
                let text = match key.as_str() {
                    "Enter" if mods & (ALT | CTRL | META) == 0 => "\r",
                    "Enter" => "",
                    _ => &text,
                };
                let kind = match (down, text.is_empty()) {
                    (false, _) => "keyUp",
                    (true, false) => "keyDown",
                    (true, true) => "rawKeyDown",
                };
                let mut event = json!({"type": kind, "key": key, "code": code,
                    "windowsVirtualKeyCode": vk.min(255), "modifiers": mods,
                    "autoRepeat": repeat, "location": location, "isKeypad": location == 3});
                if down && !text.is_empty() {
                    event["text"] = text.into();
                }
                if down && let Some(command) = editing(&key, mods) {
                    event["commands"] = json!([command]);
                }
                self.type_in(cdp, session, "Input.dispatchKeyEvent", event);
            }
            M::Copy { .. } => self.copy(cdp, session),
            M::Text { text, .. } => {
                if text.len() > MAX_TEXT_BYTES {
                    return Err(invalid("The text is too long."));
                }
                self.type_in(cdp, session, "Input.insertText", json!({"text": text}));
            }
            M::Key { key, .. } => {
                let code = match key.as_str() {
                    "Backspace" => 8,
                    "Tab" => 9,
                    "Enter" => 13,
                    "Escape" => 27,
                    "End" => 35,
                    "Home" => 36,
                    "ArrowLeft" => 37,
                    "ArrowUp" => 38,
                    "ArrowRight" => 39,
                    "ArrowDown" => 40,
                    "Delete" => 46,
                    _ => return Ok(()),
                };
                let mut event = json!({"key": key, "code": key, "windowsVirtualKeyCode": code,
                    "type": "rawKeyDown"});
                if code == 13 {
                    event["type"] = "keyDown".into();
                    event["text"] = "\r".into();
                }
                send("Input.dispatchKeyEvent", event);
                send(
                    "Input.dispatchKeyEvent",
                    json!({"type": "keyUp", "key": key, "code": key, "windowsVirtualKeyCode": code}),
                );
            }
            M::Hit { n, x, y, .. } => self.hit(cdp, session, n, at(x), at(y)),
            M::Dialog { accept, value, .. } => {
                let Some(dialog) = dialog else { return Ok(()) };
                let mut params = json!({"accept": accept});
                if let Some(value) = value {
                    if value.len() > MAX_TEXT_BYTES {
                        return Err(invalid("The text is too long."));
                    }
                    params["promptText"] = value.into();
                }
                cdp.send("Page.handleJavaScriptDialog", params, Some(&dialog.session));
            }
            _ => {}
        }
        Ok(())
    }

    /// Cached files, service workers and their offline storage. Cookies and
    /// local storage stay, so sign-ins do too.
    fn clear(&self, cdp: &Cdp, session: &str, url: String, device: u8) {
        let (cdp, session) = (cdp.clone(), session.to_owned());
        let (shared, viewer) = (self.shared.clone(), self.id);
        tokio::spawn(async move {
            let done = async {
                cdp.call("Network.clearBrowserCache", json!({}), Some(&session))
                    .await?;
                if let Ok(url) = url::Url::parse(&url)
                    && url.origin().is_tuple()
                {
                    cdp.call(
                        "Storage.clearDataForOrigin",
                        json!({"origin": url.origin().ascii_serialization(),
                               "storageTypes": "service_workers,cache_storage"}),
                        Some(&session),
                    )
                    .await?;
                }
                cdp.send("Page.reload", json!({"ignoreCache": true}), Some(&session));
                Ok::<_, DeviceError>(())
            }
            .await;
            let message = match done {
                Ok(()) => json!({"t": "cleared", "id": device}),
                Err(e) => json!({"t": "error", "message": e.to_string()}),
            };
            if let Some(client) = shared.lock().clients.get_mut(&viewer) {
                client.say(&message);
            }
        });
    }

    /// Keyboard input, after the selection a client asked for is read.
    fn type_in(&self, cdp: &Cdp, session: &str, method: &'static str, params: Value) {
        if let Some(client) = self.shared.lock().clients.get_mut(&self.id)
            && client.copying > 0
        {
            if client.held.len() < QUEUE {
                client.held.push(Input {
                    method,
                    params,
                    session: session.to_owned(),
                });
            }
            return;
        }
        cdp.send(method, params, Some(session));
    }

    /// Sends the page's selection to the client that asked. Its later keys
    /// wait for that, so a cut still finds its text.
    fn copy(&self, cdp: &Cdp, session: &str) {
        if let Some(client) = self.shared.lock().clients.get_mut(&self.id) {
            client.copying += 1;
        }
        let pending = cdp.request(
            "Runtime.evaluate",
            json!({"expression": COPY_SCRIPT, "returnByValue": true}),
            Some(session),
        );
        let (shared, viewer, cdp) = (self.shared.clone(), self.id, cdp.clone());
        tokio::spawn(async move {
            let message = match pending.within(HIT).await {
                Ok(r) => {
                    let mut text = r["result"]["value"].as_str().unwrap_or_default();
                    if text.len() > MAX_COPY_BYTES {
                        let mut end = MAX_COPY_BYTES;
                        while !text.is_char_boundary(end) {
                            end -= 1;
                        }
                        text = &text[..end];
                    }
                    json!({"t": "copied", "text": text})
                }
                Err(e) => json!({"t": "error", "message": e.to_string()}),
            };
            if let Some(client) = shared.lock().clients.get_mut(&viewer) {
                client.say(&message);
                client.copying = client.copying.saturating_sub(1);
                if client.copying == 0 {
                    // Under the lock, so that no new key gets in between.
                    for input in client.held.drain(..) {
                        cdp.send(input.method, input.params, Some(&input.session));
                    }
                }
            }
        });
    }

    fn hit(&self, cdp: &Cdp, session: &str, n: u64, x: f64, y: f64) {
        let pending = cdp.request(
            "Runtime.evaluate",
            json!({"expression": format!("{}({x}, {y})", HIT_SCRIPT.trim_end()),
                   "returnByValue": true}),
            Some(session),
        );
        let (shared, viewer) = (self.shared.clone(), self.id);
        tokio::spawn(async move {
            let Ok(r) = pending.within(HIT).await else {
                return;
            };
            let text = r["result"]["value"].as_bool().unwrap_or(false);
            if let Some(client) = shared.lock().clients.get_mut(&viewer) {
                client.say(&json!({"t": "hit", "n": n, "text": text}));
            }
        });
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.detach();
    }
}

impl Ticket {
    /// Opens the device and then goes to `url`; the reserving client is told
    /// its id.
    pub async fn open(mut self, profile: &str, url: &str) -> Result<u8, DeviceError> {
        let profile = if self.shared.browser_kind() {
            ProfileId::Desktop
        } else {
            ProfileId::parse(profile)
                .filter(|p| *p != ProfileId::Screen)
                .unwrap_or(ProfileId::Iphone)
        };
        let url = match url.trim() {
            "" => None,
            url => Some(address(url)?),
        };
        let uid = self.uid;
        let shared = self.shared.clone();
        let (ready, done) = oneshot::channel();
        {
            let mut browser = shared.browser.lock().await;
            if shared.lock().index(uid).is_none() {
                return Err(DeviceError::Invalid("The device was closed.".into()));
            }
            let cdp = shared.start(&mut browser).await?;
            let created = cdp
                .call("Target.createBrowserContext", json!({}), None)
                .await?;
            let context = created["browserContextId"]
                .as_str()
                .ok_or_else(|| DeviceError::Chrome("no browser context".into()))?
                .to_owned();
            // From here on, dropping the ticket disposes of the context.
            let kept = match shared.lock().slot(uid) {
                Some(slot) => {
                    slot.context = Some(context.clone());
                    true
                }
                None => false,
            };
            if !kept {
                cdp.send(
                    "Target.disposeBrowserContext",
                    json!({"browserContextId": context}),
                    None,
                );
                return Err(DeviceError::Invalid("The device was closed.".into()));
            }
            cdp.call(
                "Browser.setDownloadBehavior",
                json!({"behavior": "deny", "browserContextId": context}),
                None,
            )
            .await?;
            let target = cdp
                .call(
                    "Target.createTarget",
                    json!({"url": "about:blank", "browserContextId": context, "newWindow": true}),
                    None,
                )
                .await?["targetId"]
                .as_str()
                .ok_or_else(|| DeviceError::Chrome("no page".into()))?
                .to_owned();
            let (commands, received) = mpsc::unbounded_channel();
            let device = Device::new(shared.clone(), cdp, uid, profile, commands.downgrade());
            if let Some(slot) = shared.lock().slot(uid) {
                slot.commands = Some(commands);
                tokio::spawn(device.run(target, received, ready));
            }
        }
        done.await
            .map_err(|_| DeviceError::Invalid("The device was closed.".into()))??;

        let (index, cdp, session) = {
            let mut state = shared.lock();
            let index = state
                .index(uid)
                .ok_or_else(|| DeviceError::Invalid("The device was closed.".into()))?;
            let cdp = state.cdp.clone().ok_or(DeviceError::Stopped)?;
            let mut session = None;
            if let Some(slot) = state.slots[index].as_mut() {
                slot.ready = true;
                session = slot.sessions.last().cloned();
            }
            state.changed();
            if let Some(client) = state.clients.get_mut(&self.viewer) {
                client.say(&json!({"t": "opened", "id": index}));
            }
            (index, cdp, session)
        };
        self.done = true;
        if let (Some(url), Some(session)) = (url, session) {
            navigate(&shared, self.viewer, &cdp, &session, url);
        }
        Ok(index as u8)
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let context = {
            let mut state = self.shared.lock();
            let Some(index) = state.index(self.uid) else {
                drop(state);
                tokio::spawn(self.shared.clone().tidy(Vec::new()));
                return;
            };
            state.remove(index)
        };
        tokio::spawn(self.shared.clone().tidy(context.into_iter().collect()));
    }
}
