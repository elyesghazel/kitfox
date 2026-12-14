//! Thin client for the daemon socket, with daemon auto-start.

use crate::protocol::{Request, Response};
use crate::state::State;
use crate::{browser, paths};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

pub const DEFAULT_ENDPOINT: &str = "127.0.0.1:9222";

pub struct Client {
    r: tokio::io::Lines<BufReader<OwnedReadHalf>>,
    w: OwnedWriteHalf,
}

impl Client {
    /// Connect to a running daemon.
    pub async fn connect() -> Result<Self> {
        let sock = paths::socket_path()?;
        let s = UnixStream::connect(&sock)
            .await
            .map_err(|_| anyhow!("kitfox is not running. Start a browser with `kitfox launch` (or `kitfox attach`)"))?;
        let (r, w) = s.into_split();
        Ok(Self { r: BufReader::new(r).lines(), w })
    }

    /// Send one request and return its `data`, or the daemon's error.
    pub async fn call(&mut self, req: &Request) -> Result<Value> {
        let mut line = serde_json::to_string(req)?;
        line.push('\n');
        self.w.write_all(line.as_bytes()).await.context("writing to daemon")?;
        let resp = self
            .r
            .next_line()
            .await?
            .ok_or_else(|| anyhow!("the daemon closed the connection (see {})", log_hint()))?;
        let resp: Response = serde_json::from_str(&resp).context("bad daemon response")?;
        if resp.ok {
            Ok(resp.data.unwrap_or(Value::Null))
        } else {
            bail!("{}", resp.error.unwrap_or_else(|| "unknown error".into()))
        }
    }
}

fn log_hint() -> String {
    paths::daemon_log().map(|p| p.display().to_string()).unwrap_or_default()
}

pub async fn daemon_running() -> bool {
    match paths::socket_path() {
        Ok(p) => UnixStream::connect(p).await.is_ok(),
        Err(_) => false,
    }
}

/// Refuse non-loopback endpoints unless explicitly allowed: a BiDi endpoint is full browser control.
pub fn check_endpoint(ep: &str, allow_remote: bool) -> Result<String> {
    let ep = ep.trim().trim_start_matches("ws://").trim_end_matches("/session").trim_end_matches('/');
    let (host, port) = match ep.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, p),
        _ => bail!("endpoint {ep:?} must look like host:port (e.g. 127.0.0.1:9222)"),
    };
    port.parse::<u16>().map_err(|_| anyhow!("bad port in {ep:?}"))?;
    let h = host.trim_start_matches('[').trim_end_matches(']');
    let loopback = h == "localhost" || h.parse::<std::net::IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false);
    if !loopback && !allow_remote {
        bail!(
            "refusing non-loopback endpoint {ep}: a WebDriver BiDi endpoint gives full control of the \
             browser. Pass --allow-remote if you really mean it (and prefer an SSH tunnel)"
        );
    }
    Ok(ep.to_string())
}

/// Options for starting the daemon on demand.
#[derive(Debug, Clone, Default)]
pub struct AutoStart {
    pub endpoint: Option<String>,
    pub allow_remote: bool,
    pub overlay: Option<bool>,
    pub agent_name: Option<String>,
    pub idle_timeout: Option<u64>,
}

/// Connect to the daemon, starting it first if needed.
pub async fn connect_or_start(a: &AutoStart) -> Result<Client> {
    if let Ok(c) = Client::connect().await {
        return Ok(c);
    }
    start_daemon(a).await?;
    Client::connect().await
}

pub async fn start_daemon(a: &AutoStart) -> Result<()> {
    let st = State::load();
    let endpoint = a
        .endpoint
        .clone()
        .or_else(|| st.as_ref().map(|s| s.endpoint.clone()))
        .unwrap_or_else(|| DEFAULT_ENDPOINT.to_string());
    let allow_remote = a.allow_remote || st.as_ref().is_some_and(|s| s.allow_remote);
    let endpoint = check_endpoint(&endpoint, allow_remote)?;
    let overlay = a.overlay.or(st.as_ref().map(|s| s.overlay)).unwrap_or(true);
    let exe = std::env::current_exe().context("locating the kitfox binary")?;
    let mut cmd = Command::new(exe);
    cmd.arg("daemon").arg("--endpoint").arg(&endpoint);
    if allow_remote {
        cmd.arg("--allow-remote");
    }
    cmd.arg(if overlay { "--overlay" } else { "--no-overlay" });
    let name = a
        .agent_name
        .clone()
        .or_else(|| st.as_ref().map(|s| s.agent_name.clone()))
        .unwrap_or_else(crate::state::default_agent_name);
    cmd.arg("--agent-name").arg(name);
    if let Some(s) = &st {
        if let Some((w, h)) = s.viewport {
            cmd.arg("--viewport").arg(format!("{w}x{h}"));
        }
        if let Some(d) = s.dpr {
            cmd.arg("--dpr").arg(d.to_string());
        }
        if let Some(u) = &s.start_url {
            cmd.arg("--start-url").arg(u);
        }
    }
    if let Some(t) = a.idle_timeout {
        cmd.arg("--idle-timeout").arg(t.to_string());
    }
    let log = std::fs::File::create(paths::daemon_log()?)?;
    cmd.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log).current_dir("/");
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().context("starting the kitfox daemon")?;
    let t0 = Instant::now();
    loop {
        if daemon_running().await {
            // reap the child in the background so it does not linger as a zombie of a long-lived parent
            std::thread::spawn(move || child.wait());
            return Ok(());
        }
        if let Ok(Some(_)) = child.try_wait() {
            let log = browser::log_tail(&paths::daemon_log()?, 12);
            let msg = log.lines().rev().find_map(|l| l.strip_prefix("kitfox: error: ")).unwrap_or(&log).to_string();
            bail!("{}", msg.trim());
        }
        if t0.elapsed() > Duration::from_secs(30) {
            bail!("the kitfox daemon did not come up within 30 s (see {})", log_hint());
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::check_endpoint;

    #[test]
    fn endpoints() {
        assert_eq!(check_endpoint("127.0.0.1:9222", false).unwrap(), "127.0.0.1:9222");
        assert_eq!(check_endpoint("localhost:9333", false).unwrap(), "localhost:9333");
        assert_eq!(check_endpoint("[::1]:9222", false).unwrap(), "[::1]:9222");
        assert_eq!(check_endpoint("ws://127.0.0.1:9222/session", false).unwrap(), "127.0.0.1:9222");
        assert!(check_endpoint("10.0.0.5:9222", false).is_err());
        assert!(check_endpoint("example.com:9222", false).is_err());
        assert_eq!(check_endpoint("10.0.0.5:9222", true).unwrap(), "10.0.0.5:9222");
        assert!(check_endpoint("127.0.0.1", false).is_err());
        assert!(check_endpoint("127.0.0.1:99999", false).is_err());
    }
}
