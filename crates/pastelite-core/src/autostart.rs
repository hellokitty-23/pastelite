use std::path::PathBuf;

#[cfg(target_os = "macos")]
use std::{fs, io::Write};

use serde::{Deserialize, Serialize};

use crate::error::{PasteLiteCoreError, Result};

pub trait AutoStartController {
    fn is_enabled(&self) -> Result<bool>;
    fn set_enabled(&self, enabled: bool) -> Result<()>;
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoopAutoStartController;

impl AutoStartController for NoopAutoStartController {
    fn is_enabled(&self) -> Result<bool> {
        Ok(false)
    }

    fn set_enabled(&self, _enabled: bool) -> Result<()> {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone)]
pub struct LaunchAgentAutoStart {
    app_name: String,
    app_path: PathBuf,
}

#[cfg(target_os = "macos")]
impl LaunchAgentAutoStart {
    pub fn new(app_name: impl Into<String>, app_path: impl Into<PathBuf>) -> Self {
        Self {
            app_name: app_name.into(),
            app_path: app_path.into(),
        }
    }
}

#[cfg(target_os = "macos")]
impl AutoStartController for LaunchAgentAutoStart {
    fn is_enabled(&self) -> Result<bool> {
        Ok(self.plist_path()?.exists())
    }

    fn set_enabled(&self, enabled: bool) -> Result<()> {
        if enabled {
            self.write_launch_agent()
        } else {
            self.remove_launch_agent()
        }
    }
}

#[cfg(target_os = "macos")]
impl LaunchAgentAutoStart {
    fn write_launch_agent(&self) -> Result<()> {
        if !self.app_path.exists() {
            return Err(PasteLiteCoreError::AutoStart(format!(
                "app path does not exist: {}",
                self.app_path.display()
            )));
        }

        if !self.app_path.is_absolute() {
            return Err(PasteLiteCoreError::AutoStart(format!(
                "app path is not absolute: {}",
                self.app_path.display()
            )));
        }

        let plist_path = self.plist_path()?;
        if let Some(parent) = plist_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let data = format!(
      "{}\n{}\n<plist version=\"1.0\">\n  <dict>\n    <key>Label</key>\n    <string>{}</string>\n    <key>ProgramArguments</key>\n    <array>\n      <string>{}</string>\n    </array>\n    <key>RunAtLoad</key>\n    <true/>\n  </dict>\n</plist>\n",
      r#"<?xml version="1.0" encoding="UTF-8"?>"#,
      r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#,
      escape_plist_value(&self.app_name),
      escape_plist_value(&self.app_path.to_string_lossy()),
    );

        let mut file = fs::File::create(plist_path)?;
        file.write_all(data.as_bytes())?;
        Ok(())
    }

    fn remove_launch_agent(&self) -> Result<()> {
        let plist_path = self.plist_path()?;
        if plist_path.exists() {
            fs::remove_file(plist_path)?;
        }
        Ok(())
    }

    fn plist_path(&self) -> Result<PathBuf> {
        Ok(launch_agents_dir()?.join(format!("{}.plist", self.app_name)))
    }
}

#[cfg(target_os = "macos")]
fn launch_agents_dir() -> Result<PathBuf> {
    let home_dir = dirs::home_dir().ok_or(PasteLiteCoreError::HomeDirectoryUnavailable)?;
    Ok(home_dir.join("Library").join("LaunchAgents"))
}

#[cfg(target_os = "macos")]
fn escape_plist_value(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
