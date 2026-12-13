//! Atreon desktop: a window per instance around the web UI that instance
//! serves.
//!
//! The launcher window keeps connection profiles (name, SSH host, the
//! instance's port on the server and a local port). Connecting starts
//! `ssh -N -L 127.0.0.1:<local>:127.0.0.1:<remote> <host>` with the user's own
//! SSH configuration and agent, waits for the local port to open, and opens
//! the instance's UI at `http://127.0.0.1:<local>/`. Lost tunnels are reopened
//! while the window stays open. Closing that window, or quitting, ends its
//! tunnel. The app never stores keys, passwords or instance tokens: the token
//! lives in the UI's own storage for that origin, as in a browser.
//!
//! An instance window may also forward a port of its server to the same
//! port on this computer (`forward_port`), so a dev server an agent started
//! opens in the local browser. That is the only command instance windows
//! can use; see `docs/desktop-app.md`.

use std::collections::HashMap;
use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Manager, RunEvent, State, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

mod tunnel;
use tunnel::{Connection, Tunnel};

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

/// Connections, including those waiting for a tunnel, by window label.
#[derive(Default)]
struct Tunnels(Mutex<HashMap<String, Arc<Connection>>>);

/// A port of the server forwarded to this computer for an instance window.
struct Forward {
    remote: u16,
    local: u16,
    child: Child,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ForwardDto {
    remote: u16,
    local: u16,
}

/// Each instance window's SSH host and its port forwards, by window label.
#[derive(Default)]
struct Forwards(Mutex<HashMap<String, (String, Vec<Forward>)>>);

impl Forwards {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (String, Vec<Forward>)>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Remembers the SSH host of a window, keeping its forwards.
    fn set_host(&self, label: &str, host: &str) {
        self.lock()
            .entry(label.to_string())
            .or_insert_with(|| (String::new(), Vec::new()))
            .0 = host.to_string();
    }

    /// The window's forwards that are still running.
    fn live(&self, label: &str) -> Vec<ForwardDto> {
        let mut all = self.lock();
        let Some((_, list)) = all.get_mut(label) else {
            return Vec::new();
        };
        list.retain_mut(|f| matches!(f.child.try_wait(), Ok(None)));
        list.iter()
            .map(|f| ForwardDto {
                remote: f.remote,
                local: f.local,
            })
            .collect()
    }

    fn end(&self, label: &str, local: Option<u16>) {
        let ended: Vec<Forward> = {
            let mut all = self.lock();
            match (all.get_mut(label), local) {
                (Some((_, list)), Some(port)) => {
                    let (gone, kept) = std::mem::take(list)
                        .into_iter()
                        .partition(|f| f.local == port);
                    *list = kept;
                    gone
                }
                (Some(_), None) => all.remove(label).map(|(_, l)| l).unwrap_or_default(),
                (None, _) => Vec::new(),
            }
        };
        for mut f in ended {
            let _ = f.child.kill();
            let _ = f.child.wait();
        }
    }

    fn end_all(&self) {
        let labels: Vec<String> = self.lock().keys().cloned().collect();
        for label in labels {
            self.end(&label, None);
        }
    }
}

impl Tunnels {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Connection>>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn end(&self, label: &str) {
        if let Some(connection) = self.lock().remove(label) {
            connection.close();
        }
    }

    fn end_all(&self) {
        for (_, connection) in self.lock().drain() {
            connection.close();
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
/// Instance windows may only manage their own port forwards. The window is
/// named after its profile, so it can only reach its own server.
fn from_instance(window: &tauri::WebviewWindow) -> Result<String, String> {
    let label = window.label();
    if label.starts_with("instance-") {
        Ok(label.to_string())
    } else {
        Err("Only an instance window may do this.".into())
    }
}

/// Forwards `127.0.0.1:<local>` on this computer to `localhost:<port>` on
/// the window's server; `local` defaults to the same port. `localhost` on
/// the server reaches services listening on IPv4 or IPv6 loopback.
#[tauri::command]
async fn forward_port(
    app: AppHandle,
    caller: tauri::WebviewWindow,
    port: u16,
    local: Option<u16>,
) -> Result<ForwardDto, String> {
    let label = from_instance(&caller)?;
    let local = local.unwrap_or(port);
    if port < 1024 || local < 1024 {
        return Err("Only ports from 1024 to 65535 can be forwarded.".into());
    }
    let forwards = app.state::<Forwards>();
    if forwards.live(&label).iter().any(|f| f.local == local) {
        return Err(format!("Port {local} is already forwarded."));
    }
    let host = forwards
        .lock()
        .get(&label)
        .map(|(h, _)| h.clone())
        .filter(|h| !h.is_empty())
        .ok_or("This window has no SSH connection. Connect it again from the launcher.")?;
    let target = format!("127.0.0.1:{local}:localhost:{port}");
    let child = tauri::async_runtime::spawn_blocking(move || {
        start_ssh(&host, &target, local, Duration::from_secs(15), None)
    })
    .await
    .map_err(|e| format!("Could not start the forward: {e}"))??;
    let mut all = forwards.lock();
    match all.get_mut(&label) {
        Some((_, list)) => list.push(Forward {
            remote: port,
            local,
            child,
        }),
        // The window closed meanwhile.
        None => {
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
            return Err("The window was closed.".into());
        }
    }
    Ok(ForwardDto {
        remote: port,
        local,
    })
}

#[tauri::command]
fn list_forwards(
    caller: tauri::WebviewWindow,
    forwards: State<'_, Forwards>,
) -> Result<Vec<ForwardDto>, String> {
    let label = from_instance(&caller)?;
    Ok(forwards.live(&label))
}

#[tauri::command]
fn close_forward(
    caller: tauri::WebviewWindow,
    forwards: State<'_, Forwards>,
    local: u16,
) -> Result<(), String> {
    let label = from_instance(&caller)?;
    forwards.end(&label, Some(local));
    Ok(())
}

#[tauri::command]
fn connected(tunnels: State<'_, Tunnels>) -> HashMap<u16, bool> {
    tunnels
        .lock()
        .iter()
        .filter_map(|(label, connection)| {
            let port = label.strip_prefix("instance-")?.parse().ok()?;
            Some((port, matches!(*connection.state(), Tunnel::Running(_))))
        })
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
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.unminimize();
        let _ = window.set_focus();
        return Ok(());
    }

    let connection = Arc::new(Connection::default());
    {
        let mut all = tunnels.lock();
        if all.contains_key(&label) {
            return Err("This connection is already opening.".into());
        }
        all.insert(label.clone(), Arc::clone(&connection));
    }
    let started = {
        let profile = profile.clone();
        let connection = Arc::clone(&connection);
        tauri::async_runtime::spawn_blocking(move || {
            connection.open(|| open_tunnel(&profile, &connection))
        })
        .await
        .map_err(|e| format!("Could not start the tunnel: {e}"))
        .and_then(|result| result)
    };
    if let Err(error) = started {
        tunnels.end(&label);
        return Err(error);
    }

    // A fresh query on every connect makes the webview fetch the page from
    // the server instead of its cache, so an upgraded instance shows its new
    // UI at once (the UI then follows later upgrades by itself).
    let launch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let url = Url::parse(&format!(
        "http://127.0.0.1:{}/?launch={launch}",
        profile.local_port
    ))
    .expect("a loopback URL with a u16 port is valid");
    app.state::<Forwards>()
        .set_host(&label, profile.ssh_host.trim());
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
        app.state::<Forwards>().end(&label, None);
        tunnels.end(&label);
        return Err(format!("Could not open the window: {e}"));
    }
    std::thread::spawn(move || {
        connection.supervise(Duration::from_secs(1), Duration::from_secs(5), || {
            open_tunnel(&profile, &connection)
        });
    });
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

fn open_tunnel(p: &Profile, connection: &Connection) -> Result<Child, String> {
    if port_open(p.local_port) {
        return Err(format!(
            "Local port {} is already in use on this computer. Close what uses it (perhaps a tunnel you opened yourself) or give this profile another local port.",
            p.local_port
        ));
    }
    let forward = format!("127.0.0.1:{}:127.0.0.1:{}", p.local_port, p.remote_port);
    start_ssh(
        p.ssh_host.trim(),
        &forward,
        p.local_port,
        CONNECT_TIMEOUT,
        Some(connection),
    )
}

/// Runs `ssh -N -L <forward> <host>` and waits for `local` to open.
fn start_ssh(
    host: &str,
    forward: &str,
    local: u16,
    timeout: Duration,
    connection: Option<&Connection>,
) -> Result<Child, String> {
    if port_open(local) {
        return Err(format!(
            "Port {local} is already in use on this computer. Close what uses it, or forward to another local port."
        ));
    }
    let mut command = Command::new(ssh_program());
    let keepalive = if connection.is_some() {
        // The managed tunnel needs its own SSH transport and keepalives.
        command.args(["-S", "none"]);
        "ServerAliveInterval=10"
    } else {
        "ServerAliveInterval=30"
    };
    let mut child = command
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
            keepalive,
            "-o",
            "ServerAliveCountMax=3",
            "-L",
            forward,
            "--",
            host,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run ssh: {e}"))?;

    let started = Instant::now();
    loop {
        if connection.is_some_and(Connection::closed) {
            tunnel::stop(&mut child);
            return Err("The connection was closed.".into());
        }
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
            return Err(format!("SSH could not connect to {host}: {reason}"));
        }
        if port_open(local) {
            break;
        }
        if started.elapsed() > timeout {
            tunnel::stop(&mut child);
            return Err(format!(
                "SSH to {host} did not open the tunnel within {} s.",
                timeout.as_secs()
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
        .manage(Forwards::default())
        .invoke_handler(tauri::generate_handler![
            list_profiles,
            save_profiles,
            connected,
            connect,
            forward_port,
            list_forwards,
            close_forward
        ])
        .on_window_event(|window, event| {
            if let WindowEvent::Destroyed = event {
                let app = window.app_handle();
                app.state::<Tunnels>().end(window.label());
                app.state::<Forwards>().end(window.label(), None);
            }
        })
        .build(tauri::generate_context!())
        .expect("could not start Atreon");

    app.run(|app, event| match event {
        RunEvent::Exit => {
            app.state::<Tunnels>().end_all();
            app.state::<Forwards>().end_all();
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_launcher(app),
        _ => {}
    });
}
