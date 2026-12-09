use crate::error::{CoreError, Result};
use crate::model::{ProjectGroup, RestoreReport};
use crate::paths::AppPaths;
use crate::terminal::{app_installed, restored_report, run_command, TerminalBackend};
use std::process::Command;

/// Warp has no tab scripting. Restore writes a launch configuration (JSON is
/// valid YAML, and serde_json does the escaping) and opens it by URL.
#[derive(Debug, Clone)]
pub struct WarpBackend {
    paths: AppPaths,
}

const CONFIG_FILE: &str = "restowa-restore.yaml";

impl WarpBackend {
    pub fn new(paths: AppPaths) -> Self {
        Self { paths }
    }

    pub fn build_launch_config(groups: &[ProjectGroup]) -> String {
        let tabs: Vec<serde_json::Value> = groups
            .iter()
            .flat_map(|g| g.items.iter())
            .map(|item| {
                serde_json::json!({
                    "title": item.title.as_deref().unwrap_or(&item.cwd),
                    "layout": {
                        "cwd": item.cwd,
                        "commands": [{ "exec": item.shell_command }],
                    },
                })
            })
            .collect();
        serde_json::json!({ "name": "restowa restore", "windows": [{ "tabs": tabs }] }).to_string()
    }
}

impl TerminalBackend for WarpBackend {
    fn name(&self) -> &'static str {
        "warp"
    }

    fn available(&self) -> bool {
        app_installed("Warp.app")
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
        let path = self.paths.warp_launch_configs_dir().join(CONFIG_FILE);
        AppPaths::ensure_parent(&path)?;
        std::fs::write(&path, Self::build_launch_config(groups)).map_err(|source| {
            CoreError::IoPath {
                path: path.clone(),
                source,
            }
        })?;
        run_command(
            self.name(),
            Command::new("/usr/bin/open").arg(format!("warp://launch/{CONFIG_FILE}")),
        )?;
        Ok(restored_report(self.name(), groups))
    }

    /// Warp exposes no way to select a tab from outside the app.
    fn focus_tty(&self, _tty: &str) -> Result<bool> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::test_support::two_projects;

    #[test]
    fn launch_config_has_one_window_with_a_tab_per_session() {
        let raw = WarpBackend::build_launch_config(&two_projects());
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let windows = parsed["windows"].as_array().unwrap();
        assert_eq!(windows.len(), 1);
        let tabs = windows[0]["tabs"].as_array().unwrap();
        assert_eq!(tabs.len(), 3);
        assert_eq!(tabs[0]["layout"]["cwd"], "/Users/dev/a\"b");
        assert_eq!(
            tabs[0]["layout"]["commands"][0]["exec"],
            "cd '/Users/dev/a\"b' && claude --resume 'id-1'"
        );
        assert_eq!(tabs[2]["title"], "/Users/dev/other");
    }
}
