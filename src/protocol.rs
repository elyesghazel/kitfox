//! Daemon wire protocol: one JSON object per line over a unix socket.

use crate::snapshot::SnapshotOpts;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Status,
    Shutdown,
    Tabs,
    TabSelect {
        index: usize,
    },
    TabNew {
        url: Option<String>,
    },
    TabClose {
        index: usize,
    },
    Goto {
        url: String,
        #[serde(default)]
        timeout_ms: Option<u64>,
    },
    Back,
    Snapshot(SnapshotOpts),
    Click {
        target: String,
        #[serde(default)]
        say: Option<String>,
    },
    Type {
        target: String,
        text: String,
        #[serde(default)]
        submit: bool,
        #[serde(default)]
        append: bool,
        #[serde(default)]
        say: Option<String>,
    },
    Press {
        keys: Vec<String>,
        #[serde(default)]
        say: Option<String>,
    },
    Scroll {
        #[serde(default)]
        dir: Option<String>,
        #[serde(default)]
        amount: Option<u32>,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        say: Option<String>,
    },
    Eval {
        js: String,
    },
    Shot {
        #[serde(default)]
        out: Option<String>,
        #[serde(default)]
        full: bool,
        #[serde(default)]
        jpeg_quality: Option<f32>,
        /// Return base64 data instead of writing a file (used by MCP).
        #[serde(default)]
        inline: bool,
    },
    Wait {
        what: String,
        #[serde(default)]
        timeout_ms: Option<u64>,
        #[serde(default)]
        gone: bool,
    },
    Say {
        text: String,
    },
    Overlay {
        on: bool,
    },
    RecordStart {
        out: String,
        #[serde(default)]
        fps: Option<u32>,
    },
    RecordStop,
    Bench {
        #[serde(default)]
        n: Option<u32>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok(data: Value) -> Self {
        Self { ok: true, data: Some(data), error: None }
    }
    pub fn err(e: &anyhow::Error) -> Self {
        Self { ok: false, data: None, error: Some(format!("{e:#}")) }
    }
}
