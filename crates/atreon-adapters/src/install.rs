//! Installing an agent for the service user with its vendor's own
//! installer. Each installer is a script served over HTTPS that puts the
//! agent in the user's home without root; detection then finds it where
//! it put it.
//!
//! The script is downloaded to a private temporary file first and run only
//! when the download completed, so a cut connection never runs half a
//! script. The operator starts it and watches it in a terminal.
//!
//! Google Chrome, for the device simulator, is a system package: its
//! installer downloads Google's `.deb` and hands it to `sudo apt-get`,
//! which asks for the password in that terminal.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::{CLAUDE_CODE, CODEX, LaunchCommand, OPENCODE, base_env};

/// Tool name of Google Chrome. Not an agent.
pub const GOOGLE_CHROME: &str = "google-chrome";

/// One tool's official installer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installer {
    pub tool: &'static str,
    /// The script's or package's address, shown to the operator before it
    /// runs.
    pub url: &'static str,
    /// The shell the vendor documents for its script; `None` for a system
    /// package.
    shell: Option<&'static str>,
    /// Where the installed command ends up, as the adapter detects it.
    pub target: &'static str,
}

const INSTALLERS: &[Installer] = &[
    // https://code.claude.com/docs/en/setup: native install, auto-updates.
    Installer {
        tool: CLAUDE_CODE,
        url: "https://claude.ai/install.sh",
        shell: Some("bash"),
        target: "~/.local/bin/claude",
    },
    // https://developers.openai.com/codex/cli: standalone install, no Node.js.
    Installer {
        tool: CODEX,
        url: "https://chatgpt.com/codex/install.sh",
        shell: Some("sh"),
        target: "~/.local/bin/codex",
    },
    // https://opencode.ai: OPENCODE_INSTALL_DIR pins the place the adapter
    // looks first.
    Installer {
        tool: OPENCODE,
        url: "https://opencode.ai/install",
        shell: Some("bash"),
        target: "~/.opencode/bin/opencode",
    },
    // https://www.google.com/chrome/: the stable package.
    Installer {
        tool: GOOGLE_CHROME,
        url: "https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb",
        shell: None,
        target: "/opt/google/chrome/chrome",
    },
];

/// Why Google Chrome cannot be installed on this server, if it cannot.
pub fn chrome_unsupported() -> Option<String> {
    let missing = |name| crate::find_in_path(name, std::env::var_os("PATH")).is_none();
    let why = if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "Google Chrome needs an amd64 (x86_64) Linux server."
    } else if missing("apt-get") {
        "Installing Google Chrome needs apt-get (Debian or Ubuntu)."
    } else if missing("sudo") {
        "Installing Google Chrome needs sudo."
    } else {
        return None;
    };
    Some(why.to_owned())
}

/// The checks, download and installation of the Chrome package. apt's own
/// user must be able to read the file, so its directory is opened for
/// reading once the download is done; only this user can write there.
fn package_script(url: &str) -> String {
    format!(
        "set -eu\n\
         fail() {{ echo \"$1\" >&2; exit 1; }}\n\
         command -v apt-get >/dev/null || fail 'Installing Google Chrome needs apt-get (Debian or Ubuntu).'\n\
         command -v sudo >/dev/null || fail 'Installing Google Chrome needs sudo.'\n\
         command -v curl >/dev/null || fail 'Installing Google Chrome needs curl.'\n\
         [ \"$(dpkg --print-architecture)\" = amd64 ] || fail 'Google Chrome needs an amd64 (x86_64) server.'\n\
         dir=$(mktemp -d /tmp/atreon-chrome.XXXXXXXX)\n\
         trap 'rm -rf \"$dir\"' EXIT\n\
         # dash runs the EXIT trap after a signal only through an exit.\n\
         trap 'exit 1' HUP INT TERM\n\
         deb=\"$dir/google-chrome.deb\"\n\
         echo 'Downloading {url}'\n\
         curl --proto '=https' --tlsv1.2 -fsSL '{url}' -o \"$deb\"\n\
         chmod 755 \"$dir\"\n\
         chmod 644 \"$deb\"\n\
         echo 'Installing it with apt-get; sudo asks for your password here.'\n\
         sudo apt-get install \"$deb\"\n\
         echo\n\
         echo 'Installed. Close this window; the device simulator can be turned on.'\n"
    )
}

impl Installer {
    pub fn for_tool(tool: &str) -> Option<&'static Installer> {
        INSTALLERS.iter().find(|i| i.tool == tool)
    }

    /// The command that downloads and runs the installer, in `home`.
    pub fn command(&self, home: &Path) -> LaunchCommand {
        let script = match self.shell {
            None => package_script(self.url),
            Some(shell) => format!(
                "set -eu\n\
             script=$(mktemp)\n\
             trap 'rm -f \"$script\"' EXIT\n\
             echo 'Downloading {url}'\n\
             curl --proto '=https' --tlsv1.2 -fsSL '{url}' -o \"$script\"\n\
             {shell} \"$script\"\n\
             echo\n\
             echo 'Installed. Close this window; the agent card updates.'\n",
                url = self.url,
            ),
        };
        let mut env = base_env();
        if self.tool == OPENCODE {
            env.push((
                "OPENCODE_INSTALL_DIR".into(),
                home.join(".opencode/bin").into_os_string(),
            ));
        }
        LaunchCommand {
            program: PathBuf::from("/bin/sh"),
            args: vec![OsString::from("-c"), OsString::from(script)],
            env,
            version: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_before_running() {
        let home = Path::new("/home/u");
        for tool in [CLAUDE_CODE, CODEX, OPENCODE] {
            let installer = Installer::for_tool(tool).unwrap();
            let cmd = installer.command(home);
            let script = cmd.args[1].to_str().unwrap();
            assert!(script.starts_with("set -eu"));
            assert!(script.contains(&format!("-fsSL '{}' -o \"$script\"", installer.url)));
            assert!(!script.contains('|'), "never pipes into a shell");
        }
        let opencode = Installer::for_tool(OPENCODE).unwrap().command(home);
        assert!(opencode.env.contains(&(
            "OPENCODE_INSTALL_DIR".into(),
            "/home/u/.opencode/bin".into()
        )));
        assert!(Installer::for_tool("shell").is_none());
    }

    #[test]
    fn installs_chrome_from_googles_package() {
        let installer = Installer::for_tool(GOOGLE_CHROME).unwrap();
        let cmd = installer.command(Path::new("/home/u"));
        let script = cmd.args[1].to_str().unwrap();
        assert_eq!(cmd.program, Path::new("/bin/sh"));
        assert!(script.starts_with("set -eu"));
        assert!(script.contains(&format!(
            "--proto '=https' --tlsv1.2 -fsSL '{}'",
            installer.url
        )));
        assert!(script.contains("sudo apt-get install \"$deb\""));
        assert!(script.contains("command -v curl"));
        assert!(script.contains("chmod 755 \"$dir\""));
        assert!(script.contains("trap 'exit 1' HUP INT TERM\n"));
        // sudo asks for the password itself.
        assert!(!script.contains("sudo -S") && !script.contains("read "));
        let checked = std::process::Command::new("/bin/sh")
            .args(["-n", "-c", script])
            .status()
            .unwrap();
        assert!(checked.success());
    }
}
