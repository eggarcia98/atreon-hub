//! The room browser: one desktop Chrome per room, each with a profile of its
//! own, and a limit on how many rooms have one open.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::task::JoinSet;

use crate::chrome::Launcher;
use crate::manager::{Manager, RoomDevices, Viewer};
use crate::{DeviceError, profile};

/// Rooms with a browser open at once, in the whole instance.
pub const BROWSER_LIMIT: usize = 3;

/// The rooms with a browser open, by ID, with their names.
#[derive(Default)]
pub(crate) struct Places(Mutex<BTreeMap<u64, String>>);

impl Places {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<u64, String>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// One of the places, for `room`, until it is dropped.
    pub(crate) fn take(self: &Arc<Self>, room: u64, name: &str) -> Result<Place, DeviceError> {
        let mut taken = self.lock();
        if taken.len() >= BROWSER_LIMIT {
            let names: Vec<&str> = taken.values().map(String::as_str).collect();
            return Err(DeviceError::BrowserLimit {
                limit: BROWSER_LIMIT,
                rooms: names.join(", "),
            });
        }
        taken.insert(room, name.to_owned());
        Ok(Place {
            places: self.clone(),
            room,
        })
    }
}

/// A room's place among the open browsers.
pub(crate) struct Place {
    places: Arc<Places>,
    room: u64,
}

impl Drop for Place {
    fn drop(&mut self) {
        self.places.lock().remove(&self.room);
    }
}

struct Rooms {
    enabled: bool,
    closing: bool,
    /// Kept until the server stops: replacing one while a client or a stop
    /// still holds it could run two Chromes on one profile.
    managers: HashMap<u64, Manager>,
}

/// The instance's room browsers.
pub struct Browsers {
    data_dir: PathBuf,
    launcher: Arc<dyn Launcher>,
    places: Arc<Places>,
    rooms: Mutex<Rooms>,
    /// Held while the switch is saved and applied, so that the file and
    /// `enabled` agree.
    switch: Mutex<()>,
}

impl Browsers {
    /// The browsers of the instance whose data is in `data_dir`. Removes the
    /// profiles a previous process left.
    pub fn new(data_dir: PathBuf, launcher: Arc<dyn Launcher>) -> Self {
        let enabled =
            profile::load_enabled(&data_dir, profile::BROWSER_SETTINGS).unwrap_or_else(|e| {
                eprintln!("room browser: off, its setting could not be read: {e}");
                false
            });
        if let Err(e) = profile::wipe(&profile::browsers_dir(&data_dir)) {
            eprintln!("room browser: {e}");
        }
        Self {
            data_dir,
            launcher,
            places: Arc::default(),
            rooms: Mutex::new(Rooms {
                enabled,
                closing: false,
                managers: HashMap::new(),
            }),
            switch: Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Rooms> {
        self.rooms.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn enabled(&self) -> bool {
        self.lock().enabled
    }

    pub fn installed(&self) -> bool {
        self.launcher.installed()
    }

    /// Runs the browser, so call it off the async threads.
    pub fn version(&self) -> Option<String> {
        self.launcher.version()
    }

    /// The rooms with a browser open now.
    pub fn rooms(&self) -> Vec<RoomDevices> {
        self.places
            .lock()
            .iter()
            .map(|(id, name)| RoomDevices {
                id: *id,
                name: name.clone(),
                devices: 1,
            })
            .collect()
    }

    /// Saves the switch. Turning it off closes every browser. Writes to disk,
    /// so call it off the async threads, inside the runtime.
    pub fn set_enabled(&self, enabled: bool) -> Result<(), DeviceError> {
        if enabled && !self.installed() {
            return Err(DeviceError::NotInstalled);
        }
        let _switch = self.switch.lock().unwrap_or_else(|p| p.into_inner());
        profile::save_enabled(&self.data_dir, profile::BROWSER_SETTINGS, enabled)?;
        let mut rooms = self.lock();
        rooms.enabled = enabled;
        for manager in rooms.managers.values() {
            manager.apply_enabled(enabled);
        }
        Ok(())
    }

    /// A client of one room's browser. It watches nothing until it says so.
    pub fn attach(&self, room: u64) -> Viewer {
        let mut rooms = self.lock();
        let (enabled, closing) = (rooms.enabled, rooms.closing);
        rooms
            .managers
            .entry(room)
            .or_insert_with(|| {
                Manager::browser(
                    self.data_dir.clone(),
                    room,
                    self.launcher.clone(),
                    self.places.clone(),
                    enabled,
                    closing,
                )
            })
            .attach(room)
    }

    /// Closes the browser of a room that was closed or removed. Does not
    /// wait for Chrome.
    pub fn close_room(&self, room: u64) {
        if let Some(manager) = self.lock().managers.get(&room) {
            manager.close_room(room);
        }
    }

    /// Stops every Chrome at once, for the server's exit.
    pub async fn shutdown(&self) {
        let managers: Vec<Manager> = {
            let mut rooms = self.lock();
            rooms.closing = true;
            rooms.managers.values().cloned().collect()
        };
        let mut stopping = JoinSet::new();
        for manager in managers {
            stopping.spawn(async move { manager.shutdown().await });
        }
        while stopping.join_next().await.is_some() {}
    }
}
