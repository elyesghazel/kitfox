//! `Backend` over WebDriver BiDi, for Firefox and its forks (Zen, LibreWolf, Floorp).

use crate::backend::{Backend, ImageFormat, KeyAction, Realm, Tab};
use crate::bidi::Bidi;
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SANDBOX: &str = "kitfox";

type NavMap = Arc<Mutex<HashMap<String, (u64, u64)>>>;

pub struct FirefoxBackend {
    bidi: Bidi,
    nav: NavMap,
}

impl FirefoxBackend {
    /// Connect and create the (single) BiDi session.
    pub async fn connect(endpoint: &str) -> Result<Self> {
        let bidi = Bidi::connect(endpoint).await?;
        match bidi.call("session.new", json!({ "capabilities": {} })).await {
            Ok(_) => {
                let nav: NavMap = Arc::default();
                let mut rx = bidi.events();
                let n = nav.clone();
                tokio::spawn(async move {
                    while let Ok(ev) = rx.recv().await {
                        let (Some(m), Some(ctx)) = (ev["method"].as_str(), ev["params"]["context"].as_str()) else {
                            continue;
                        };
                        let mut map = n.lock().unwrap();
                        let e = map.entry(ctx.to_string()).or_default();
                        match m {
                            "browsingContext.navigationStarted" => e.0 += 1,
                            "browsingContext.load" => e.1 += 1,
                            _ => {}
                        }
                    }
                });
                bidi.call(
                    "session.subscribe",
                    json!({ "events": ["browsingContext.navigationStarted", "browsingContext.load"] }),
                )
                .await?;
                Ok(Self { bidi, nav })
            }
            Err(e) => {
                let s = format!("{e:#}");
                if s.contains("session not created") || s.contains("Maximum number of active sessions") {
                    bail!(
                        "another WebDriver BiDi session is already active on {endpoint}. \
                         Firefox allows only one. Run `kitfox stop`, or restart the browser \
                         if the other client crashed without ending its session ({s})"
                    )
                }
                Err(e)
            }
        }
    }

    fn target(tab: &str, realm: Realm) -> Value {
        match realm {
            Realm::Page => json!({ "context": tab }),
            Realm::Isolated => json!({ "context": tab, "sandbox": SANDBOX }),
        }
    }
}

impl Backend for FirefoxBackend {
    fn name(&self) -> &'static str {
        "firefox-bidi"
    }

    async fn tabs(&self) -> Result<Vec<Tab>> {
        let r = self.bidi.call("browsingContext.getTree", json!({ "maxDepth": 0 })).await?;
        let list = r["contexts"].as_array().cloned().unwrap_or_default();
        Ok(list
            .iter()
            .map(|c| Tab {
                id: c["context"].as_str().unwrap_or_default().to_string(),
                url: c["url"].as_str().unwrap_or_default().to_string(),
            })
            .collect())
    }

    async fn new_tab(&self) -> Result<String> {
        let r = self.bidi.call("browsingContext.create", json!({ "type": "tab" })).await?;
        r["context"].as_str().map(str::to_string).context("browsingContext.create returned no context")
    }

    async fn close_tab(&self, tab: &str) -> Result<()> {
        self.bidi.call("browsingContext.close", json!({ "context": tab })).await?;
        Ok(())
    }

    async fn activate(&self, tab: &str) -> Result<()> {
        self.bidi.call("browsingContext.activate", json!({ "context": tab })).await?;
        Ok(())
    }

    async fn navigate(&self, tab: &str, url: &str, timeout: Duration) -> Result<String> {
        let r = self
            .bidi
            .call_timeout(
                "browsingContext.navigate",
                json!({ "context": tab, "url": url, "wait": "complete" }),
                timeout,
            )
            .await?;
        Ok(r["url"].as_str().unwrap_or(url).to_string())
    }

    async fn eval(&self, tab: &str, body: &str, realm: Realm) -> Result<Value> {
        let expression = format!("(async()=>{{{body}\n}})().then(v=>JSON.stringify(v===undefined?null:v))");
        let r = self
            .bidi
            .call(
                "script.evaluate",
                json!({
                    "expression": expression,
                    "target": Self::target(tab, realm),
                    "awaitPromise": true,
                    "resultOwnership": "none",
                }),
            )
            .await?;
        if r["type"] == "exception" {
            let text = r["exceptionDetails"]["text"].as_str().unwrap_or("unknown JavaScript error");
            return Err(anyhow!("{text}"));
        }
        match r["result"]["value"].as_str() {
            Some(s) => serde_json::from_str(s).context("evaluated value was not JSON"),
            None => Ok(Value::Null),
        }
    }

    async fn click(&self, tab: &str, x: f64, y: f64) -> Result<()> {
        let (x, y) = (x.round().max(0.0) as i64, y.round().max(0.0) as i64);
        self.bidi
            .call(
                "input.performActions",
                json!({
                    "context": tab,
                    "actions": [{
                        "type": "pointer", "id": "kitfox-mouse",
                        "parameters": { "pointerType": "mouse" },
                        "actions": [
                            { "type": "pointerMove", "x": x, "y": y, "origin": "viewport" },
                            { "type": "pointerDown", "button": 0 },
                            { "type": "pointerUp", "button": 0 }
                        ]
                    }]
                }),
            )
            .await?;
        Ok(())
    }

    async fn keys(&self, tab: &str, keys: &[KeyAction]) -> Result<()> {
        let actions: Vec<Value> = keys
            .iter()
            .map(|k| match k {
                KeyAction::Down(v) => json!({ "type": "keyDown", "value": v }),
                KeyAction::Up(v) => json!({ "type": "keyUp", "value": v }),
            })
            .collect();
        self.bidi
            .call(
                "input.performActions",
                json!({
                    "context": tab,
                    "actions": [{ "type": "key", "id": "kitfox-keyboard", "actions": actions }]
                }),
            )
            .await?;
        Ok(())
    }

    async fn screenshot(&self, tab: &str, format: ImageFormat, full_page: bool) -> Result<Vec<u8>> {
        let mut params = json!({
            "context": tab,
            "origin": if full_page { "document" } else { "viewport" },
        });
        if let ImageFormat::Jpeg(q) = format {
            params["format"] = json!({ "type": "image/jpeg", "quality": q.clamp(0.0, 1.0) });
        }
        let r = self.bidi.call("browsingContext.captureScreenshot", params).await?;
        let data = r["data"].as_str().context("captureScreenshot returned no data")?;
        Ok(base64::engine::general_purpose::STANDARD.decode(data)?)
    }

    async fn set_viewport(&self, tab: &str, width: u32, height: u32, dpr: Option<f64>) -> Result<()> {
        let mut params = json!({ "context": tab, "viewport": { "width": width, "height": height } });
        if let Some(d) = dpr {
            params["devicePixelRatio"] = json!(d);
        }
        self.bidi.call("browsingContext.setViewport", params).await?;
        Ok(())
    }

    async fn add_init_script(&self, source: &str, realm: Realm) -> Result<String> {
        let mut params = json!({ "functionDeclaration": format!("() => {{\n{source}\n}}") });
        if realm == Realm::Isolated {
            params["sandbox"] = json!(SANDBOX);
        }
        let r = self.bidi.call("script.addPreloadScript", params).await?;
        Ok(r["script"].as_str().unwrap_or_default().to_string())
    }

    async fn remove_init_script(&self, id: &str) -> Result<()> {
        self.bidi.call("script.removePreloadScript", json!({ "script": id })).await?;
        Ok(())
    }

    fn nav_counters(&self, tab: &str) -> (u64, u64) {
        self.nav.lock().unwrap().get(tab).copied().unwrap_or_default()
    }

    async fn close(&self) -> Result<()> {
        if !self.bidi.is_closed() {
            self.bidi.call_timeout("session.end", json!({}), Duration::from_secs(5)).await?;
        }
        Ok(())
    }

    fn is_connected(&self) -> bool {
        !self.bidi.is_closed()
    }
}
