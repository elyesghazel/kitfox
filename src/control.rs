//! Session lifecycle shared by the CLI and the MCP server: launch, attach, stop.

use crate::browser::{self, Kind, LaunchOpts};
use crate::client::{self, AutoStart, Client, check_endpoint};
use crate::protocol::Request;
use crate::state::{self, State};
use anyhow::{Result, bail};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct LaunchArgs {
    pub browser: Option<Kind>,
    pub binary: Option<PathBuf>,
    pub profile: Option<String>,
    pub profile_dir: Option<PathBuf>,
    pub url: Option<String>,
    pub headless: bool,
    pub port: u16,
    pub restart: bool,
    pub viewport: Option<(u32, u32)>,
    pub dpr: Option<f64>,
    pub overlay: Option<bool>,
    pub agent_name: Option<String>,
}

pub fn parse_viewport(s: &str) -> Result<(u32, u32)> {
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(|| anyhow::anyhow!("viewport must look like 1280x800"))?;
    let (w, h): (u32, u32) = (w.trim().parse()?, h.trim().parse()?);
    if !(100..=8000).contains(&w) || !(100..=8000).contains(&h) {
        bail!("viewport {w}x{h} out of range (100..8000)");
    }
    Ok((w, h))
}

/// `KITFOX_OVERLAY=0/1` when set.
pub fn overlay_env() -> Option<bool> {
    match std::env::var("KITFOX_OVERLAY").ok()?.trim() {
        "0" | "false" | "off" | "no" => Some(false),
        "1" | "true" | "on" | "yes" => Some(true),
        _ => None,
    }
}

async fn refuse_if_running() -> Result<()> {
    if client::daemon_running().await {
        let st = State::load().map(|s| s.endpoint).unwrap_or_default();
        bail!("kitfox is already driving a browser ({st}). Run `kitfox status`, or `kitfox stop` first");
    }
    Ok(())
}

pub async fn launch(a: LaunchArgs) -> Result<String> {
    refuse_if_running().await?;
    let opts = LaunchOpts {
        browser: a.browser,
        binary: a.binary.clone(),
        profile: a.profile.clone(),
        profile_dir: a.profile_dir.clone(),
        headless: a.headless,
        port: a.port,
        restart: a.restart,
    };
    let l = tokio::task::spawn_blocking(move || browser::launch(&opts)).await??;
    let overlay = a.overlay.unwrap_or(!a.headless);
    let st = State {
        endpoint: format!("127.0.0.1:{}", a.port),
        allow_remote: false,
        browser: Some(l.kind.to_string()),
        binary: Some(l.binary.display().to_string()),
        profile: Some(l.profile.display().to_string()),
        agent_profile: l.agent_profile,
        pid: Some(l.pid),
        headless: a.headless,
        overlay,
        viewport: a.viewport,
        dpr: a.dpr,
        agent_name: a.agent_name.clone().unwrap_or_else(state::default_agent_name),
        start_url: a.url.clone(),
    };
    st.save()?;
    if let Err(e) = client::start_daemon(&AutoStart::default()).await {
        browser::terminate(l.pid, Duration::from_secs(5));
        State::remove();
        return Err(e.context("browser started but the kitfox session could not be created, so it was closed again"));
    }
    let mut out = format!(
        "launched {} (pid {}) with {}, BiDi on {}{}, overlay {}",
        l.kind,
        l.pid,
        l.profile_label,
        st.endpoint,
        if a.headless { ", headless" } else { "" },
        if overlay { "on" } else { "off" }
    );
    if let Some(p) = l.picked {
        out = format!("{p}\n{out}");
    }
    if let Some(w) = l.warning {
        out.push('\n');
        out.push_str(&w);
    }
    Ok(out)
}

pub struct AttachArgs {
    pub endpoint: String,
    pub allow_remote: bool,
    pub viewport: Option<(u32, u32)>,
    pub dpr: Option<f64>,
    pub overlay: Option<bool>,
    pub agent_name: Option<String>,
}

pub async fn attach(a: AttachArgs) -> Result<String> {
    refuse_if_running().await?;
    let endpoint = check_endpoint(&a.endpoint, a.allow_remote)?;
    let st = State {
        endpoint: endpoint.clone(),
        allow_remote: a.allow_remote,
        overlay: a.overlay.unwrap_or(true),
        viewport: a.viewport,
        dpr: a.dpr,
        agent_name: a.agent_name.unwrap_or_else(state::default_agent_name),
        ..Default::default()
    };
    st.save()?;
    if let Err(e) = client::start_daemon(&AutoStart::default()).await {
        State::remove();
        return Err(e);
    }
    Ok(format!("attached to {endpoint}, overlay {}", if st.overlay { "on" } else { "off" }))
}

pub async fn stop(keep_browser: bool) -> Result<String> {
    let st = State::load();
    let mut parts = Vec::new();
    if client::daemon_running().await {
        if let Ok(mut c) = Client::connect().await {
            let _ = c.call(&Request::Shutdown).await;
        }
        let t0 = Instant::now();
        while client::daemon_running().await && t0.elapsed() < Duration::from_secs(10) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        parts.push("session ended".to_string());
    } else {
        parts.push("no daemon was running".to_string());
    }
    match st.as_ref().and_then(|s| s.pid) {
        Some(pid) if !keep_browser => {
            let ok = tokio::task::spawn_blocking(move || browser::terminate(pid, Duration::from_secs(10))).await?;
            parts.push(if ok {
                format!("browser (pid {pid}) closed")
            } else {
                format!("browser pid {pid} did not exit")
            });
            State::remove();
        }
        Some(pid) => parts.push(format!("browser (pid {pid}) left running")),
        None => {
            if st.is_some() {
                parts.push("attached browser left running".into());
            }
            State::remove();
        }
    }
    Ok(parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::parse_viewport;

    #[test]
    fn viewports() {
        assert_eq!(parse_viewport("1280x800").unwrap(), (1280, 800));
        assert_eq!(parse_viewport("900X760").unwrap(), (900, 760));
        assert!(parse_viewport("12x8").is_err());
        assert!(parse_viewport("wide").is_err());
    }
}
