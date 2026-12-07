//! Installing an agent for the service user with its vendor's own
//! installer. Each installer is a script served over HTTPS that puts the
//! agent in the user's home without root; detection then finds it where
//! it put it.
//!
//! The script is downloaded to a private temporary file first and run only
//! when the download completed, so a cut connection never runs half a
//! script. The operator starts it and watches it in a terminal.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::{CLAUDE_CODE, CODEX, LaunchCommand, OPENCODE, base_env};

/// One agent's official installer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installer {
    pub tool: &'static str,
    /// The script's address, shown to the operator before it runs.
    pub url: &'static str,
    /// The shell the vendor documents for it.
    shell: &'static str,
    /// Where the installed command ends up, as the adapter detects it.
    pub target: &'static str,
}

const INSTALLERS: &[Installer] = &[
    // https://code.claude.com/docs/en/setup: native install, auto-updates.
    Installer {
        tool: CLAUDE_CODE,
        url: "https://claude.ai/install.sh",
        shell: "bash",
        target: "~/.local/bin/claude",
    },
    // https://developers.openai.com/codex/cli: standalone install, no Node.js.
    Installer {
        tool: CODEX,
        url: "https://chatgpt.com/codex/install.sh",
        shell: "sh",
        target: "~/.local/bin/codex",
    },
    // https://opencode.ai: OPENCODE_INSTALL_DIR pins the place the adapter
    // looks first.
    Installer {
        tool: OPENCODE,
        url: "https://opencode.ai/install",
        shell: "bash",
        target: "~/.opencode/bin/opencode",
    },
];

impl Installer {
    pub fn for_tool(tool: &str) -> Option<&'static Installer> {
        INSTALLERS.iter().find(|i| i.tool == tool)
    }

    /// The command that downloads and runs the installer, in `home`.
    pub fn command(&self, home: &Path) -> LaunchCommand {
        let script = format!(
            "set -eu\n\
             script=$(mktemp)\n\
             trap 'rm -f \"$script\"' EXIT\n\
             echo 'Downloading {url}'\n\
             curl --proto '=https' --tlsv1.2 -fsSL '{url}' -o \"$script\"\n\
             {shell} \"$script\"\n\
             echo\n\
             echo 'Installed. Close this window; the agent card updates.'\n",
            url = self.url,
            shell = self.shell,
        );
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
}
