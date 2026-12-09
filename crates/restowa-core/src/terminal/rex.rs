use crate::error::{CoreError, Result};
use crate::model::{ProjectGroup, RestoreItem, RestoreReport};
use crate::terminal::{app_installed, restored_report, run_command, TerminalBackend};
use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// The CLI Rex.app ships inside its bundled server; it is not on PATH by default.
const CLI: &str = "/Applications/Rex.app/Contents/Helpers/Rex Server.rex/Contents/MacOS/rex";
/// What Rex prints when its app refuses actions because Remote Control is off.
const REMOTE_CONTROL_OFF: &str = "not accepting actions";
/// Label of the Rex session a restore creates.
const SESSION_LABEL: &str = "restowa";
/// 40 polls of 250 ms: how long to wait for a freshly launched Rex app to connect.
const LAUNCH_POLLS: u32 = 40;

#[derive(Debug, Default, Clone, Copy)]
pub struct RexBackend;

/// A terminal pane in Rex and the window (tab) that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pane {
    pub block_id: String,
    pub window_id: String,
}

impl RexBackend {
    /// Parses `rex new --json`: the session ID and its first pane.
    pub fn parse_new(raw: &str) -> Result<(String, Pane)> {
        let value = parse_json(raw)?;
        let session = str_field(&value, "session_id")?;
        let window = &value["initial_windows"][0];
        Ok((
            session,
            Pane {
                block_id: first_block(window)?,
                window_id: str_field(window, "window_id")?,
            },
        ))
    }

    /// Parses `rex window new --json`: the new tab and its pane.
    pub fn parse_window(raw: &str) -> Result<Pane> {
        let value = parse_json(raw)?;
        Ok(Pane {
            block_id: first_block(&value)?,
            window_id: str_field(&value, "window_id")?,
        })
    }

    /// Parses `rex ls --json` into session IDs.
    pub fn parse_sessions(raw: &str) -> Result<Vec<String>> {
        rows(&parse_json(raw)?, "sessions")?
            .iter()
            .map(|row| str_field(row, "session_id"))
            .collect()
    }

    /// Parses `rex block ls --json` into panes.
    pub fn parse_blocks(raw: &str) -> Result<Vec<Pane>> {
        rows(&parse_json(raw)?, "blocks")?
            .iter()
            .map(|row| {
                Ok(Pane {
                    block_id: str_field(row, "block_id")?,
                    window_id: str_field(row, "window_id")?,
                })
            })
            .collect()
    }

    /// Parses `rex client ls --json` into the IDs of connected macOS Rex apps.
    pub fn parse_app_clients(raw: &str) -> Result<Vec<String>> {
        let value = parse_json(raw)?;
        rows(&value, "clients")?
            .iter()
            .filter(|c| c["info"]["kind"] == "app" && c["info"]["platform"] == "macos")
            .map(|c| str_field(c, "client_id"))
            .collect()
    }

    /// Parses `rex block call -b BLOCK process`: the pid of the pane's program,
    /// or `None` when it has exited.
    pub fn parse_process_pid(raw: &str) -> Result<Option<u32>> {
        let pid = parse_json(raw)?["child"]["pid"].as_u64();
        pid.map(|p| u32::try_from(p).map_err(|_| failed(format!("pid {p} out of range"))))
            .transpose()
    }

    /// A tab label: the session title or folder name, with control characters removed.
    pub fn tab_label(item: &RestoreItem) -> String {
        let folder = Path::new(&item.cwd)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&item.cwd);
        let label = item.title.as_deref().unwrap_or(folder);
        label
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect()
    }

    /// Runs the Rex CLI. `autostart` lets it start a missing local server.
    fn cli(args: &[&str], autostart: bool) -> Result<String> {
        let flag = format!("--autostart={autostart}");
        run_command("rex", Command::new(CLI).arg(flag).args(args))
    }

    /// Types `text` into `pane` through stdin, so no part of it is read as a flag,
    /// then presses Enter.
    fn type_line(pane: &Pane, text: &str) -> Result<()> {
        let mut child = Command::new(CLI)
            .args(["--autostart=false", "send", "-b", &pane.block_id])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| failed(format!("failed to run rex send: {e}")))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| failed("rex send has no stdin".to_string()))?;
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| failed(format!("failed writing to rex send: {e}")))?;
        drop(stdin);
        let output = child
            .wait_with_output()
            .map_err(|e| failed(format!("rex send wait failed: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(failed(format!("rex send failed: {stderr}")));
        }
        Self::cli(&["send-key", "-b", &pane.block_id, "enter"], false).map(|_| ())
    }

    /// One Rex session for the restore, one tab per agent session. The first
    /// tab stays active.
    fn open_items(items: &[&RestoreItem]) -> Result<String> {
        let (first, rest) = items
            .split_first()
            .ok_or_else(|| failed("nothing to restore".to_string()))?;
        let label = Self::tab_label(first);
        let raw = Self::cli(
            &[
                "new",
                SESSION_LABEL,
                "--window",
                &label,
                "-c",
                &first.cwd,
                "--json",
            ],
            true,
        )?;
        let (session, pane) = Self::parse_new(&raw)?;
        Self::type_line(&pane, &first.shell_command)?;
        for item in rest {
            let label = Self::tab_label(item);
            let raw = Self::cli(
                &[
                    "window",
                    "new",
                    "-s",
                    &session,
                    &label,
                    "-c",
                    &item.cwd,
                    "--focus=false",
                    "--json",
                ],
                false,
            )?;
            Self::type_line(&Self::parse_window(&raw)?, &item.shell_command)?;
        }
        Ok(session)
    }

    fn app_clients() -> Result<Vec<String>> {
        Self::parse_app_clients(&Self::cli(&["client", "ls", "--json"], false)?)
    }

    /// Shows `session` (and `window`, if given) in every connected Rex app.
    /// Returns `false` when an app has Remote Control off and so refused.
    fn show(session: &str, window: Option<&str>, clients: &[String]) -> Result<bool> {
        let session_arg = format!("session_id={session}");
        let window_arg = window.map(|w| format!("window_id={w}"));
        let mut shown = true;
        for client in clients {
            let mut args = vec!["-C", client, "do", "session.select", &session_arg];
            if let Some(w) = &window_arg {
                args.push(w);
            }
            match Self::cli(&args, false) {
                Ok(_) => {}
                Err(CoreError::TerminalFailed { message, .. })
                    if message.contains(REMOTE_CONTROL_OFF) =>
                {
                    shown = false;
                }
                Err(e) => return Err(e),
            }
        }
        run_command("rex", Command::new("/usr/bin/open").args(["-a", "Rex"]))?;
        Ok(shown)
    }

    /// Launches the Rex app if needed and waits for it to connect.
    fn connected_app() -> Result<Vec<String>> {
        run_command("rex", Command::new("/usr/bin/open").args(["-a", "Rex"]))?;
        for _ in 0..LAUNCH_POLLS {
            let clients = Self::app_clients()?;
            if !clients.is_empty() {
                return Ok(clients);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err(failed(
            "the Rex app did not connect; the restored tabs are in the \"restowa\" session".into(),
        ))
    }

    /// The pane whose program runs on `tty`, and its session. Loops are bounded
    /// by the session and pane counts.
    fn find_tty(tty: &str) -> Result<Option<(String, Pane)>> {
        let want = tty.trim_start_matches("/dev/");
        let sessions = Self::parse_sessions(&Self::cli(&["ls", "--json"], false)?)?;
        for session in sessions {
            let raw = Self::cli(&["block", "ls", "-s", &session, "--json"], false)?;
            for pane in Self::parse_blocks(&raw)? {
                let raw = Self::cli(&["block", "call", "-b", &pane.block_id, "process"], false)?;
                let Some(pid) = Self::parse_process_pid(&raw)? else {
                    continue;
                };
                let pane_tty = run_command(
                    "rex",
                    Command::new("/bin/ps").args(["-o", "tty=", "-p", &pid.to_string()]),
                )?;
                if pane_tty == want {
                    return Ok(Some((session, pane)));
                }
            }
        }
        Ok(None)
    }
}

fn failed(message: String) -> CoreError {
    CoreError::TerminalFailed {
        name: "rex".to_string(),
        message,
    }
}

fn parse_json(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|e| failed(format!("bad rex output: {e}")))
}

fn rows<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    value[key]
        .as_array()
        .ok_or_else(|| failed(format!("rex output has no {key} list")))
}

fn str_field(value: &Value, key: &str) -> Result<String> {
    value[key]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| failed(format!("rex output has no {key}")))
}

fn first_block(window: &Value) -> Result<String> {
    window["block_ids"][0]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| failed("rex output has no block_ids".to_string()))
}

impl TerminalBackend for RexBackend {
    fn name(&self) -> &'static str {
        "rex"
    }

    fn available(&self) -> bool {
        app_installed("Rex.app") && Path::new(CLI).is_file()
    }

    fn open(&self, groups: &[ProjectGroup]) -> Result<RestoreReport> {
        if !self.available() {
            return Err(CoreError::TerminalUnavailable {
                name: self.name().to_string(),
            });
        }
        let items: Vec<&RestoreItem> = groups.iter().flat_map(|g| g.items.iter()).collect();
        if !items.is_empty() {
            let session = Self::open_items(&items)?;
            // The tabs exist either way. With Remote Control off, Rex just comes
            // to the front and the user picks the "restowa" session themselves.
            Self::show(&session, None, &Self::connected_app()?)?;
        }
        Ok(restored_report(self.name(), groups))
    }

    /// Never starts Rex: with no server or no connected app, there is no tab to show.
    fn focus_tty(&self, tty: &str) -> Result<bool> {
        if !self.available() {
            return Ok(false);
        }
        let Ok(clients) = Self::app_clients() else {
            return Ok(false);
        };
        if clients.is_empty() {
            return Ok(false);
        }
        let Some((session, pane)) = Self::find_tty(tty)? else {
            return Ok(false);
        };
        Self::cli(&["focus", "-s", &session, &pane.block_id], false)?;
        if !Self::show(&session, Some(&pane.window_id), &clients)? {
            return Err(failed(
                "Rex can't switch to the tab: turn on Remote Control in Rex Settings > General"
                    .into(),
            ));
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::test_support::two_projects;

    #[test]
    fn parses_a_new_session_and_window() {
        let raw = r#"{"session_id":"session:1","initial_windows":[{"window_id":"window:2","block_ids":["block:3"],"revision":1}]}"#;
        let (session, pane) = RexBackend::parse_new(raw).unwrap();
        assert_eq!(session, "session:1");
        assert_eq!(
            pane,
            Pane {
                block_id: "block:3".into(),
                window_id: "window:2".into()
            }
        );
        let raw = r#"{"window_id":"window:4","block_ids":["block:5"],"revision":2}"#;
        assert_eq!(RexBackend::parse_window(raw).unwrap().block_id, "block:5");
        assert!(RexBackend::parse_new(r#"{"session_id":"s"}"#).is_err());
    }

    #[test]
    fn parses_sessions_blocks_and_processes() {
        let raw = r#"{"sessions":[{"session_id":"session:1","label":"a"}]}"#;
        assert_eq!(RexBackend::parse_sessions(raw).unwrap(), ["session:1"]);
        let raw = r#"{"blocks":[{"block_id":"block:1","window_id":"window:2","label":"shell"}]}"#;
        assert_eq!(
            RexBackend::parse_blocks(raw).unwrap()[0].window_id,
            "window:2"
        );
        let raw = r#"{"last_exit":null,"child":{"pid":83847,"name":"zsh"}}"#;
        assert_eq!(RexBackend::parse_process_pid(raw).unwrap(), Some(83847));
        assert_eq!(
            RexBackend::parse_process_pid(r#"{"last_exit":0}"#).unwrap(),
            None
        );
        assert!(RexBackend::parse_blocks("[]").is_err());
    }

    #[test]
    fn only_macos_apps_count_as_clients() {
        let raw = r#"{"clients":[
            {"client_id":"client:1"},
            {"client_id":"client:2","info":{"kind":"app","platform":"macos","name":"Rex"}},
            {"client_id":"client:3","info":{"kind":"cli","platform":"macos","name":"rex"}}]}"#;
        assert_eq!(RexBackend::parse_app_clients(raw).unwrap(), ["client:2"]);
    }

    #[test]
    fn tabs_are_labelled_by_title_or_folder() {
        let groups = two_projects();
        assert_eq!(RexBackend::tab_label(&groups[0].items[0]), "Fix login");
        assert_eq!(RexBackend::tab_label(&groups[0].items[1]), "a\"b");
        assert_eq!(RexBackend::tab_label(&groups[1].items[0]), "other");
    }
}
