//! `kitfox mcp`: a stdio MCP server (newline-delimited JSON-RPC 2.0) exposing the same
//! operations as the CLI. Each tool call goes through the daemon, which is started on demand.

use crate::client::{self, AutoStart};
use crate::control::{self, LaunchArgs};
use crate::protocol::Request;
use crate::snapshot::{SnapshotOpts, default_max_chars};
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const PROTOCOL_VERSION: &str = "2025-06-18";

const INSTRUCTIONS: &str = "kitfox drives a Firefox-family browser. Typical loop: launch (once), goto, \
snapshot, then click/type using the @eN refs from the latest snapshot, and snapshot again. Prefer snapshot \
over screenshot: it is text, far cheaper in tokens, and gives you refs. Refs reset on every snapshot and navigation.";

fn tool(name: &str, desc: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": desc,
        "inputSchema": { "type": "object", "properties": props, "required": required },
    })
}

pub fn tools() -> Vec<Value> {
    let say = json!({ "type": "string", "description": "caption to show in the overlay instead of the automatic one" });
    vec![
        tool(
            "launch",
            "Launch a Firefox-family browser with remote debugging (default: a dedicated agent profile) and start the session.",
            json!({
                "browser": { "type": "string", "enum": ["auto", "firefox", "zen", "librewolf", "floorp"] },
                "profile": { "type": "string", "description": "name of an existing browser profile (see `kitfox profiles`); omit for the agent profile" },
                "url": { "type": "string" },
                "headless": { "type": "boolean" },
                "viewport": { "type": "string", "description": "WxH, e.g. 1280x800" },
            }),
            &[],
        ),
        tool("status", "Show the session: endpoint, current page, overlay, recording.", json!({}), &[]),
        tool("stop", "End the session and close the browser kitfox launched.", json!({}), &[]),
        tool("tabs", "List tabs.", json!({}), &[]),
        tool(
            "select_tab",
            "Switch to tab by index (from tabs).",
            json!({ "index": { "type": "integer" } }),
            &["index"],
        ),
        tool(
            "goto",
            "Open a URL in the current tab and wait for it to load.",
            json!({ "url": { "type": "string" } }),
            &["url"],
        ),
        tool("back", "Go back in history.", json!({}), &[]),
        tool(
            "snapshot",
            "Compact text snapshot of the page: headings, text, and interactive elements with @eN refs for click/type.",
            json!({
                "viewport_only": { "type": "boolean", "description": "only what is on screen" },
                "max_chars": { "type": "integer", "description": "cap on output size (default 8000, 0 = none)" },
            "hrefs": { "type": "boolean", "description": "show every link target in full" },
            }),
            &[],
        ),
        tool(
            "click",
            "Click an element: @eN ref from the latest snapshot, a CSS selector, or visible text.",
            json!({
                "target": { "type": "string" }, "say": say,
            }),
            &["target"],
        ),
        tool(
            "type",
            "Type text into a field (replaces its content unless append). For <select>, picks the option with that text.",
            json!({
                "target": { "type": "string" }, "text": { "type": "string" },
                "submit": { "type": "boolean", "description": "press Enter afterwards" },
                "append": { "type": "boolean" }, "say": say,
            }),
            &["target", "text"],
        ),
        tool(
            "press",
            "Press keys or combos, e.g. [\"Enter\"], [\"Control+a\", \"Backspace\"], [\"ArrowDown\"].",
            json!({
                "keys": { "type": "array", "items": { "type": "string" } }, "say": say,
            }),
            &["keys"],
        ),
        tool(
            "scroll",
            "Scroll the page (up, down, top, bottom) or bring a target into view.",
            json!({
                "direction": { "type": "string", "enum": ["up", "down", "top", "bottom", "left", "right"] },
                "amount": { "type": "integer", "description": "pixels (default 80% of the viewport)" },
                "target": { "type": "string" },
            }),
            &[],
        ),
        tool(
            "eval",
            "Evaluate JavaScript in the page and return the JSON result. Use `return` for statement bodies.",
            json!({
                "js": { "type": "string" },
            }),
            &["js"],
        ),
        tool(
            "screenshot",
            "PNG screenshot of the viewport. Costs far more tokens than snapshot; use only when pixels matter.",
            json!({
                "full_page": { "type": "boolean" },
            }),
            &[],
        ),
        tool(
            "wait",
            "Wait until text or a CSS selector (prefix css: or text:) appears, or disappears with gone=true.",
            json!({
                "what": { "type": "string" }, "timeout_ms": { "type": "integer" }, "gone": { "type": "boolean" },
            }),
            &["what"],
        ),
        tool(
            "say",
            "Show a caption in the overlay (for people watching).",
            json!({ "text": { "type": "string" } }),
            &["text"],
        ),
    ]
}

fn s(a: &Value, k: &str) -> Option<String> {
    a.get(k).and_then(Value::as_str).map(str::to_string)
}

fn b(a: &Value, k: &str) -> bool {
    a.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn req_s(a: &Value, k: &str) -> Result<String> {
    s(a, k).ok_or_else(|| anyhow!("missing argument {k:?}"))
}

pub fn to_request(name: &str, a: &Value) -> Result<Request> {
    Ok(match name {
        "status" => Request::Status,
        "tabs" => Request::Tabs,
        "select_tab" => Request::TabSelect {
            index: a.get("index").and_then(Value::as_u64).ok_or_else(|| anyhow!("missing index"))? as usize,
        },
        "goto" => Request::Goto { url: req_s(a, "url")?, timeout_ms: None },
        "back" => Request::Back,
        "snapshot" => Request::Snapshot(SnapshotOpts {
            viewport_only: b(a, "viewport_only"),
            max_chars: a.get("max_chars").and_then(Value::as_u64).map(|v| v as usize).unwrap_or_else(default_max_chars),
            json: false,
            hrefs: b(a, "hrefs"),
        }),
        "click" => Request::Click { target: req_s(a, "target")?, say: s(a, "say") },
        "type" => Request::Type {
            target: req_s(a, "target")?,
            text: req_s(a, "text")?,
            submit: b(a, "submit"),
            append: b(a, "append"),
            say: s(a, "say"),
        },
        "press" => Request::Press {
            keys: a
                .get("keys")
                .and_then(Value::as_array)
                .map(|v| v.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .or_else(|| s(a, "keys").map(|k| vec![k]))
                .ok_or_else(|| anyhow!("missing keys"))?,
            say: s(a, "say"),
        },
        "scroll" => Request::Scroll {
            dir: s(a, "direction"),
            amount: a.get("amount").and_then(Value::as_u64).map(|v| v as u32),
            target: s(a, "target"),
            say: None,
        },
        "eval" => Request::Eval { js: req_s(a, "js")? },
        "screenshot" => Request::Shot { out: None, full: b(a, "full_page"), jpeg_quality: None, inline: true },
        "wait" => Request::Wait {
            what: req_s(a, "what")?,
            timeout_ms: a.get("timeout_ms").and_then(Value::as_u64),
            gone: b(a, "gone"),
        },
        "say" => Request::Say { text: req_s(a, "text")? },
        other => return Err(anyhow!("unknown tool {other:?}")),
    })
}

/// Render daemon data as MCP content blocks.
fn content(name: &str, data: Value) -> Value {
    if name == "screenshot"
        && let Some(d) = data.get("data").and_then(Value::as_str)
    {
        return json!([
            { "type": "image", "data": d, "mimeType": data["mime"] },
            { "type": "text", "text": format!("{}x{} screenshot, ~{} image tokens (estimate)", data["width"], data["height"], data["tokens_est"]) },
        ]);
    }
    let text = if let Some(t) = data.get("text").and_then(Value::as_str) {
        t.to_string()
    } else if let Some(t) = data.get("summary").and_then(Value::as_str) {
        t.to_string()
    } else if let Some(v) = data.get("value") {
        serde_json::to_string_pretty(v).unwrap_or_default()
    } else {
        serde_json::to_string_pretty(&data).unwrap_or_default()
    };
    json!([{ "type": "text", "text": text }])
}

async fn call_tool(name: &str, a: &Value) -> Result<Value> {
    match name {
        "launch" => {
            let browser = match s(a, "browser").as_deref() {
                None | Some("auto") => None,
                Some(k) => Some(k.parse()?),
            };
            let headless = b(a, "headless");
            let msg = control::launch(LaunchArgs {
                browser,
                profile: s(a, "profile"),
                url: s(a, "url"),
                headless,
                port: 9222,
                viewport: s(a, "viewport").map(|v| control::parse_viewport(&v)).transpose()?,
                overlay: control::overlay_env(),
                ..Default::default()
            })
            .await?;
            Ok(json!([{ "type": "text", "text": msg }]))
        }
        "stop" => Ok(json!([{ "type": "text", "text": control::stop(false).await? }])),
        _ => {
            let req = to_request(name, a)?;
            let mut c =
                client::connect_or_start(&AutoStart { overlay: control::overlay_env(), ..Default::default() }).await?;
            Ok(content(name, c.call(&req).await?))
        }
    }
}

async fn dispatch(method: &str, params: &Value) -> std::result::Result<Value, (i64, String)> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL_VERSION),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "kitfox", "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS,
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).ok_or((-32602, "missing tool name".to_string()))?;
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            Ok(match call_tool(name, &args).await {
                Ok(content) => json!({ "content": content, "isError": false }),
                Err(e) => {
                    json!({ "content": [{ "type": "text", "text": format!("{e:#}") }], "isError": true })
                }
            })
        }
        _ => Err((-32601, format!("method not found: {method}"))),
    }
}

pub async fn serve() -> Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let r = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {e}") } });
                out.write_all(format!("{r}\n").as_bytes()).await?;
                out.flush().await?;
                continue;
            }
        };
        let Some(id) = msg.get("id").cloned() else {
            continue; // notification (e.g. notifications/initialized)
        };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let r = match dispatch(method, &params).await {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
            }
        };
        out.write_all(format!("{r}\n").as_bytes()).await?;
        out.flush().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn initialize_and_list() {
        let r = dispatch("initialize", &json!({ "protocolVersion": "2025-03-26" })).await.unwrap();
        assert_eq!(r["protocolVersion"], "2025-03-26");
        assert_eq!(r["serverInfo"]["name"], "kitfox");
        let t = dispatch("tools/list", &json!({})).await.unwrap();
        let names: Vec<&str> = t["tools"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"snapshot") && names.contains(&"click"));
        assert_eq!(dispatch("nope", &json!({})).await.unwrap_err().0, -32601);
    }

    #[test]
    fn tool_args_map_to_requests() {
        match to_request("type", &json!({ "target": "@e2", "text": "hi", "submit": true })).unwrap() {
            Request::Type { target, text, submit, append, .. } => {
                assert_eq!((target.as_str(), text.as_str(), submit, append), ("@e2", "hi", true, false));
            }
            _ => panic!(),
        }
        assert!(to_request("click", &json!({})).is_err());
        assert!(matches!(to_request("press", &json!({ "keys": "Enter" })).unwrap(), Request::Press { .. }));
    }
}
