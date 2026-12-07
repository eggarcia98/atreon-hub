//! Atreon desktop: a window per instance around the web UI that instance
//! serves.
//!
//! The launcher window keeps connection profiles (name, SSH host, the
//! instance's port on the server and a local port). Connecting starts
//! `ssh -N -L 127.0.0.1:<local>:127.0.0.1:<remote> <host>` with the user's own
//! SSH configuration and agent, waits for the local port to open, and opens
//! the instance's UI at `http://127.0.0.1:<local>/`. Closing that window, or
//! quitting, ends its tunnel. The app never stores keys, passwords or
//! instance tokens: the token lives in the UI's own storage for that origin,
//! as in a browser. See `docs/DESKTOP_APP.md`.

use std::collections::HashMap;
use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Manager, RunEvent, State, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

/// How long SSH may take to sign in and open the local port.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    name: String,
    /// A host as `ssh` takes it: an alias from `~/.ssh/config` or `user@host`.
    ssh_host: String,
    /// The instance's port on the server (7400 for production by default).
    remote_port: u16,
    /// The port on this computer the tunnel listens on.
    local_port: u16,
}

impl Profile {
    fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.chars().count() > 60 {
            return Err("Give the profile a name of up to 60 characters.".into());
        }
        let host = self.ssh_host.trim();
        // A leading dash would be read by ssh as an option.
        if host.is_empty()
            || host.starts_with('-')
            || host.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(format!(
                "\"{}\" is not an SSH host: use an alias from ~/.ssh/config or user@host.",
                self.ssh_host
            ));
        }
        if self.remote_port == 0 {
            return Err("The server port must be between 1 and 65535.".into());
        }
        if self.local_port < 1024 {
            return Err("The local port must be between 1024 and 65535.".into());
        }
        Ok(())
    }

    /// One window, and one tunnel, per local port.
    fn label(&self) -> String {
        format!("instance-{}", self.local_port)
    }
}

/// Open tunnels, by window label.
#[derive(Default)]
struct Tunnels(Mutex<HashMap<String, Child>>);

impl Tunnels {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Child>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn end(&self, label: &str) {
        if let Some(mut child) = self.lock().remove(label) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn end_all(&self) {
        for (_, mut child) in self.lock().drain() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Whether the tunnel of `label` is still running.
    fn alive(&self, label: &str) -> bool {
        let mut tunnels = self.lock();
        match tunnels.get_mut(label).map(|c| c.try_wait()) {
            Some(Ok(None)) => true,
            Some(_) => {
                tunnels.remove(label);
                false
            }
            None => false,
        }
    }
}

/// Only the launcher may use the app's commands. Instance windows show the
/// server's pages, which are data, not authority; Tauri already denies IPC to
/// remote pages, and this check keeps it so if that ever changes.
fn from_launcher(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Only the launcher may do this.".into())
    }
}

fn profiles_file(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|dir| dir.join("profiles.json"))
        .map_err(|e| format!("Cannot find the settings folder: {e}"))
}

fn default_profiles() -> Vec<Profile> {
    vec![Profile {
        name: "prod".into(),
        ssh_host: "atreon-server".into(),
        remote_port: 7400,
        local_port: 17400,
    }]
}

#[tauri::command]
fn list_profiles(app: AppHandle, caller: tauri::WebviewWindow) -> Result<Vec<Profile>, String> {
    from_launcher(&caller)?;
    let path = profiles_file(&app)?;
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| format!("{} is not a profile list: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(default_profiles()),
        Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
    }
}

#[tauri::command]
fn save_profiles(
    app: AppHandle,
    caller: tauri::WebviewWindow,
    profiles: Vec<Profile>,
) -> Result<(), String> {
    from_launcher(&caller)?;
    for p in &profiles {
        p.validate()?;
    }
    for (i, p) in profiles.iter().enumerate() {
        if profiles[..i].iter().any(|q| q.local_port == p.local_port) {
            return Err(format!(
                "Two profiles use local port {}; give each its own.",
                p.local_port
            ));
        }
    }
    let path = profiles_file(&app)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    }
    let json = serde_json::to_vec_pretty(&profiles).map_err(|e| e.to_string())?;
    // Write a sibling file, then rename, so a crash never leaves half a list.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

/// Local ports whose tunnel is open.
#[tauri::command]
fn connected(tunnels: State<'_, Tunnels>) -> Vec<u16> {
    let labels: Vec<String> = tunnels.lock().keys().cloned().collect();
    labels
        .into_iter()
        .filter(|l| tunnels.alive(l))
        .filter_map(|l| l.strip_prefix("instance-")?.parse().ok())
        .collect()
}

#[tauri::command]
async fn connect(
    app: AppHandle,
    caller: tauri::WebviewWindow,
    profile: Profile,
) -> Result<(), String> {
    from_launcher(&caller)?;
    profile.validate()?;
    let label = profile.label();
    let tunnels = app.state::<Tunnels>();
    let window = app.get_webview_window(&label);
    if let Some(window) = &window
        && tunnels.alive(&label)
    {
        let _ = window.unminimize();
        let _ = window.set_focus();
        return Ok(());
    }

    let started = {
        let profile = profile.clone();
        tauri::async_runtime::spawn_blocking(move || open_tunnel(&profile))
            .await
            .map_err(|e| format!("Could not start the tunnel: {e}"))??
    };
    tunnels.lock().insert(label.clone(), started);

    let url: Url = format!("http://127.0.0.1:{}/", profile.local_port)
        .parse()
        .map_err(|e| format!("Bad local address: {e}"))?;
    if let Some(window) = window {
        // The tunnel had dropped: reload the UI over the new one.
        let _ = window.navigate(url);
        let _ = window.set_focus();
        return Ok(());
    }
    let origin_port = profile.local_port;
    let built = WebviewWindowBuilder::new(&app, &label, WebviewUrl::External(url))
        .title(format!("Atreon · {}", profile.name.trim()))
        .inner_size(1360.0, 860.0)
        .min_inner_size(900.0, 560.0)
        // Tauri takes files dropped on a window for itself by default, so
        // the page never sees them. The UI handles drops (uploads in Files),
        // so the page gets them, as in a browser.
        .disable_drag_drop_handler()
        // Only the instance's own pages load in the window; any other link
        // (a pull request, documentation) opens in the default browser.
        .on_navigation(move |url| {
            let local = is_instance_url(url, origin_port);
            if !local {
                open_in_browser(url);
            }
            local
        })
        .on_new_window(|url, _features| {
            open_in_browser(&url);
            NewWindowResponse::Deny
        })
        .build();
    if let Err(e) = built {
        tunnels.end(&label);
        return Err(format!("Could not open the window: {e}"));
    }
    Ok(())
}

fn is_instance_url(url: &Url, port: u16) -> bool {
    url.scheme() == "http" && url.host_str() == Some("127.0.0.1") && url.port() == Some(port)
}

/// Opens an http(s) link with the system's default browser.
fn open_in_browser(url: &Url) {
    if !matches!(url.scheme(), "http" | "https") {
        return;
    }
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = Command::new(opener)
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn port_open(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok()
}

/// `ssh` from the system, found without relying on a login shell's `PATH`
/// (apps started from the Dock or Finder do not get one).
fn ssh_program() -> PathBuf {
    let system = Path::new("/usr/bin/ssh");
    if system.is_file() {
        system.to_path_buf()
    } else {
        PathBuf::from("ssh")
    }
}

fn open_tunnel(p: &Profile) -> Result<Child, String> {
    if port_open(p.local_port) {
        return Err(format!(
            "Local port {} is already in use on this computer. Close what uses it (perhaps a tunnel you opened yourself) or give this profile another local port.",
            p.local_port
        ));
    }
    let forward = format!("127.0.0.1:{}:127.0.0.1:{}", p.local_port, p.remote_port);
    let mut child = Command::new(ssh_program())
        .args([
            "-N",
            "-T",
            // Never ask for a password or passphrase: the app has no
            // terminal. Keys come from the SSH agent or ~/.ssh/config.
            "-o",
            "BatchMode=yes",
            "-o",
            "ExitOnForwardFailure=yes",
            "-o",
            "ServerAliveInterval=30",
            "-o",
            "ServerAliveCountMax=3",
            "-L",
            &forward,
            "--",
            p.ssh_host.trim(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run ssh: {e}"))?;

    let started = Instant::now();
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            let mut stderr = String::new();
            if let Some(mut err) = child.stderr.take() {
                let _ = err.read_to_string(&mut stderr);
            }
            let reason = stderr
                .lines()
                .map(str::trim)
                .rfind(|l| !l.is_empty())
                .unwrap_or("ssh ended without saying why");
            return Err(format!(
                "SSH could not connect to {}: {reason}",
                p.ssh_host.trim()
            ));
        }
        if port_open(p.local_port) {
            break;
        }
        if started.elapsed() > CONNECT_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "SSH to {} did not open the tunnel within {} s.",
                p.ssh_host.trim(),
                CONNECT_TIMEOUT.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    // Keep reading ssh's messages so a full pipe never blocks it.
    if let Some(mut err) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut sink = [0u8; 4096];
            while matches!(err.read(&mut sink), Ok(n) if n > 0) {}
        });
    }
    Ok(child)
}

/// Shows the launcher, creating it again if it was closed (macOS: clicking
/// the Dock icon).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn show_launcher(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Atreon")
        .inner_size(560.0, 620.0)
        .min_inner_size(460.0, 480.0)
        .build();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .manage(Tunnels::default())
        .invoke_handler(tauri::generate_handler![
            list_profiles,
            save_profiles,
            connected,
            connect
        ])
        .on_window_event(|window, event| {
            if let WindowEvent::Destroyed = event {
                window.app_handle().state::<Tunnels>().end(window.label());
            }
        })
        .build(tauri::generate_context!())
        .expect("could not start Atreon");

    app.run(|app, event| match event {
        RunEvent::Exit => app.state::<Tunnels>().end_all(),
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_launcher(app),
        _ => {}
    });
}
