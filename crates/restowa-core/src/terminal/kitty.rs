use crate::error::{CoreError, Result};
use crate::model::{ProjectGroup, RestoreReport};
use crate::paths::AppPaths;
use crate::shell::shell_escape;
use crate::terminal::{app_installed, restored_report, run_command, TerminalBackend};
use std::process::Command;

/// Restores through a kitty session file opened in a new kitty instance, so it
/// works without `allow_remote_control`.
#[derive(Debug, Clone)]
pub struct KittyBackend {
    paths: AppPaths,
}

impl KittyBackend {
    pub fn new(paths: AppPaths) -> Self {
        Self { paths }
    }

    /// One tab per session. Each tab runs the resume command in an interactive
    /// login `shell`, then stays open in a fresh shell when the agent exits.
    pub fn build_session(groups: &[ProjectGroup], shell: &str) -> String {
        let mut out = String::new();
        for item in groups.iter().flat_map(|g| g.items.iter()) {
            let title = item.title.as_deref().unwrap_or(&item.cwd);
            let title: String = title
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            let shell_esc = shell_escape(shell);
            let script = format!("{}; exec {shell_esc} -li", item.shell_command);
            out.push_str(&format!("new_tab {title}\n"));
            out.push_str(&format!(
                "launch {shell_esc} -lic {}\n",
                shell_escape(&script)
            ));
        }
        out
    }
}

impl TerminalBackend for KittyBackend {
    fn name(&self) -> &'static str {
        "kitty"
    }

    fn available(&self) -> bool {
        app_installed("kitty.app")
    }

    fn open(&self, groups: &[ProjectGroup]) -> Result<RestoreReport> {
        if !self.available() {
            return Err(CoreError::TerminalUnavailable {
                name: self.name().to_string(),
            });
        }
        if groups.is_empty() {
            return Ok(restored_report(self.name(), groups));
        }
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/zsh".to_string());
        let path = self.paths.data_dir.join("kitty-restore.session");
        AppPaths::ensure_parent(&path)?;
        std::fs::write(&path, Self::build_session(groups, &shell)).map_err(|source| {
            CoreError::IoPath {
                path: path.clone(),
                source,
            }
        })?;
        run_command(
            self.name(),
            Command::new("/usr/bin/open")
                .args(["-n", "-a", "kitty", "--args", "--session"])
                .arg(&path),
        )?;
        Ok(restored_report(self.name(), groups))
    }

    /// Selecting a tab from outside kitty needs remote control over a socket,
    /// which kitty leaves off by default.
    fn focus_tty(&self, _tty: &str) -> Result<bool> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::test_support::two_projects;

    #[test]
    fn session_has_a_tab_per_session_running_the_resume_command() {
        let session = KittyBackend::build_session(&two_projects(), "/bin/zsh");
        assert_eq!(session.matches("new_tab ").count(), 3);
        assert!(session.starts_with("new_tab Fix login\n"));
        assert!(session.contains(
            "launch '/bin/zsh' -lic 'cd '\\''/Users/dev/a\"b'\\'' && claude --resume '\\''id-1'\\''; exec '\\''/bin/zsh'\\'' -li'\n"
        ));
        assert!(session.contains("new_tab /Users/dev/other\n"));
    }
}
