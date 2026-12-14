use anyhow::{Result, bail};
use clap::{Args, Parser, Subcommand};
use kitfox::bench::BenchReport;
use kitfox::browser::{self, Kind};
use kitfox::client::{self, AutoStart};
use kitfox::control::{self, AttachArgs, LaunchArgs};
use kitfox::protocol::Request;
use kitfox::snapshot::SnapshotOpts;
use kitfox::{daemon, mcp};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "kitfox",
    version,
    about = "Drive Firefox-family browsers over WebDriver BiDi with cheap text snapshots"
)]
struct Cli {
    /// BiDi endpoint host:port (default: from `launch`/`attach`, else 127.0.0.1:9222)
    #[arg(long, global = true, env = "KITFOX_ENDPOINT")]
    endpoint: Option<String>,
    /// Allow a non-loopback endpoint (BiDi = full browser control; prefer an SSH tunnel)
    #[arg(long, global = true)]
    allow_remote: bool,
    /// Disable the in-page agent overlay (also KITFOX_OVERLAY=0)
    #[arg(long, global = true)]
    no_overlay: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List Firefox, Zen, LibreWolf and Floorp profiles on this machine
    Profiles {
        #[arg(long)]
        browser: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Start a browser with remote debugging and begin a session
    Launch(LaunchCmd),
    /// Use a browser that already runs with --remote-debugging-port
    Attach {
        /// Width x height in CSS pixels, e.g. 1280x800
        #[arg(long)]
        viewport: Option<String>,
        /// Force the overlay on
        #[arg(long)]
        overlay: bool,
        /// Label on the overlay cursor
        #[arg(long, default_value = "Claude")]
        agent_name: String,
    },
    /// Show the session state
    Status {
        #[arg(long)]
        json: bool,
    },
    /// End the session (and close the browser kitfox launched)
    Stop {
        /// Leave the browser running
        #[arg(long)]
        keep_browser: bool,
    },
    /// List tabs, or switch/open/close one
    Tabs {
        /// Switch to the tab with this index
        #[arg(long, conflicts_with_all = ["new", "close"])]
        select: Option<usize>,
        /// Open a new tab (optionally at URL)
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        new: Option<String>,
        /// Close the tab with this index
        #[arg(long)]
        close: Option<usize>,
    },
    /// Open a URL in the current tab
    Goto {
        url: String,
        /// Seconds to wait for the load event
        #[arg(long, default_value_t = 30)]
        timeout: u64,
    },
    /// Go back in history
    Back,
    /// Compact text snapshot of the page with @refs for actions
    Snapshot {
        /// Cap on output characters (0 = no limit)
        #[arg(long, default_value_t = 8000)]
        max_chars: usize,
        /// Only what is currently on screen
        #[arg(long)]
        viewport_only: bool,
        /// Raw structured snapshot as JSON
        #[arg(long)]
        json: bool,
        /// Show every link target in full (by default hrefs that just repeat the link text are dropped)
        #[arg(long)]
        hrefs: bool,
    },
    /// Click an element: @e3, a CSS selector, or visible text (css:/text: prefixes force one)
    Click {
        target: String,
        #[command(flatten)]
        say: Say,
    },
    /// Type into a field (replaces its content unless --append); picks the option for a <select>
    Type {
        target: String,
        text: String,
        /// Press Enter afterwards
        #[arg(long)]
        submit: bool,
        /// Keep the existing content and add to it
        #[arg(long)]
        append: bool,
        #[command(flatten)]
        say: Say,
    },
    /// Press keys or combos: Enter, Tab, ArrowDown/down, Control+a, Shift+Tab, F5 ...
    Press {
        #[arg(required = true)]
        keys: Vec<String>,
        #[command(flatten)]
        say: Say,
    },
    /// Scroll: up, down, top, bottom, left, right; or --to a target
    Scroll {
        /// up, down, top, bottom, left, right [default: down]
        dir: Option<String>,
        /// Pixels to scroll [default: 80% of the viewport]
        #[arg(long)]
        amount: Option<u32>,
        /// Scroll this element into view instead (@e3, css:..., text:...)
        #[arg(long)]
        to: Option<String>,
        #[command(flatten)]
        say: Say,
    },
    /// Evaluate JavaScript in the page and print the JSON result
    Eval { js: String },
    /// Screenshot (when pixels really matter; snapshot is much cheaper)
    Shot {
        /// Output file [default: kitfox-shot.png or .jpg]
        #[arg(long, short)]
        out: Option<PathBuf>,
        /// Whole page instead of the viewport
        #[arg(long)]
        full: bool,
        /// JPEG quality 1-100 instead of PNG
        #[arg(long)]
        jpeg: Option<f32>,
    },
    /// Wait for text or a selector (css:/text: prefixes) to appear, or with --gone to disappear
    Wait {
        /// Text, css:selector or text:exact words
        what: String,
        /// Seconds
        #[arg(long, default_value_t = 10.0)]
        timeout: f64,
        /// Wait until it disappears instead
        #[arg(long)]
        gone: bool,
    },
    /// Show a caption in the overlay
    Say { text: String },
    /// Turn the overlay on or off for this session
    Overlay { state: String },
    /// Record the page to an MP4 (needs ffmpeg)
    Record {
        #[command(subcommand)]
        cmd: RecordCmd,
    },
    /// Measure snapshot vs screenshot size, speed and estimated tokens on the current page
    Bench {
        /// Navigate here first
        #[arg(long)]
        url: Option<String>,
        #[arg(long, default_value_t = 10)]
        runs: u32,
        #[arg(long)]
        json: bool,
    },
    /// Run as an MCP server on stdio
    Mcp,
    /// (internal) the session daemon; started automatically
    #[command(hide = true)]
    Daemon {
        #[arg(long)]
        overlay: bool,
        #[arg(long, default_value = "Claude")]
        agent_name: String,
        #[arg(long)]
        viewport: Option<String>,
        /// Device pixel ratio for the viewport, e.g. 2
        #[arg(long)]
        dpr: Option<f64>,
        /// Seconds without requests before the session is ended
        #[arg(long, env = "KITFOX_IDLE_TIMEOUT", default_value_t = 1800)]
        idle_timeout: u64,
        #[arg(long)]
        start_url: Option<String>,
    },
}

#[derive(Args)]
struct LaunchCmd {
    /// auto, firefox, zen, librewolf, floorp
    #[arg(long, default_value = "auto")]
    browser: String,
    /// Name of an existing profile (see `kitfox profiles`). Default: kitfox's own agent profile
    #[arg(long, conflicts_with = "profile_dir")]
    profile: Option<String>,
    /// Use this directory as a profile (created if missing), e.g. a throwaway one
    #[arg(long)]
    profile_dir: Option<PathBuf>,
    /// Path to the browser binary
    #[arg(long)]
    binary: Option<PathBuf>,
    /// Page to open after start
    #[arg(long)]
    url: Option<String>,
    /// Run without a window (overlay is off by default then)
    #[arg(long)]
    headless: bool,
    /// Width x height in CSS pixels, e.g. 1280x800
    #[arg(long)]
    viewport: Option<String>,
    /// Device pixel ratio for the viewport, e.g. 2
    #[arg(long)]
    dpr: Option<f64>,
    /// Remote debugging port for the browser
    #[arg(long, default_value_t = 9222)]
    port: u16,
    /// If the profile is open in a running browser, ask it to quit and relaunch
    #[arg(long)]
    restart: bool,
    /// Force the overlay on (default: on unless --headless)
    #[arg(long)]
    overlay: bool,
    /// Label on the overlay cursor
    #[arg(long, default_value = "Claude")]
    agent_name: String,
}

#[derive(Args)]
struct Say {
    /// Overlay caption for this action instead of the automatic one
    #[arg(long)]
    say: Option<String>,
}

#[derive(Subcommand)]
enum RecordCmd {
    /// Start recording the current tab
    Start {
        /// Output MP4
        #[arg(long, short)]
        out: PathBuf,
        /// Frames per second to capture
        #[arg(long, default_value_t = 25)]
        fps: u32,
    },
    /// Stop and encode the recording
    Stop,
}

fn main() {
    let cli = Cli::parse();
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
    if let Err(e) = rt.block_on(run(cli)) {
        eprintln!("kitfox: error: {e:#}");
        std::process::exit(1);
    }
}

fn overlay_choice(no_overlay: bool, force_on: bool) -> Option<bool> {
    if no_overlay {
        Some(false)
    } else if force_on {
        Some(true)
    } else {
        control::overlay_env()
    }
}

fn absolute(p: &Path) -> Result<PathBuf> {
    Ok(if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir()?.join(p) })
}

async fn run(cli: Cli) -> Result<()> {
    let auto = AutoStart {
        endpoint: cli.endpoint.clone(),
        allow_remote: cli.allow_remote,
        overlay: overlay_choice(cli.no_overlay, false),
        ..Default::default()
    };
    let req = match cli.cmd {
        Cmd::Profiles { browser, json } => return profiles(browser, json),
        Cmd::Launch(l) => {
            let browser = match l.browser.as_str() {
                "auto" => None,
                k => Some(k.parse::<Kind>()?),
            };
            let msg = control::launch(LaunchArgs {
                browser,
                binary: l.binary,
                profile: l.profile,
                profile_dir: l.profile_dir.map(|p| absolute(&p)).transpose()?,
                url: l.url,
                headless: l.headless,
                port: l.port,
                restart: l.restart,
                viewport: l.viewport.as_deref().map(control::parse_viewport).transpose()?,
                dpr: l.dpr,
                overlay: overlay_choice(cli.no_overlay, l.overlay),
                agent_name: Some(l.agent_name),
            })
            .await?;
            println!("{msg}");
            return Ok(());
        }
        Cmd::Attach { viewport, overlay, agent_name } => {
            let msg = control::attach(AttachArgs {
                endpoint: cli.endpoint.unwrap_or_else(|| client::DEFAULT_ENDPOINT.into()),
                allow_remote: cli.allow_remote,
                viewport: viewport.as_deref().map(control::parse_viewport).transpose()?,
                dpr: None,
                overlay: overlay_choice(cli.no_overlay, overlay),
                agent_name: Some(agent_name),
            })
            .await?;
            println!("{msg}");
            return Ok(());
        }
        Cmd::Stop { keep_browser } => {
            println!("{}", control::stop(keep_browser).await?);
            return Ok(());
        }
        Cmd::Mcp => return mcp::serve().await,
        Cmd::Daemon { overlay, agent_name, viewport, dpr, idle_timeout, start_url } => {
            let endpoint =
                client::check_endpoint(cli.endpoint.as_deref().unwrap_or(client::DEFAULT_ENDPOINT), cli.allow_remote)?;
            return daemon::run(daemon::Config {
                endpoint,
                overlay: overlay && !cli.no_overlay,
                agent_name,
                viewport: viewport.as_deref().map(control::parse_viewport).transpose()?,
                dpr,
                idle_timeout: Duration::from_secs(idle_timeout.max(10)),
                start_url,
            })
            .await;
        }
        Cmd::Status { json } => {
            if !client::daemon_running().await {
                if json {
                    println!("{{\"running\":false}}");
                } else {
                    println!("not running (start with `kitfox launch` or `kitfox attach`)");
                }
                return Ok(());
            }
            let mut c = client::Client::connect().await?;
            let mut v = c.call(&Request::Status).await?;
            if let Some(st) = kitfox::state::State::load() {
                v["browser"] = serde_json::json!(st.browser);
                v["browser_pid"] = serde_json::json!(st.pid);
                v["profile"] = serde_json::json!(st.profile);
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                for (k, val) in v.as_object().into_iter().flatten() {
                    if !val.is_null() {
                        println!("{k:>15}: {}", val.as_str().map(str::to_string).unwrap_or_else(|| val.to_string()));
                    }
                }
            }
            return Ok(());
        }
        Cmd::Tabs { select, new, close } => match (select, new, close) {
            (Some(i), _, _) => Request::TabSelect { index: i },
            (_, Some(u), _) => Request::TabNew { url: (!u.is_empty()).then_some(u) },
            (_, _, Some(i)) => Request::TabClose { index: i },
            _ => Request::Tabs,
        },
        Cmd::Goto { url, timeout } => Request::Goto { url, timeout_ms: Some(timeout * 1000) },
        Cmd::Back => Request::Back,
        Cmd::Snapshot { max_chars, viewport_only, json, hrefs } => {
            Request::Snapshot(SnapshotOpts { viewport_only, max_chars, json, hrefs })
        }
        Cmd::Click { target, say } => Request::Click { target, say: say.say },
        Cmd::Type { target, text, submit, append, say } => Request::Type { target, text, submit, append, say: say.say },
        Cmd::Press { keys, say } => Request::Press { keys, say: say.say },
        Cmd::Scroll { dir, amount, to, say } => {
            if let Some(d) = &dir
                && !["up", "down", "top", "bottom", "left", "right"].contains(&d.as_str())
            {
                bail!("scroll direction must be up, down, top, bottom, left or right (or use --to TARGET)");
            }
            Request::Scroll { dir, amount, target: to, say: say.say }
        }
        Cmd::Eval { js } => Request::Eval { js },
        Cmd::Shot { out, full, jpeg } => {
            let ext = if jpeg.is_some() { "jpg" } else { "png" };
            let out = absolute(&out.unwrap_or_else(|| PathBuf::from(format!("kitfox-shot.{ext}"))))?;
            Request::Shot { out: Some(out.display().to_string()), full, jpeg_quality: jpeg, inline: false }
        }
        Cmd::Wait { what, timeout, gone } => Request::Wait { what, timeout_ms: Some((timeout * 1000.0) as u64), gone },
        Cmd::Say { text } => Request::Say { text },
        Cmd::Overlay { state } => match state.as_str() {
            "on" => Request::Overlay { on: true },
            "off" => Request::Overlay { on: false },
            _ => bail!("use `kitfox overlay on` or `kitfox overlay off`"),
        },
        Cmd::Record { cmd } => match cmd {
            RecordCmd::Start { out, fps } => {
                Request::RecordStart { out: absolute(&out)?.display().to_string(), fps: Some(fps) }
            }
            RecordCmd::Stop => Request::RecordStop,
        },
        Cmd::Bench { url, runs, json } => {
            let mut c = client::connect_or_start(&auto).await?;
            if let Some(u) = url {
                c.call(&Request::Goto { url: u, timeout_ms: None }).await?;
            }
            let v = c.call(&Request::Bench { n: Some(runs) }).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                let r: BenchReport = serde_json::from_value(v)?;
                print!("{}", r.render());
            }
            return Ok(());
        }
    };
    let mut c = client::connect_or_start(&auto).await?;
    let json_out = matches!(req, Request::Snapshot(SnapshotOpts { json: true, .. }));
    let v = c.call(&req).await?;
    print_result(&v, json_out)
}

fn print_result(v: &Value, json_out: bool) -> Result<()> {
    if json_out {
        println!("{}", serde_json::to_string(v)?);
    } else if let Some(t) = v.get("text").and_then(Value::as_str) {
        print!("{t}");
    } else if let Some(s) = v.get("summary").and_then(Value::as_str) {
        println!("{s}");
    } else if let Some(tabs) = v.get("tabs").and_then(Value::as_array) {
        for t in tabs {
            println!(
                "{} {} {}  {}",
                if t["current"] == true { "*" } else { " " },
                t["index"],
                t["title"].as_str().unwrap_or(""),
                t["url"].as_str().unwrap_or("")
            );
        }
    } else if let Some(val) = v.get("value") {
        println!("{}", serde_json::to_string_pretty(val)?);
    } else {
        println!("{}", serde_json::to_string_pretty(v)?);
    }
    Ok(())
}

fn profiles(browser: Option<String>, json: bool) -> Result<()> {
    let only = match browser.as_deref() {
        None | Some("auto") => None,
        Some(k) => Some(k.parse::<Kind>()?),
    };
    let list = browser::list_profiles(only);
    if json {
        let v: Vec<Value> = list
            .iter()
            .map(|p| {
                serde_json::json!({
                    "name": p.name, "browser": p.kind.to_string(), "path": p.path, "default": p.default,
                    "in_use_by_pid": browser::profile_lock_owner(&p.path),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    if list.is_empty() {
        println!("no Firefox-family profiles found (kitfox launch uses its own agent profile anyway)");
        return Ok(());
    }
    let w = list.iter().map(|p| p.name.len()).max().unwrap_or(4).max(4);
    println!("{:<10} {:<w$} {:<8} {:<7} PATH", "BROWSER", "NAME", "DEFAULT", "IN USE");
    for p in &list {
        let used = browser::profile_lock_owner(&p.path).map(|pid| format!("pid {pid}")).unwrap_or_else(|| "-".into());
        println!(
            "{:<10} {:<w$} {:<8} {:<7} {}",
            p.kind.to_string(),
            p.name,
            if p.default { "yes" } else { "" },
            used,
            p.path.display()
        );
    }
    let installed: Vec<String> = browser::ALL
        .iter()
        .map(|k| match k.find_binary() {
            Some(b) => format!("{k}: {}", b.display()),
            None => format!("{k}: not found"),
        })
        .collect();
    println!("\nbrowsers: {}", installed.join(", "));
    Ok(())
}
