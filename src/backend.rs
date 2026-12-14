//! The browser-protocol boundary.
//!
//! Everything above this trait (CLI, daemon, snapshot, overlay, MCP) is protocol-agnostic.
//! `firefox::FirefoxBackend` implements it over WebDriver BiDi. A Chromium backend would
//! implement the same operations over CDP:
//!
//! | operation        | BiDi (Firefox)                       | CDP (Chromium, not implemented)              |
//! |------------------|--------------------------------------|----------------------------------------------|
//! | `eval` isolated  | `script.evaluate` + `sandbox`        | `Page.createIsolatedWorld` + `Runtime.evaluate` |
//! | `add_init_script`| `script.addPreloadScript`            | `Page.addScriptToEvaluateOnNewDocument`      |
//! | `click`          | `input.performActions` (pointer)     | `Input.dispatchMouseEvent`                   |
//! | `keys`           | `input.performActions` (key)         | `Input.dispatchKeyEvent`                     |
//! | `screenshot`     | `browsingContext.captureScreenshot`  | `Page.captureScreenshot`                     |
//! | `set_viewport`   | `browsingContext.setViewport`        | `Emulation.setDeviceMetricsOverride`         |

use anyhow::Result;
use serde::Serialize;
use serde_json::Value;
use std::future::Future;
use std::time::Duration;

/// Which JavaScript world code runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Realm {
    /// The page's own world: sees page globals (used for user `eval`).
    Page,
    /// An isolated world sharing the DOM but not JS globals with the page.
    /// kitfox's snapshot runtime, ref map and overlay live here, invisible to page scripts.
    Isolated,
}

#[derive(Debug, Clone, Serialize)]
pub struct Tab {
    pub id: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy)]
pub enum ImageFormat {
    Png,
    /// JPEG with quality 0.0..=1.0
    Jpeg(f32),
}

impl ImageFormat {
    pub fn ext(&self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg(_) => "jpg",
        }
    }
}

/// One step of keyboard input. Key values follow the W3C WebDriver convention
/// (a single character, or a code point in U+E000..U+E05D for named keys).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    Down(String),
    Up(String),
}

pub trait Backend: Send + Sync + 'static {
    fn name(&self) -> &'static str;

    fn tabs(&self) -> impl Future<Output = Result<Vec<Tab>>> + Send;
    fn new_tab(&self) -> impl Future<Output = Result<String>> + Send;
    fn close_tab(&self, tab: &str) -> impl Future<Output = Result<()>> + Send;
    fn activate(&self, tab: &str) -> impl Future<Output = Result<()>> + Send;

    /// Navigate and wait for the load event. Returns the final URL.
    fn navigate(&self, tab: &str, url: &str, timeout: Duration) -> impl Future<Output = Result<String>> + Send;

    /// Run `body` as the body of an async function and return its JSON-serialised result.
    fn eval(&self, tab: &str, body: &str, realm: Realm) -> impl Future<Output = Result<Value>> + Send;

    /// Left click at viewport CSS-pixel coordinates.
    fn click(&self, tab: &str, x: f64, y: f64) -> impl Future<Output = Result<()>> + Send;

    fn keys(&self, tab: &str, keys: &[KeyAction]) -> impl Future<Output = Result<()>> + Send;

    fn screenshot(
        &self,
        tab: &str,
        format: ImageFormat,
        full_page: bool,
    ) -> impl Future<Output = Result<Vec<u8>>> + Send;

    fn set_viewport(
        &self,
        tab: &str,
        width: u32,
        height: u32,
        dpr: Option<f64>,
    ) -> impl Future<Output = Result<()>> + Send;

    /// Install a script that runs in every new document before page scripts. Returns an id.
    fn add_init_script(&self, source: &str, realm: Realm) -> impl Future<Output = Result<String>> + Send;

    fn remove_init_script(&self, id: &str) -> impl Future<Output = Result<()>> + Send;

    /// Monotonic counters of (navigations started, documents loaded) in a tab, used to wait
    /// for navigations an action may have triggered.
    fn nav_counters(&self, tab: &str) -> (u64, u64);

    /// End the protocol session cleanly (the browser keeps running).
    fn close(&self) -> impl Future<Output = Result<()>> + Send;

    fn is_connected(&self) -> bool;
}
