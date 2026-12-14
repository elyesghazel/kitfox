//! Minimal WebDriver BiDi transport: one WebSocket, commands multiplexed by id.
//!
//! Commands may be issued concurrently from several tasks (the recorder captures
//! frames while actions run). Events are ignored; kitfox polls instead.

use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

/// An error reported by the remote end (as opposed to a transport failure).
#[derive(Debug, Clone)]
pub struct BidiError {
    pub error: String,
    pub message: String,
}

impl std::fmt::Display for BidiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.error, self.message)
    }
}

impl std::error::Error for BidiError {}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, BidiError>>>>>;

pub struct Bidi {
    tx: mpsc::UnboundedSender<Message>,
    pending: Pending,
    next_id: AtomicU64,
    closed: Arc<std::sync::atomic::AtomicBool>,
    events: broadcast::Sender<Value>,
}

impl Bidi {
    /// Connect to `ws://<endpoint>/session`.
    pub async fn connect(endpoint: &str) -> Result<Self> {
        let url = format!("ws://{endpoint}/session");
        let cfg = WebSocketConfig::default().max_message_size(Some(256 << 20)).max_frame_size(Some(256 << 20));
        let (ws, _) =
            tokio_tungstenite::connect_async_with_config(url.as_str(), Some(cfg), true).await.map_err(|e| {
                let s = e.to_string();
                if s.contains("Connection refused") {
                    anyhow!(
                        "no browser is listening on {endpoint}. Start one with `kitfox launch`, \
                         or start Firefox with --remote-debugging-port and use `kitfox attach`"
                    )
                } else {
                    anyhow!("WebDriver BiDi handshake with {url} failed: {s}")
                }
            })?;
        let (mut sink, mut stream) = ws.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let pending: Pending = Arc::default();
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (events, _) = broadcast::channel::<Value>(256);
        let ev = events.clone();

        tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                if sink.send(m).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });

        let p = pending.clone();
        let c = closed.clone();
        tokio::spawn(async move {
            while let Some(msg) = stream.next().await {
                let text = match msg {
                    Ok(Message::Text(t)) => t,
                    Ok(Message::Close(_)) | Err(_) => break,
                    Ok(_) => continue,
                };
                let Ok(v) = serde_json::from_str::<Value>(text.as_str()) else {
                    continue;
                };
                let Some(id) = v.get("id").and_then(Value::as_u64) else {
                    if v.get("method").is_some() {
                        let _ = ev.send(v);
                    }
                    continue;
                };
                let Some(waiter) = p.lock().unwrap().remove(&id) else {
                    continue;
                };
                let res = if v.get("type").and_then(Value::as_str) == Some("error") {
                    Err(BidiError { error: str_field(&v, "error"), message: str_field(&v, "message") })
                } else {
                    Ok(v.get("result").cloned().unwrap_or(Value::Null))
                };
                let _ = waiter.send(res);
            }
            c.store(true, Ordering::SeqCst);
            // Fail everything still waiting.
            for (_, w) in p.lock().unwrap().drain() {
                let _ = w.send(Err(BidiError {
                    error: "connection closed".into(),
                    message: "the browser closed the BiDi connection".into(),
                }));
            }
        });

        Ok(Self { tx, pending, next_id: AtomicU64::new(1), closed, events })
    }

    /// Receive protocol events (after subscribing with `session.subscribe`).
    pub fn events(&self) -> broadcast::Receiver<Value> {
        self.events.subscribe()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Send a command and wait for its result (60 s default timeout).
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.call_timeout(method, params, Duration::from_secs(60)).await
    }

    pub async fn call_timeout(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        if self.is_closed() {
            bail!("the browser connection is closed (browser quit?). Run `kitfox stop` and launch again");
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (otx, orx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, otx);
        let msg = json!({ "id": id, "method": method, "params": params }).to_string();
        self.tx.send(Message::text(msg)).map_err(|_| anyhow!("BiDi connection writer is gone"))?;
        match tokio::time::timeout(timeout, orx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(e))) => Err(anyhow::Error::new(e)).with_context(|| format!("{method} failed")),
            Ok(Err(_)) => bail!("{method}: connection dropped"),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                bail!("{method} timed out after {:.0}s", timeout.as_secs_f64())
            }
        }
    }
}

fn str_field(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}
