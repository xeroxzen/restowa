use crate::error::{CoreError, Result};
use crate::model::{ProjectGroup, RestoreItem, RestoreReport};
use crate::terminal::{app_installed, restored_report, run_command, TerminalBackend};
use std::process::Command;
use std::time::Duration;

const CLI: &str = "/Applications/WezTerm.app/Contents/MacOS/wezterm";
/// 40 polls of 250 ms: how long to wait for a freshly launched WezTerm to accept CLI calls.
const LAUNCH_POLLS: u32 = 40;

#[derive(Debug, Default, Clone, Copy)]
pub struct WeztermBackend;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pane {
    pub pane_id: u64,
    pub window_id: u64,
    pub tty: Option<String>,
}

impl WeztermBackend {
    /// Parses `wezterm cli list --format json`.
    pub fn parse_panes(raw: &str) -> Result<Vec<Pane>> {
        let value: serde_json::Value =
            serde_json::from_str(raw).map_err(|e| failed(format!("bad pane list: {e}")))?;
        let rows = value
            .as_array()
            .ok_or_else(|| failed("pane list is not an array".to_string()))?;
        rows.iter()
            .map(|row| {
                Ok(Pane {
                    pane_id: row["pane_id"]
                        .as_u64()
                        .ok_or_else(|| failed("pane without pane_id".into()))?,
                    window_id: row["window_id"]
                        .as_u64()
                        .ok_or_else(|| failed("pane without window_id".into()))?,
                    tty: row["tty_name"].as_str().map(str::to_string),
                })
            })
            .collect()
    }

    /// Arguments for `wezterm cli spawn`: a new window for the first session,
    /// then tabs in that window.
    pub fn spawn_args(cwd: &str, window_id: Option<u64>) -> Vec<String> {
        let mut args = vec!["cli".to_string(), "spawn".to_string()];
        match window_id {
            Some(id) => args.extend(["--window-id".to_string(), id.to_string()]),
            None => args.push("--new-window".to_string()),
        }
        args.extend(["--cwd".to_string(), cwd.to_string()]);
        args
    }

    fn cli(args: &[String]) -> Result<String> {
        run_command("wezterm", Command::new(CLI).args(args))
    }

    fn list() -> Result<Vec<Pane>> {
        Self::parse_panes(&Self::cli(&[
            "cli".into(),
            "list".into(),
            "--format".into(),
            "json".into(),
        ])?)
    }

    /// The pane of the window WezTerm opens at launch, if this call launched it.
    fn launch_if_needed() -> Result<Option<Pane>> {
        if Self::list().is_ok() {
            return Ok(None);
        }
        run_command(
            "wezterm",
            Command::new("/usr/bin/open").args(["-a", "WezTerm"]),
        )?;
        for _ in 0..LAUNCH_POLLS {
            std::thread::sleep(Duration::from_millis(250));
            if let Ok(panes) = Self::list() {
                if panes.len() == 1 {
                    return Ok(panes.into_iter().next());
                }
            }
        }
        Err(failed(
            "WezTerm did not start accepting CLI calls".to_string(),
        ))
    }

    fn send(pane_id: u64, item: &RestoreItem) -> Result<()> {
        let text = format!("{}\n", item.shell_command);
        Self::cli(&[
            "cli".into(),
            "send-text".into(),
            "--pane-id".into(),
            pane_id.to_string(),
            "--no-paste".into(),
            text,
        ])
        .map(|_| ())
    }

    /// Opens the first session in `reuse` or a new window, the rest as tabs.
    fn open_items(items: &[&RestoreItem], reuse: Option<Pane>) -> Result<()> {
        let mut window_id = reuse.as_ref().map(|p| p.window_id);
        for (idx, item) in items.iter().enumerate() {
            let pane_id = match (&reuse, idx) {
                (Some(pane), 0) => pane.pane_id,
                _ => {
                    let out = Self::cli(&Self::spawn_args(&item.cwd, window_id))?;
                    out.parse::<u64>()
                        .map_err(|_| failed(format!("unexpected spawn output: {out}")))?
                }
            };
            if window_id.is_none() {
                let panes = Self::list()?;
                let pane = panes.iter().find(|p| p.pane_id == pane_id);
                window_id = Some(
                    pane.ok_or_else(|| failed(format!("spawned pane {pane_id} not listed")))?
                        .window_id,
                );
            }
            Self::send(pane_id, item)?;
        }
        Ok(())
    }
}

fn failed(message: String) -> CoreError {
    CoreError::TerminalFailed {
        name: "wezterm".to_string(),
        message,
    }
}

impl TerminalBackend for WeztermBackend {
    fn name(&self) -> &'static str {
        "wezterm"
    }

    fn available(&self) -> bool {
        app_installed("WezTerm.app")
    }

    fn open(&self, groups: &[ProjectGroup]) -> Result<RestoreReport> {
        if !self.available() {
            return Err(CoreError::TerminalUnavailable {
                name: self.name().to_string(),
            });
        }
        let items: Vec<&RestoreItem> = groups.iter().flat_map(|g| g.items.iter()).collect();
        if !items.is_empty() {
            let reuse = Self::launch_if_needed()?;
            Self::open_items(&items, reuse)?;
            run_command(
                self.name(),
                Command::new("/usr/bin/open").args(["-a", "WezTerm"]),
            )?;
        }
        Ok(restored_report(self.name(), groups))
    }

    /// Never launches WezTerm: a failing `cli list` means it isn't running.
    fn focus_tty(&self, tty: &str) -> Result<bool> {
        if !self.available() {
            return Ok(false);
        }
        let Ok(panes) = Self::list() else {
            return Ok(false);
        };
        let Some(pane) = panes.iter().find(|p| p.tty.as_deref() == Some(tty)) else {
            return Ok(false);
        };
        Self::cli(&[
            "cli".into(),
            "activate-pane".into(),
            "--pane-id".into(),
            pane.pane_id.to_string(),
        ])?;
        run_command(
            self.name(),
            Command::new("/usr/bin/open").args(["-a", "WezTerm"]),
        )?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_pane_list() {
        let raw = r#"[{"window_id":3,"tab_id":7,"pane_id":12,"tty_name":"/dev/ttys009","cwd":"file:///tmp"},
                      {"window_id":3,"tab_id":8,"pane_id":13}]"#;
        let panes = WeztermBackend::parse_panes(raw).unwrap();
        assert_eq!(panes.len(), 2);
        assert_eq!(
            panes[0],
            Pane {
                pane_id: 12,
                window_id: 3,
                tty: Some("/dev/ttys009".into())
            }
        );
        assert_eq!(panes[1].tty, None);
        assert!(WeztermBackend::parse_panes("{}").is_err());
    }

    #[test]
    fn first_spawn_opens_a_window_and_later_ones_join_it() {
        assert_eq!(
            WeztermBackend::spawn_args("/tmp/a b", None),
            ["cli", "spawn", "--new-window", "--cwd", "/tmp/a b"]
        );
        assert_eq!(
            WeztermBackend::spawn_args("/tmp", Some(3)),
            ["cli", "spawn", "--window-id", "3", "--cwd", "/tmp"]
        );
    }
}
