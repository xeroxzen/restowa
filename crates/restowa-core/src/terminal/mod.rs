use crate::error::{CoreError, Result};
use crate::model::{ProjectGroup, RestoreReport};
use crate::paths::AppPaths;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub mod ghostty;
pub mod iterm;
pub mod kitty;
pub mod rex;
pub mod terminal_app;
pub mod warp;
pub mod wezterm;

/// Every accepted `terminal` config value, in the order `restowa focus` tries them.
pub const NAMES: [&str; 7] = [
    "ghostty", "terminal", "iterm", "warp", "wezterm", "kitty", "rex",
];

pub trait TerminalBackend {
    fn name(&self) -> &'static str;
    fn available(&self) -> bool;
    /// Open sessions in one window, one tab per session, grouped by project.
    fn open(&self, groups: &[ProjectGroup]) -> Result<RestoreReport>;
    /// Bring the tab whose terminal device is `tty` to the front. Returns
    /// `false` when the app isn't running or no tab has that tty. Never
    /// launches the app.
    fn focus_tty(&self, tty: &str) -> Result<bool>;
}

pub(crate) fn app_installed(bundle: &str) -> bool {
    Path::new("/Applications").join(bundle).is_dir()
}

/// The report for a restore that opened every item in `groups`.
pub(crate) fn restored_report(terminal: &str, groups: &[ProjectGroup]) -> RestoreReport {
    RestoreReport {
        terminal: terminal.to_string(),
        dry_run: false,
        restored: groups
            .iter()
            .flat_map(|g| g.items.iter().cloned())
            .collect(),
        ..Default::default()
    }
}

/// Runs `cmd` to completion and returns its trimmed stdout, or its stderr as the error.
pub(crate) fn run_command(terminal: &str, cmd: &mut Command) -> Result<String> {
    let output = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| CoreError::TerminalFailed {
            name: terminal.to_string(),
            message: format!("failed to run {:?}: {e}", cmd.get_program()),
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(CoreError::TerminalFailed {
            name: terminal.to_string(),
            message: if stderr.is_empty() {
                format!(
                    "{:?} exited with status {}",
                    cmd.get_program(),
                    output.status
                )
            } else {
                stderr
            },
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Runs `script` through osascript and returns its trimmed stdout.
pub(crate) fn run_osascript(terminal: &str, script: &str) -> Result<String> {
    let failed = |message: String| CoreError::TerminalFailed {
        name: terminal.to_string(),
        message,
    };
    let mut child = Command::new("/usr/bin/osascript")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(format!("failed to launch osascript: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(script.as_bytes())
            .map_err(|e| failed(format!("failed writing AppleScript to osascript: {e}")))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| failed(format!("osascript wait failed: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(failed(if stderr.is_empty() {
            format!("osascript exited with status {}", output.status)
        } else {
            stderr
        }));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn select_backend(name: &str, paths: &AppPaths) -> Result<Box<dyn TerminalBackend>> {
    match name.to_ascii_lowercase().as_str() {
        "ghostty" => Ok(Box::new(ghostty::GhosttyBackend::new(paths.clone()))),
        "terminal" | "terminal.app" => Ok(Box::new(terminal_app::TerminalAppBackend)),
        "iterm" | "iterm2" => Ok(Box::new(iterm::ItermBackend)),
        "warp" => Ok(Box::new(warp::WarpBackend::new(paths.clone()))),
        "wezterm" => Ok(Box::new(wezterm::WeztermBackend)),
        "kitty" => Ok(Box::new(kitty::KittyBackend::new(paths.clone()))),
        "rex" => Ok(Box::new(rex::RexBackend)),
        other => Err(CoreError::TerminalUnavailable {
            name: other.to_string(),
        }),
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use crate::model::{ProjectGroup, RestoreItem, Tool};
    use crate::shell::build_tab_command;

    fn item(cwd: &str, id: &str, title: Option<&str>) -> RestoreItem {
        let resume = format!("claude --resume '{id}'");
        RestoreItem {
            key: format!("claude:{id}"),
            tool: Tool::Claude,
            session_id: id.into(),
            cwd: cwd.into(),
            title: title.map(str::to_string),
            best_guess: false,
            shell_command: build_tab_command(cwd, &resume),
            resume_command: resume,
        }
    }

    /// Two sessions in a folder whose name needs escaping, one in another folder.
    pub fn two_projects() -> Vec<ProjectGroup> {
        let a = "/Users/dev/a\"b";
        vec![
            ProjectGroup {
                cwd: a.into(),
                most_recent_activity: 200,
                items: vec![item(a, "id-1", Some("Fix login")), item(a, "id-2", None)],
            },
            ProjectGroup {
                cwd: "/Users/dev/other".into(),
                most_recent_activity: 100,
                items: vec![item("/Users/dev/other", "id-3", None)],
            },
        ]
    }
}
