//! The TCP ports a room's processes listen on, so the operator can forward
//! them to their own computer.
//!
//! Read from `/proc` (Linux): listening sockets come from `/proc/net/tcp`
//! and `tcp6`, and each socket is matched to a process through its open
//! descriptors. A process belongs to the room when it descends from one of
//! the room's live runs (the agent or its console) or works inside the room
//! folder. The agent's own ports are left out: those of the agent process and
//! of helpers it starts directly, without a shell in between (Codex's app
//! server, for example). What an agent runs through its shell tool, such as
//! a dev server, is listed. Only processes of the service user can be inspected, which are
//! the only ones the room's agents can start. A process that leaves both
//! (a new session in another folder) is not found.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde::Serialize;

/// The most ports listed for one room.
const MAX_PORTS: usize = 100;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct PortDto {
    pub port: u16,
    /// Where it listens: `127.0.0.1`, `0.0.0.0`, `::1`, `::` or another
    /// address of the server.
    pub address: String,
    pub pid: u32,
    /// The process name (`node`, `python3`).
    pub process: String,
    /// The command line, shortened.
    pub command: String,
}

/// Listening TCP sockets: inode → (address, port).
fn listening() -> HashMap<u64, (String, u16)> {
    let mut found = HashMap::new();
    for (file, v6) in [("/proc/net/tcp", false), ("/proc/net/tcp6", true)] {
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            // sl local_address rem_address st ... uid timeout inode
            if cols.len() < 10 || cols[3] != "0A" {
                continue;
            }
            let Some((addr, port)) = cols[1].split_once(':') else {
                continue;
            };
            let (Ok(port), Ok(inode)) = (u16::from_str_radix(port, 16), cols[9].parse::<u64>())
            else {
                continue;
            };
            if inode == 0 {
                continue;
            }
            found.insert(inode, (address(addr, v6), port));
        }
    }
    found
}

/// A `/proc/net/tcp*` address: 32-bit words in host (little-endian) order.
fn address(hex: &str, v6: bool) -> String {
    let words: Vec<u32> = (0..hex.len() / 8)
        .filter_map(|i| u32::from_str_radix(&hex[i * 8..i * 8 + 8], 16).ok())
        .collect();
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    if !v6 && bytes.len() == 4 {
        return std::net::Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]).to_string();
    }
    if let Ok(b) = <[u8; 16]>::try_from(bytes.as_slice()) {
        let ip = std::net::Ipv6Addr::from(b);
        return match ip.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => ip.to_string(),
        };
    }
    hex.to_string()
}

fn parent(pid: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name (2nd field) may hold spaces and parentheses: read after the last ')'.
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

fn command(pid: u32) -> String {
    let raw = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let text: String = String::from_utf8_lossy(&raw)
        .split('\0')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut short: String = text.chars().take(200).collect();
    if text.chars().count() > 200 {
        short.push('…');
    }
    short
}

/// The room's live runs: agents, and consoles (a shell the operator types in).
pub(crate) struct Runs {
    pub agents: HashSet<u32>,
    pub consoles: HashSet<u32>,
}

/// Ports the room's processes listen on, by port.
pub(crate) fn room_ports(room_dir: &Path, runs: &Runs) -> Vec<PortDto> {
    let sockets = listening();
    if sockets.is_empty() {
        return Vec::new();
    }
    let room_dir = fs::canonicalize(room_dir).unwrap_or_else(|_| room_dir.to_path_buf());
    let Ok(procs) = fs::read_dir("/proc") else {
        return Vec::new();
    };

    let mut ports: Vec<PortDto> = Vec::new();
    let mut seen: HashSet<(String, u16)> = HashSet::new();
    for entry in procs.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        // Descriptors of other users' processes cannot be read: skipped.
        let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        let mine: Vec<(String, u16)> = fds
            .flatten()
            .filter_map(|fd| fs::read_link(fd.path()).ok())
            .filter_map(|link| {
                let link = link.to_str()?;
                let inode = link
                    .strip_prefix("socket:[")?
                    .strip_suffix(']')?
                    .parse()
                    .ok()?;
                sockets.get(&inode).cloned()
            })
            .collect();
        if mine.is_empty() || !in_room(pid, &room_dir, runs) {
            continue;
        }
        let process = fs::read_to_string(format!("/proc/{pid}/comm"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let cmd = command(pid);
        for (address, port) in mine {
            if seen.insert((address.clone(), port)) {
                ports.push(PortDto {
                    port,
                    address,
                    pid,
                    process: process.clone(),
                    command: cmd.clone(),
                });
            }
        }
    }
    ports.sort_by(|a, b| a.port.cmp(&b.port).then(a.address.cmp(&b.address)));
    ports.truncate(MAX_PORTS);
    ports
}

const SHELLS: &[&str] = &["bash", "sh", "zsh", "dash", "fish", "ksh"];

fn is_shell(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|c| SHELLS.contains(&c.trim()))
        .unwrap_or(false)
}

fn in_room(pid: u32, room_dir: &Path, runs: &Runs) -> bool {
    // Up the process tree to a run: below an agent, only what came through
    // a shell counts.
    let mut current = pid;
    let mut shell = false;
    for _ in 0..64 {
        if runs.consoles.contains(&current) {
            return true;
        }
        if runs.agents.contains(&current) {
            return shell;
        }
        shell |= is_shell(current);
        match parent(current) {
            Some(p) if p > 1 && p != current => current = p,
            _ => break,
        }
    }
    fs::read_link(format!("/proc/{pid}/cwd")).is_ok_and(|cwd| cwd.starts_with(room_dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_proc_addresses() {
        assert_eq!(address("0100007F", false), "127.0.0.1");
        assert_eq!(address("00000000", false), "0.0.0.0");
        assert_eq!(address("00000000000000000000000001000000", true), "::1");
        assert_eq!(address("00000000000000000000000000000000", true), "::");
        assert_eq!(
            address("0000000000000000FFFF00000100007F", true),
            "127.0.0.1"
        );
    }

    #[test]
    fn finds_a_port_opened_in_the_room() {
        let dir = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let me = HashSet::from([std::process::id()]);
        let none = HashSet::new;
        let has = |runs: &Runs| room_ports(dir.path(), runs).iter().any(|p| p.port == port);
        // This test process as a console: its socket is listed.
        let console = Runs {
            agents: none(),
            consoles: me.clone(),
        };
        let ports = room_ports(dir.path(), &console);
        assert!(
            ports
                .iter()
                .any(|p| p.port == port && p.address == "127.0.0.1"),
            "{ports:?}"
        );
        // As an agent: the agent's own port is left out.
        assert!(!has(&Runs {
            agents: me,
            consoles: none()
        }));
        // Not in the room: neither a descendant of a run nor inside the folder.
        assert!(!has(&Runs {
            agents: none(),
            consoles: none()
        }));
    }
}
