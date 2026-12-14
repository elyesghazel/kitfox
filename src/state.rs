//! What `launch`/`attach` set up, read by later calls (auto-starting the daemon, `stop`).

use crate::paths;
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    pub endpoint: String,
    #[serde(default)]
    pub allow_remote: bool,
    /// Browser family name (firefox, zen, ...), when kitfox launched it.
    #[serde(default)]
    pub browser: Option<String>,
    #[serde(default)]
    pub binary: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub agent_profile: bool,
    /// PID of the browser kitfox launched (None when attached).
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub headless: bool,
    #[serde(default = "yes")]
    pub overlay: bool,
    #[serde(default)]
    pub viewport: Option<(u32, u32)>,
    #[serde(default)]
    pub dpr: Option<f64>,
    #[serde(default = "default_agent_name")]
    pub agent_name: String,
    #[serde(default)]
    pub start_url: Option<String>,
}

fn yes() -> bool {
    true
}

pub fn default_agent_name() -> String {
    "Claude".into()
}

impl State {
    pub fn load() -> Option<State> {
        let p = paths::state_path().ok()?;
        let s = std::fs::read_to_string(p).ok()?;
        serde_json::from_str(&s).ok()
    }

    pub fn save(&self) -> Result<()> {
        let p = paths::state_path()?;
        std::fs::write(p, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn remove() {
        if let Ok(p) = paths::state_path() {
            let _ = std::fs::remove_file(p);
        }
    }
}
