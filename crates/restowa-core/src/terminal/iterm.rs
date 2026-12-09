use crate::error::{CoreError, Result};
use crate::model::{ProjectGroup, RestoreReport};
use crate::shell::applescript_escape;
use crate::terminal::{app_installed, restored_report, run_osascript, TerminalBackend};

#[derive(Debug, Default, Clone, Copy)]
pub struct ItermBackend;

impl ItermBackend {
    /// One window for the whole restore; each new tab becomes the window's
    /// current session, which `write text` then types into.
    pub fn build_applescript(groups: &[ProjectGroup]) -> String {
        let mut script = String::from("tell application \"iTerm\"\n    activate\n");
        let mut first = true;
        for item in groups.iter().flat_map(|g| g.items.iter()) {
            if first {
                script.push_str("    set win to (create window with default profile)\n");
                first = false;
            } else {
                script.push_str("    tell win to create tab with default profile\n");
            }
            script.push_str(&format!(
                "    tell current session of win to write text \"{}\"\n",
                applescript_escape(&item.shell_command)
            ));
        }
        script.push_str("end tell\n");
        script
    }

    /// Loops are bounded by the window, tab and split counts.
    pub fn build_focus_applescript(tty: &str) -> String {
        let tty = applescript_escape(tty);
        format!(
            "if application \"iTerm\" is not running then return \"missing\"\n\
             tell application \"iTerm\"\n\
             \x20   repeat with w in windows\n\
             \x20       repeat with t in tabs of w\n\
             \x20           repeat with s in sessions of t\n\
             \x20               if tty of s is \"{tty}\" then\n\
             \x20                   select w\n\
             \x20                   select t\n\
             \x20                   select s\n\
             \x20                   activate\n\
             \x20                   return \"ok\"\n\
             \x20               end if\n\
             \x20           end repeat\n\
             \x20       end repeat\n\
             \x20   end repeat\n\
             end tell\n\
             return \"missing\"\n"
        )
    }
}

impl TerminalBackend for ItermBackend {
    fn name(&self) -> &'static str {
        "iterm"
    }

    fn available(&self) -> bool {
        app_installed("iTerm.app")
    }

    fn open(&self, groups: &[ProjectGroup]) -> Result<RestoreReport> {
        if !self.available() {
            return Err(CoreError::TerminalUnavailable {
                name: self.name().to_string(),
            });
        }
        if !groups.is_empty() {
            run_osascript(self.name(), &Self::build_applescript(groups))?;
        }
        Ok(restored_report(self.name(), groups))
    }

    fn focus_tty(&self, tty: &str) -> Result<bool> {
        if !self.available() {
            return Ok(false);
        }
        let out = run_osascript(self.name(), &Self::build_focus_applescript(tty))?;
        Ok(out == "ok")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::test_support::two_projects;

    #[test]
    fn builds_one_window_and_a_tab_per_later_session() {
        let script = ItermBackend::build_applescript(&two_projects());
        assert_eq!(script.matches("create window").count(), 1);
        assert_eq!(script.matches("create tab").count(), 2);
        assert_eq!(script.matches("write text").count(), 3);
        assert!(script.contains("write text \"cd '/Users/dev/a\\\"b' && claude --resume 'id-1'\""));
    }

    #[test]
    fn focus_script_matches_the_tty_and_never_launches_iterm() {
        let script = ItermBackend::build_focus_applescript("/dev/ttys004");
        assert!(script.starts_with("if application \"iTerm\" is not running then return"));
        assert!(script.contains("if tty of s is \"/dev/ttys004\" then"));
    }
}
