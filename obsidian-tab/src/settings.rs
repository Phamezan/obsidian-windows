use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct UserSettings {
    pub current_monitor_only: bool,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            current_monitor_only: false,
        }
    }
}

impl UserSettings {
    fn path() -> PathBuf {
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home)
            .join(".config")
            .join("obsidian-tab")
            .join("settings.json")
    }

    pub fn load() -> Self {
        let p = Self::path();
        if let Ok(text) = fs::read_to_string(p) {
            let mon_only = text.contains("\"CurrentMonitorOnly\": true")
                || text.contains("\"CurrentMonitorOnly\":true");
            return Self {
                current_monitor_only: mon_only,
            };
        }
        Self::default()
    }

    pub fn save(&self) {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = format!(
            "{{\n  \"CurrentMonitorOnly\": {}\n}}\n",
            if self.current_monitor_only {
                "true"
            } else {
                "false"
            }
        );
        let _ = fs::write(p, body);
    }
}
