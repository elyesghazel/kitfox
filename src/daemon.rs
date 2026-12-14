//! The daemon owns the single BiDi session and serves CLI/MCP requests over a unix socket.
//!
//! Firefox allows one BiDi session per browser, and a client that dies without `session.end`
//! blocks the next one until the browser restarts. So one long-lived process holds the session,
//! ends it on shutdown, idle timeout and SIGTERM/SIGINT/SIGHUP, and the CLI stays a thin client.

use crate::backend::{Backend, ImageFormat, Realm};
use crate::bench::{self, BenchReport, ImageResult, TextResult, Timing};
use crate::firefox::FirefoxBackend;
use crate::protocol::{Request, Response};
use crate::record::{self, Frames};
use crate::snapshot::{self, Snapshot, SnapshotOpts, Target};
use crate::{keys, overlay, paths};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{SignalKind, signal};
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
pub struct Config {
    pub endpoint: String,
    pub overlay: bool,
    pub agent_name: String,
    pub viewport: Option<(u32, u32)>,
    pub dpr: Option<f64>,
    pub idle_timeout: Duration,
    /// The browser was launched with a start URL: wait for its tab before picking one.
    pub start_url: bool,
}

struct Shared {
    tab: String,
    overlay: bool,
    overlay_script: Option<String>,
    cursor: Option<(f64, f64)>,
}

struct Recording {
    stop: Arc<AtomicBool>,
    task: JoinHandle<Frames>,
    out: PathBuf,
    fps: u32,
}

pub struct Daemon<B: Backend> {
    b: B,
    cfg: Config,
    action: tokio::sync::Mutex<()>,
    shared: Mutex<Shared>,
    last_used: Mutex<Instant>,
    shutdown: tokio::sync::Notify,
    rec: tokio::sync::Mutex<Option<Recording>>,
}

pub async fn run(cfg: Config) -> Result<()> {
    let sock = paths::socket_path()?;
    if UnixStream::connect(&sock).await.is_ok() {
        bail!("a kitfox daemon is already running ({})", sock.display());
    }
    let _ = std::fs::remove_file(&sock);
    let backend = FirefoxBackend::connect(&cfg.endpoint).await?;
    let d = Arc::new(Daemon::new(backend, cfg));
    if let Err(e) = d.init().await {
        let _ = d.b.close().await;
        return Err(e);
    }
    let listener = UnixListener::bind(&sock).with_context(|| format!("binding {}", sock.display()))?;
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))?;
    eprintln!("kitfox daemon ready: {} -> {}", sock.display(), d.cfg.endpoint);

    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let mut hup = signal(SignalKind::hangup())?;
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    loop {
        tokio::select! {
            acc = listener.accept() => {
                if let Ok((s, _)) = acc {
                    let d = d.clone();
                    tokio::spawn(async move { d.serve(s).await });
                }
            }
            _ = term.recv() => { eprintln!("SIGTERM"); break; }
            _ = int.recv() => { eprintln!("SIGINT"); break; }
            _ = hup.recv() => { eprintln!("SIGHUP"); break; }
            _ = d.shutdown.notified() => { eprintln!("shutdown requested"); break; }
            _ = tick.tick() => {
                if !d.b.is_connected() {
                    eprintln!("browser connection closed");
                    break;
                }
                let idle = d.last_used.lock().unwrap().elapsed();
                if idle > d.cfg.idle_timeout && d.rec.lock().await.is_none() {
                    eprintln!("idle for {}s, ending session", idle.as_secs());
                    break;
                }
            }
        }
    }
    d.cleanup().await;
    let _ = std::fs::remove_file(&sock);
    Ok(())
}

fn clean_err(e: anyhow::Error) -> anyhow::Error {
    let s = format!("{e:#}");
    match s.find("kitfox: ") {
        Some(i) => anyhow!("{}", &s[i + 8..]),
        None => e,
    }
}

impl<B: Backend> Daemon<B> {
    pub fn new(b: B, cfg: Config) -> Self {
        let overlay = cfg.overlay;
        Self {
            b,
            cfg,
            action: tokio::sync::Mutex::new(()),
            shared: Mutex::new(Shared { tab: String::new(), overlay, overlay_script: None, cursor: None }),
            last_used: Mutex::new(Instant::now()),
            shutdown: tokio::sync::Notify::new(),
            rec: tokio::sync::Mutex::new(None),
        }
    }

    /// The tab a person would consider current: the visible one. Some browsers (Zen) keep
    /// hidden `about:blank` contexts around, so "first tab" is not good enough.
    async fn pick_tab(&self) -> Result<String> {
        let tabs = self.b.tabs().await?;
        let mut visible = Vec::new();
        for t in &tabs {
            if let Ok(v) = self.b.eval(&t.id, "return document.visibilityState", Realm::Page).await
                && v == "visible"
            {
                visible.push(t);
            }
        }
        let blank = |t: &&crate::backend::Tab| t.url == "about:blank";
        let pick = visible
            .iter()
            .copied()
            .find(|t| !blank(t))
            .or_else(|| tabs.iter().find(|t| !blank(t)))
            .or_else(|| visible.first().copied())
            .or(tabs.first());
        match pick {
            Some(t) => Ok(t.id.clone()),
            None => self.b.new_tab().await,
        }
    }

    /// After `launch --url`, the page's tab may appear a moment after the remote agent is up.
    async fn wait_for_start_page(&self) {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(10) {
            match self.b.tabs().await {
                Ok(tabs) if tabs.iter().any(|t| t.url != "about:blank") => return,
                Err(_) => return,
                _ => tokio::time::sleep(Duration::from_millis(150)).await,
            }
        }
    }

    async fn init(&self) -> Result<()> {
        if self.cfg.start_url {
            self.wait_for_start_page().await;
        }
        let tab = self.pick_tab().await?;
        self.shared.lock().unwrap().tab = tab.clone();
        if let Some((w, h)) = self.cfg.viewport {
            self.b.set_viewport(&tab, w, h, self.cfg.dpr).await.context("setting viewport")?;
        }
        if self.cfg.overlay {
            self.overlay_on(&tab).await?;
        }
        Ok(())
    }

    async fn cleanup(&self) {
        if self.rec.lock().await.is_some() {
            let _ = self.record_stop().await;
        }
        if self.b.is_connected() {
            let tab = self.tab();
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                self.b.eval(&tab, "if(globalThis.__kf)globalThis.__kf.destroy();", Realm::Isolated),
            )
            .await;
            match self.b.close().await {
                Ok(()) => eprintln!("session ended"),
                Err(e) => eprintln!("session.end failed: {e:#}"),
            }
        }
    }

    async fn serve(self: Arc<Self>, s: UnixStream) {
        let (r, mut w) = s.into_split();
        let mut lines = BufReader::new(r).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            *self.last_used.lock().unwrap() = Instant::now();
            let resp = match serde_json::from_str::<Request>(&line) {
                Ok(req) => match self.clone().handle(req).await {
                    Ok(v) => Response::ok(v),
                    Err(e) => Response::err(&e),
                },
                Err(e) => Response::err(&anyhow!("bad request: {e}")),
            };
            *self.last_used.lock().unwrap() = Instant::now();
            let mut out = serde_json::to_string(&resp).unwrap_or_else(|_| "{\"ok\":false}".into());
            out.push('\n');
            if w.write_all(out.as_bytes()).await.is_err() {
                break;
            }
        }
    }

    fn tab(&self) -> String {
        self.shared.lock().unwrap().tab.clone()
    }

    fn overlay_enabled(&self) -> bool {
        self.shared.lock().unwrap().overlay
    }

    /// Make sure the current tab still exists; fall back to the first one.
    async fn ensure_tab(&self) -> Result<String> {
        let tabs = self.b.tabs().await?;
        let cur = self.tab();
        if tabs.iter().any(|t| t.id == cur) {
            return Ok(cur);
        }
        let t = self.pick_tab().await?;
        self.shared.lock().unwrap().tab = t.clone();
        Ok(t)
    }

    async fn rt(&self, tab: &str, call: &str) -> Result<Value> {
        self.b.eval(tab, &snapshot::runtime_call(call), Realm::Isolated).await.map_err(clean_err)
    }

    /// Run overlay statements (no-op when the overlay is off; never fails the action).
    async fn ov(&self, tab: &str, calls: &str) {
        if !self.overlay_enabled() {
            return;
        }
        let _ = self.b.eval(tab, &overlay::call(&self.cfg.agent_name, calls), Realm::Isolated).await;
    }

    async fn overlay_on(&self, tab: &str) -> Result<()> {
        let id = self.b.add_init_script(&overlay::source(&self.cfg.agent_name, true), Realm::Isolated).await?;
        {
            let mut s = self.shared.lock().unwrap();
            s.overlay = true;
            s.overlay_script = Some(id);
        }
        self.ov(tab, "__k.start();").await;
        Ok(())
    }

    async fn overlay_off(&self, tab: &str) -> Result<()> {
        let id = {
            let mut s = self.shared.lock().unwrap();
            s.overlay = false;
            s.overlay_script.take()
        };
        if let Some(id) = id {
            self.b.remove_init_script(&id).await?;
        }
        let _ = self.b.eval(tab, "if(globalThis.__kf)globalThis.__kf.destroy();", Realm::Isolated).await;
        Ok(())
    }

    /// Glide the overlay cursor to (x, y) with a caption and highlight ring, then show a click.
    async fn ov_point(&self, tab: &str, caption: &str, x: f64, y: f64, rect: &Value, click: bool) {
        if !self.overlay_enabled() {
            return;
        }
        let from = self.shared.lock().unwrap().cursor;
        let set = from.map(|(fx, fy)| format!("__k.setPos({fx},{fy});")).unwrap_or_default();
        let calls = format!(
            "{set}__k.say({});__k.highlight({rect});await __k.moveTo({x},{y});{}",
            overlay::js_str(caption),
            if click { "await __k.click();" } else { "" }
        );
        self.ov(tab, &calls).await;
        self.shared.lock().unwrap().cursor = Some((x, y));
    }

    /// If the last action started a navigation, wait until the new document has loaded.
    async fn settle(&self, tab: &str, n0: (u64, u64), window: Duration) {
        let t0 = Instant::now();
        loop {
            if self.b.nav_counters(tab).0 > n0.0 {
                break;
            }
            if t0.elapsed() >= window {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let t1 = Instant::now();
        while t1.elapsed() < Duration::from_secs(20) {
            let c = self.b.nav_counters(tab);
            if c.1 - n0.1 >= c.0 - n0.0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn page_line(&self, tab: &str) -> (String, Value) {
        match self.rt(tab, "__kfrt.pageInfo()").await {
            Ok(v) => (format!("{} ({})", v["title"].as_str().unwrap_or(""), v["url"].as_str().unwrap_or("")), v),
            Err(_) => (String::from("(page loading)"), Value::Null),
        }
    }

    async fn handle(self: Arc<Self>, req: Request) -> Result<Value> {
        match req {
            Request::Status => self.status().await,
            Request::Shutdown => {
                self.shutdown.notify_one();
                Ok(json!({ "summary": "stopping" }))
            }
            Request::RecordStop => self.record_stop().await,
            Request::RecordStart { out, fps } => self.record_start(out, fps).await,
            other => {
                let _g = self.action.lock().await;
                let tab = self.ensure_tab().await?;
                self.act(&tab, other).await
            }
        }
    }

    async fn status(&self) -> Result<Value> {
        let tab = self.ensure_tab().await.unwrap_or_default();
        let (page, _) = self.page_line(&tab).await;
        let rec = self.rec.lock().await.as_ref().map(|r| r.out.display().to_string());
        Ok(json!({
            "endpoint": self.cfg.endpoint,
            "backend": self.b.name(),
            "pid": std::process::id(),
            "page": page,
            "overlay": self.overlay_enabled(),
            "recording": rec,
            "idle_timeout_s": self.cfg.idle_timeout.as_secs(),
            "idle_s": self.last_used.lock().unwrap().elapsed().as_secs(),
        }))
    }

    async fn act(&self, tab: &str, req: Request) -> Result<Value> {
        match req {
            Request::Tabs => {
                let cur = self.tab();
                let mut out = Vec::new();
                for (i, t) in self.b.tabs().await?.into_iter().enumerate() {
                    let title = self.b.eval(&t.id, "return document.title", Realm::Page).await.unwrap_or(Value::Null);
                    out.push(json!({ "index": i, "id": t.id, "url": t.url, "title": title, "current": t.id == cur }));
                }
                Ok(json!({ "tabs": out }))
            }
            Request::TabSelect { index } => {
                let tabs = self.b.tabs().await?;
                let t = tabs.get(index).ok_or_else(|| anyhow!("no tab {index} (have {})", tabs.len()))?;
                self.b.activate(&t.id).await?;
                self.shared.lock().unwrap().tab = t.id.clone();
                let (page, _) = self.page_line(&t.id).await;
                Ok(json!({ "summary": format!("tab {index}: {page}") }))
            }
            Request::TabNew { url } => {
                let id = self.b.new_tab().await?;
                self.shared.lock().unwrap().tab = id.clone();
                if let Some((w, h)) = self.cfg.viewport {
                    let _ = self.b.set_viewport(&id, w, h, self.cfg.dpr).await;
                }
                if let Some(u) = url {
                    self.b.navigate(&id, &normalize_url(&u), Duration::from_secs(30)).await?;
                }
                let (page, _) = self.page_line(&id).await;
                Ok(json!({ "summary": format!("new tab: {page}") }))
            }
            Request::TabClose { index } => {
                let tabs = self.b.tabs().await?;
                let t = tabs.get(index).ok_or_else(|| anyhow!("no tab {index} (have {})", tabs.len()))?;
                if tabs.len() == 1 {
                    bail!("refusing to close the last tab (that would quit the browser); use `kitfox stop`");
                }
                self.b.close_tab(&t.id).await?;
                let tab = self.ensure_tab().await?;
                let (page, _) = self.page_line(&tab).await;
                Ok(json!({ "summary": format!("closed tab {index}; current: {page}") }))
            }
            Request::Goto { url, timeout_ms } => {
                let url = normalize_url(&url);
                self.ov(tab, &format!("__k.say({});", overlay::js_str(&overlay::caption("open", &url)))).await;
                let t = Duration::from_millis(timeout_ms.unwrap_or(30_000));
                self.b.navigate(tab, &url, t).await?;
                let (page, info) = self.page_line(tab).await;
                Ok(json!({ "summary": format!("at {page}"), "page": info }))
            }
            Request::Back => {
                self.ov(tab, "__k.say('go back');").await;
                let n0 = self.b.nav_counters(tab);
                self.b.eval(tab, "history.back()", Realm::Page).await?;
                self.settle(tab, n0, Duration::from_millis(1500)).await;
                let (page, info) = self.page_line(tab).await;
                Ok(json!({ "summary": format!("back at {page}"), "page": info }))
            }
            Request::Snapshot(o) => self.snapshot(tab, &o).await,
            Request::Click { target, say } => {
                let t = Target::parse(&target)?;
                let loc = self.rt(tab, &format!("__kfrt.locate({})", t.to_js())).await?;
                let (x, y) = xy(&loc)?;
                let name = loc["name"].as_str().unwrap_or("").to_string();
                let label = if name.is_empty() { t.describe() } else { name.clone() };
                let cap = say.unwrap_or_else(|| overlay::caption("click", &label));
                self.ov_point(tab, &cap, x, y, &loc["rect"], true).await;
                let n0 = self.b.nav_counters(tab);
                self.b.click(tab, x, y).await?;
                self.ov(tab, "setTimeout(()=>__k.highlight(null),350);").await;
                self.settle(tab, n0, Duration::from_millis(400)).await;
                let (page, info) = self.page_line(tab).await;
                let role = loc["role"].as_str().unwrap_or(loc["tag"].as_str().unwrap_or("element"));
                Ok(json!({
                    "summary": format!("clicked {role} {} -> {page}", serde_json::to_string(&label)?),
                    "page": info,
                }))
            }
            Request::Type { target, text, submit, append, say } => {
                let t = Target::parse(&target)?;
                let loc = self.rt(tab, &format!("__kfrt.locate({})", t.to_js())).await?;
                let (x, y) = xy(&loc)?;
                let secret = loc["type"] == "password";
                let shown = if secret { "***".to_string() } else { text.clone() };
                if loc["tag"] == "select" {
                    let cap = say.unwrap_or_else(|| overlay::caption("select", &shown));
                    self.ov_point(tab, &cap, x, y, &loc["rect"], true).await;
                    let picked = self
                        .rt(tab, &format!("__kfrt.selectOption({}, {})", t.to_js(), overlay::js_str(&text)))
                        .await?;
                    self.ov(tab, "setTimeout(()=>__k.highlight(null),350);").await;
                    return Ok(json!({ "summary": format!("selected {picked} in {}", loc["name"]) }));
                }
                if loc["editable"] != true {
                    bail!(
                        "{} is a <{}>, not a text field. Use `click` for buttons and checkboxes",
                        t.describe(),
                        loc["tag"].as_str().unwrap_or("?")
                    );
                }
                let cap = say.unwrap_or_else(|| overlay::caption("type", &shown));
                self.ov_point(tab, &cap, x, y, &loc["rect"], true).await;
                self.b.click(tab, x, y).await?;
                self.rt(tab, &format!("__kfrt.prepareField({}, false)", t.to_js())).await?;
                if !append {
                    let sel = if cfg!(target_os = "macos") { "Meta+a" } else { "Control+a" };
                    let mut k = keys::parse_combo(sel)?;
                    k.extend(keys::parse_combo("Backspace")?);
                    self.b.keys(tab, &k).await?;
                }
                self.b.keys(tab, &keys::type_text(&text)).await?;
                self.ov(tab, "setTimeout(()=>__k.highlight(null),350);").await;
                let mut summary =
                    format!("typed {} into {}", serde_json::to_string(&shown)?, serde_json::to_string(&loc["name"])?);
                if submit {
                    let n0 = self.b.nav_counters(tab);
                    self.b.keys(tab, &keys::parse_combo("Enter")?).await?;
                    self.settle(tab, n0, Duration::from_millis(800)).await;
                    let (page, _) = self.page_line(tab).await;
                    summary.push_str(&format!(" and pressed Enter -> {page}"));
                }
                Ok(json!({ "summary": summary }))
            }
            Request::Press { keys: combos, say } => {
                if combos.is_empty() {
                    bail!("nothing to press");
                }
                let mut parsed = Vec::new();
                for c in &combos {
                    parsed.push((c.clone(), keys::parse_combo(c)?));
                }
                for (i, (c, k)) in parsed.iter().enumerate() {
                    let cap = match (&say, i) {
                        (Some(s), 0) => s.clone(),
                        _ => format!("press {c}"),
                    };
                    let hit = keys::arrow_name(c).map(|a| format!("__k.hit('{a}');")).unwrap_or_default();
                    self.ov(tab, &format!("__k.say({});{hit}", overlay::js_str(&cap))).await;
                    let n0 = self.b.nav_counters(tab);
                    self.b.keys(tab, k).await?;
                    let may_navigate = c.to_ascii_lowercase().contains("enter") || c.contains('+');
                    if may_navigate {
                        self.settle(tab, n0, Duration::from_millis(400)).await;
                    }
                }
                Ok(json!({ "summary": format!("pressed {}", combos.join(" ")) }))
            }
            Request::Scroll { dir, amount, target, say } => {
                let arg = match &target {
                    Some(t) => json!({ "target": Target::parse(t)?.to_js() }),
                    None => {
                        json!({ "dir": dir.clone().unwrap_or_else(|| "down".into()), "amount": amount })
                    }
                };
                let what = match &target {
                    Some(t) => format!("scroll to {t}"),
                    None => format!("scroll {}", dir.as_deref().unwrap_or("down")),
                };
                self.ov(tab, &format!("__k.say({});", overlay::js_str(&say.unwrap_or_else(|| what.clone())))).await;
                let v = self.rt(tab, &format!("__kfrt.scroll({arg})")).await?;
                Ok(json!({
                    "summary": format!("{what}: at {} of {}", v["sy"], (v["sh"].as_i64().unwrap_or(0) - v["vh"].as_i64().unwrap_or(0)).max(0)),
                    "page": v,
                }))
            }
            Request::Eval { js } => {
                let v = match self.b.eval(tab, &format!("return ({js}\n);"), Realm::Page).await {
                    Err(e) if format!("{e:#}").contains("SyntaxError") => self.b.eval(tab, &js, Realm::Page).await?,
                    other => other?,
                };
                Ok(json!({ "value": v }))
            }
            Request::Shot { out, full, jpeg_quality, inline } => {
                let fmt = match jpeg_quality {
                    Some(q) => ImageFormat::Jpeg(if q > 1.0 { q / 100.0 } else { q }),
                    None => ImageFormat::Png,
                };
                let bytes = self.b.screenshot(tab, fmt, full).await?;
                let (w, h) = record::image_size(&bytes).unwrap_or((0, 0));
                let tokens = bench::image_tokens(w, h);
                let mime = if matches!(fmt, ImageFormat::Png) { "image/png" } else { "image/jpeg" };
                if inline {
                    return Ok(json!({
                        "mime": mime, "width": w, "height": h, "bytes": bytes.len(), "tokens_est": tokens,
                        "data": base64::engine::general_purpose::STANDARD.encode(&bytes),
                    }));
                }
                let path = PathBuf::from(out.unwrap_or_else(|| format!("kitfox-shot.{}", fmt.ext())));
                std::fs::write(&path, &bytes).with_context(|| format!("writing {}", path.display()))?;
                Ok(json!({
                    "summary": format!("saved {} ({}x{}, {:.1} KB, ~{} image tokens est.)", path.display(), w, h, bytes.len() as f64 / 1024.0, tokens),
                    "path": path, "width": w, "height": h, "bytes": bytes.len(), "tokens_est": tokens,
                }))
            }
            Request::Wait { what, timeout_ms, gone } => {
                let (kind, q) = match (what.strip_prefix("css:"), what.strip_prefix("text:")) {
                    (Some(c), _) => ("css", c.trim()),
                    (_, Some(t)) => ("text", t.trim()),
                    _ => ("auto", what.as_str()),
                };
                let arg = json!({ "kind": kind, "q": q });
                let limit = Duration::from_millis(timeout_ms.unwrap_or(10_000));
                let t0 = Instant::now();
                loop {
                    if let Ok(v) = self.rt(tab, &format!("__kfrt.waitCheck({arg})")).await
                        && v["found"].as_bool() == Some(!gone)
                    {
                        return Ok(json!({
                            "summary": format!("{} {:?} after {} ms", if gone { "gone:" } else { "found" }, what, t0.elapsed().as_millis()),
                        }));
                    }
                    if t0.elapsed() > limit {
                        bail!(
                            "timed out after {:.1}s waiting for {:?}{}",
                            limit.as_secs_f64(),
                            what,
                            if gone { " to disappear" } else { "" }
                        );
                    }
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
            }
            Request::Say { text } => {
                if !self.overlay_enabled() {
                    return Ok(json!({ "summary": "overlay is off; nothing shown (kitfox overlay on)" }));
                }
                self.ov(tab, &format!("__k.say({});", overlay::js_str(&text))).await;
                Ok(json!({ "summary": format!("said {text:?}") }))
            }
            Request::Overlay { on } => {
                if on == self.overlay_enabled() {
                    return Ok(json!({ "summary": format!("overlay already {}", if on { "on" } else { "off" }) }));
                }
                if on {
                    self.overlay_on(tab).await?
                } else {
                    self.overlay_off(tab).await?
                }
                Ok(json!({ "summary": format!("overlay {}", if on { "on" } else { "off" }) }))
            }
            Request::Bench { n } => self.bench(tab, n.unwrap_or(10).clamp(1, 200)).await,
            Request::Status | Request::Shutdown | Request::RecordStart { .. } | Request::RecordStop => unreachable!(),
        }
    }

    async fn snapshot_raw(&self, tab: &str, viewport_only: bool, hrefs: bool) -> Result<Value> {
        self.rt(tab, &format!("__kfrt.snapshot({})", json!({ "viewportOnly": viewport_only, "hrefs": hrefs }))).await
    }

    async fn snapshot(&self, tab: &str, o: &SnapshotOpts) -> Result<Value> {
        let v = self.snapshot_raw(tab, o.viewport_only, o.hrefs).await?;
        if o.json {
            return Ok(v);
        }
        let s: Snapshot = serde_json::from_value(v).context("decoding snapshot")?;
        let text = snapshot::format_snapshot(&s, o.max_chars, o.viewport_only);
        Ok(json!({ "text": text, "chars": text.chars().count(), "refs": s.refs }))
    }

    async fn bench(&self, tab: &str, n: u32) -> Result<Value> {
        let mut vp = (Vec::new(), 0usize, 0usize, 0u32);
        let mut full = (Vec::new(), 0usize, 0usize, 0u32);
        let mut png = (Vec::new(), 0usize, (0u32, 0u32));
        let mut meta = (String::new(), String::new(), (0u32, 0u32), 0i64);
        // one warm-up round so the runtime is injected and caches are hot
        let _ = self.snapshot_raw(tab, false, false).await?;
        for _ in 0..n {
            for (viewport_only, acc) in [(true, &mut vp), (false, &mut full)] {
                let t = Instant::now();
                let s: Snapshot = serde_json::from_value(self.snapshot_raw(tab, viewport_only, false).await?)
                    .context("decoding snapshot")?;
                let text = snapshot::format_snapshot(&s, 0, viewport_only);
                acc.0.push(t.elapsed().as_secs_f64() * 1000.0);
                acc.1 = text.chars().count();
                acc.2 = text.len();
                acc.3 = s.refs;
                meta = (s.title.clone(), s.url.clone(), (s.vw, s.vh), s.sh);
            }
            let t = Instant::now();
            let b = self.b.screenshot(tab, ImageFormat::Png, false).await?;
            png.0.push(t.elapsed().as_secs_f64() * 1000.0);
            png.1 = b.len();
            png.2 = record::image_size(&b).unwrap_or((0, 0));
        }
        let r = BenchReport {
            title: meta.0,
            url: meta.1,
            runs: n,
            viewport: meta.2,
            page_height: meta.3,
            snapshot_viewport: TextResult { chars: vp.1, bytes: vp.2, refs: vp.3, timing: Timing::from_samples(vp.0) },
            snapshot_full: TextResult {
                chars: full.1,
                bytes: full.2,
                refs: full.3,
                timing: Timing::from_samples(full.0),
            },
            screenshot_png: ImageResult {
                bytes: png.1,
                width: png.2.0,
                height: png.2.1,
                timing: Timing::from_samples(png.0),
            },
        };
        Ok(serde_json::to_value(r)?)
    }

    async fn record_start(self: Arc<Self>, out: String, fps: Option<u32>) -> Result<Value> {
        let mut rec = self.rec.lock().await;
        if let Some(r) = rec.as_ref() {
            bail!("already recording to {}; run `kitfox record stop` first", r.out.display());
        }
        let fps = fps.unwrap_or(25).clamp(1, 60);
        let base = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("kitfox");
        let dir = base.join(format!("rec-{}-{}", std::process::id(), chrono_stamp()));
        std::fs::create_dir_all(&dir)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (d, s, frames_dir) = (self.clone(), stop.clone(), dir.clone());
        let task = tokio::spawn(async move {
            let t0 = Instant::now();
            let iv = record::frame_interval(fps);
            let mut next = Instant::now();
            let mut times = Vec::new();
            let mut i = 0u32;
            while !s.load(Ordering::SeqCst) {
                let ts = t0.elapsed().as_millis() as u64;
                let tab = d.tab();
                match d.b.screenshot(&tab, ImageFormat::Jpeg(0.85), false).await {
                    Ok(bytes) => {
                        let f = format!("f{i:06}.jpg");
                        if std::fs::write(frames_dir.join(&f), &bytes).is_ok() {
                            times.push((f, ts));
                            i += 1;
                        }
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                }
                next += iv;
                let now = Instant::now();
                if next > now {
                    tokio::time::sleep(next - now).await;
                } else {
                    next = now;
                }
            }
            Frames { dir: frames_dir, times_ms: times }
        });
        let out = PathBuf::from(out);
        *rec = Some(Recording { stop, task, out: out.clone(), fps });
        Ok(json!({ "summary": format!("recording at {fps} fps -> {} (run `kitfox record stop`)", out.display()) }))
    }

    async fn record_stop(&self) -> Result<Value> {
        let Some(r) = self.rec.lock().await.take() else {
            bail!("not recording");
        };
        r.stop.store(true, Ordering::SeqCst);
        let frames = r.task.await.map_err(|e| anyhow!("recorder task failed: {e}"))?;
        let n = frames.times_ms.len();
        let secs = frames.duration_s();
        if !record::ffmpeg_available() {
            return Ok(json!({
                "summary": format!("captured {n} frames ({secs:.1}s) in {}; ffmpeg not found, so no mp4 was written", frames.dir.display()),
                "frames_dir": frames.dir,
            }));
        }
        record::encode(&frames, &r.out, r.fps).await?;
        let _ = std::fs::remove_dir_all(&frames.dir);
        let size = std::fs::metadata(&r.out).map(|m| m.len()).unwrap_or(0);
        Ok(json!({
            "summary": format!("wrote {} ({n} frames, {secs:.1}s, {:.0} KB)", r.out.display(), size as f64 / 1024.0),
            "path": r.out, "frames": n, "seconds": secs, "bytes": size,
        }))
    }
}

fn xy(loc: &Value) -> Result<(f64, f64)> {
    match (loc["x"].as_f64(), loc["y"].as_f64()) {
        (Some(x), Some(y)) => Ok((x, y)),
        _ => bail!("could not locate the element on screen"),
    }
}

fn chrono_stamp() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Add a scheme when missing: http for localhost/loopback, https otherwise.
pub fn normalize_url(u: &str) -> String {
    let u = u.trim();
    if u.contains("://") || u.starts_with("about:") || u.starts_with("data:") || u.starts_with("file:") {
        return u.to_string();
    }
    let host = u.split(['/', ':']).next().unwrap_or("");
    if host == "localhost" || host.starts_with("127.") || host == "[" || u.starts_with("[::1]") {
        format!("http://{u}")
    } else {
        format!("https://{u}")
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_url;

    #[test]
    fn urls() {
        assert_eq!(normalize_url("example.com"), "https://example.com");
        assert_eq!(normalize_url("localhost:8048/x"), "http://localhost:8048/x");
        assert_eq!(normalize_url("127.0.0.1:8048"), "http://127.0.0.1:8048");
        assert_eq!(normalize_url("http://a.b"), "http://a.b");
        assert_eq!(normalize_url("about:blank"), "about:blank");
    }
}
