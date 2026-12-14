//! Firefox-family browsers: discovery, profiles.ini parsing, profile locks and launching.

use crate::paths;
use anyhow::{Context, Result, bail};
use std::fmt;
use std::net::TcpStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Firefox,
    Zen,
    LibreWolf,
    Floorp,
}

pub const ALL: [Kind; 4] = [Kind::Firefox, Kind::Zen, Kind::LibreWolf, Kind::Floorp];

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Kind::Firefox => "firefox",
            Kind::Zen => "zen",
            Kind::LibreWolf => "librewolf",
            Kind::Floorp => "floorp",
        })
    }
}

impl std::str::FromStr for Kind {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "firefox" | "ff" => Kind::Firefox,
            "zen" | "zen-browser" => Kind::Zen,
            "librewolf" => Kind::LibreWolf,
            "floorp" => Kind::Floorp,
            other => bail!("unknown browser {other:?} (expected auto, firefox, zen, librewolf or floorp)"),
        })
    }
}

impl Kind {
    fn binaries(self) -> &'static [&'static str] {
        match self {
            Kind::Firefox => &["firefox", "firefox-esr", "firefox-developer-edition", "firefox-nightly"],
            Kind::Zen => &["zen-browser", "zen", "zen-bin"],
            Kind::LibreWolf => &["librewolf"],
            Kind::Floorp => &["floorp"],
        }
    }

    fn mac_apps(self) -> &'static [&'static str] {
        match self {
            Kind::Firefox => &["/Applications/Firefox.app/Contents/MacOS/firefox"],
            Kind::Zen => {
                &["/Applications/Zen.app/Contents/MacOS/zen", "/Applications/Zen Browser.app/Contents/MacOS/zen"]
            }
            Kind::LibreWolf => &["/Applications/LibreWolf.app/Contents/MacOS/librewolf"],
            Kind::Floorp => &["/Applications/Floorp.app/Contents/MacOS/floorp"],
        }
    }

    /// Directories that may hold this browser's profiles.ini.
    pub fn profile_roots(self) -> Vec<PathBuf> {
        let Some(h) = dirs::home_dir() else {
            return vec![];
        };
        let rel: &[&str] = match self {
            Kind::Firefox => &[
                ".mozilla/firefox",
                ".config/mozilla/firefox",
                "snap/firefox/common/.mozilla/firefox",
                ".var/app/org.mozilla.firefox/.mozilla/firefox",
                "Library/Application Support/Firefox",
            ],
            Kind::Zen => {
                &[".zen", ".config/zen", ".var/app/app.zen_browser.zen/.zen", "Library/Application Support/zen"]
            }
            Kind::LibreWolf => &[
                ".librewolf",
                ".config/librewolf/librewolf",
                ".config/librewolf",
                ".var/app/io.gitlab.librewolf-community/.librewolf",
                "Library/Application Support/librewolf",
            ],
            Kind::Floorp => &[
                ".floorp",
                ".config/floorp",
                ".var/app/one.ablaze.floorp/.floorp",
                "Library/Application Support/Floorp",
            ],
        };
        rel.iter().map(|r| h.join(r)).collect()
    }

    pub fn find_binary(self) -> Option<PathBuf> {
        for b in self.binaries() {
            if let Some(p) = which(b) {
                return Some(p);
            }
        }
        self.mac_apps().iter().map(PathBuf::from).find(|p| p.is_file())
    }
}

pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| {
        use std::os::unix::fs::PermissionsExt;
        p.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniProfile {
    pub name: String,
    pub path: PathBuf,
    pub default: bool,
}

/// Parse a Firefox-style profiles.ini. Relative paths are resolved against `base`.
/// The default profile is the one named by an `[Install...]` section if present (that is what
/// modern Firefox uses), otherwise the profile with `Default=1`.
pub fn parse_profiles_ini(text: &str, base: &Path) -> Vec<IniProfile> {
    struct Sec {
        name: String,
        kv: Vec<(String, String)>,
    }
    let mut secs: Vec<Sec> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            secs.push(Sec { name: line[1..line.len() - 1].trim().to_string(), kv: vec![] });
        } else if let (Some(sec), Some((k, v))) = (secs.last_mut(), line.split_once('=')) {
            sec.kv.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let get = |s: &Sec, k: &str| s.kv.iter().find(|(kk, _)| kk.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone());
    let install_defaults: Vec<String> =
        secs.iter().filter(|s| s.name.starts_with("Install")).filter_map(|s| get(s, "Default")).collect();
    let mut out = Vec::new();
    for s in secs.iter().filter(|s| s.name.starts_with("Profile")) {
        let (Some(name), Some(p)) = (get(s, "Name"), get(s, "Path")) else {
            continue;
        };
        let relative = get(s, "IsRelative").map(|v| v != "0").unwrap_or(true);
        let path = if relative { base.join(&p) } else { PathBuf::from(&p) };
        let default = if install_defaults.is_empty() {
            get(s, "Default").as_deref() == Some("1")
        } else {
            install_defaults.iter().any(|d| d == &p)
        };
        out.push(IniProfile { name, path, default });
    }
    out
}

#[derive(Debug, Clone)]
pub struct Profile {
    pub kind: Kind,
    pub name: String,
    pub path: PathBuf,
    pub default: bool,
}

/// All profiles of all (or one) Firefox-family browsers on this machine.
pub fn list_profiles(only: Option<Kind>) -> Vec<Profile> {
    let mut out = Vec::new();
    for kind in ALL {
        if only.is_some_and(|k| k != kind) {
            continue;
        }
        let mut seen = std::collections::HashSet::new();
        for root in kind.profile_roots() {
            let ini = root.join("profiles.ini");
            let Ok(text) = std::fs::read_to_string(&ini) else {
                continue;
            };
            for p in parse_profiles_ini(&text, &root) {
                let canon = p.path.canonicalize().unwrap_or(p.path.clone());
                if seen.insert(canon) {
                    out.push(Profile { kind, name: p.name, path: p.path, default: p.default });
                }
            }
        }
    }
    out
}

/// Parse the target of Firefox's `lock` symlink ("127.0.1.1:+12345") into a PID.
pub fn parse_lock_target(target: &str) -> Option<u32> {
    target.rsplit_once('+').and_then(|(_, pid)| pid.trim().parse().ok())
}

fn pid_alive(pid: u32) -> bool {
    let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// PID of the running browser that holds this profile, if any.
pub fn profile_lock_owner(dir: &Path) -> Option<u32> {
    let target = std::fs::read_link(dir.join("lock")).ok()?;
    let pid = parse_lock_target(&target.to_string_lossy())?;
    pid_alive(pid).then_some(pid)
}

const AGENT_PREFS: &str = r#"// Written by kitfox for its dedicated agent profile.
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.sessionstore.resume_from_crash", false);
user_pref("browser.tabs.warnOnClose", false);
user_pref("browser.translations.automaticallyPopup", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("datareporting.healthreport.uploadEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("signon.rememberSignons", false);
user_pref("app.update.auto", false);
user_pref("zen.welcome-screen.seen", true);
user_pref("browser.startup.page", 0);
user_pref("browser.startup.homepage", "about:blank");
"#;

fn prepare_agent_profile(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating profile {}", dir.display()))?;
    let user_js = dir.join("user.js");
    // kitfox owns this profile, so keep its prefs current
    if std::fs::read_to_string(&user_js).ok().as_deref() != Some(AGENT_PREFS) {
        std::fs::write(&user_js, AGENT_PREFS)?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct LaunchOpts {
    pub browser: Option<Kind>,
    pub binary: Option<PathBuf>,
    pub profile: Option<String>,
    pub profile_dir: Option<PathBuf>,
    pub headless: bool,
    pub port: u16,
    pub restart: bool,
}

#[derive(Debug, Clone)]
pub struct Launched {
    pub kind: Kind,
    pub binary: PathBuf,
    pub profile: PathBuf,
    pub profile_label: String,
    pub agent_profile: bool,
    pub pid: u32,
    pub warning: Option<String>,
    /// Set when `--browser auto` made the choice: which browser and why, in one line.
    pub picked: Option<String>,
}

/// Order used when nothing else decides: Zen first because it is the least likely to be installed
/// by accident, then the usual suspects.
pub const PREFERENCE: [Kind; 4] = [Kind::Zen, Kind::Firefox, Kind::LibreWolf, Kind::Floorp];

/// Why `--browser auto` picked a browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickReason {
    SystemDefault,
    Running,
    FirstInstalled,
}

impl fmt::Display for PickReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PickReason::SystemDefault => "it is the system default browser",
            PickReason::Running => "it is already running",
            PickReason::FirstInstalled => "it is the first installed (order: zen, firefox, librewolf, floorp)",
        })
    }
}

/// Map a desktop-file name such as `zen.desktop`, `zen-browser.desktop`, `firefox_firefox.desktop`
/// or `app.zen_browser.zen.desktop` to a Firefox-family browser.
pub fn kind_from_desktop(name: &str) -> Option<Kind> {
    let n = name.trim().trim_end_matches(".desktop").to_ascii_lowercase();
    // check the more specific names first: "librewolf" and "floorp" never contain "zen" or "firefox"
    if n.contains("librewolf") {
        Some(Kind::LibreWolf)
    } else if n.contains("floorp") {
        Some(Kind::Floorp)
    } else if n.contains("zen") {
        Some(Kind::Zen)
    } else if n.contains("firefox") {
        Some(Kind::Firefox)
    } else {
        None
    }
}

/// Map a process name (`ps -o comm`) to a Firefox-family browser.
pub fn kind_from_process(comm: &str) -> Option<Kind> {
    match comm.trim() {
        "zen-bin" | "zen" | "zen-browser" | "zen-beta" => Some(Kind::Zen),
        "firefox" | "firefox-bin" | "firefox-esr" | "firefox-developer-edition" | "firefox-nightly" => {
            Some(Kind::Firefox)
        }
        "librewolf" | "librewolf-bin" => Some(Kind::LibreWolf),
        "floorp" | "floorp-bin" => Some(Kind::Floorp),
        _ => None,
    }
}

/// The ordering rule for `--browser auto`, with every input passed in so it can be tested:
/// (a) the system default browser if it is an installed Firefox-family browser,
/// (b) else one that is running now (in `PREFERENCE` order),
/// (c) else the first installed in `PREFERENCE` order.
pub fn choose_auto(default: Option<Kind>, running: &[Kind], installed: &[Kind]) -> Option<(Kind, PickReason)> {
    if let Some(k) = default.filter(|k| installed.contains(k)) {
        return Some((k, PickReason::SystemDefault));
    }
    if let Some(k) = PREFERENCE.iter().find(|k| running.contains(k) && installed.contains(k)) {
        return Some((*k, PickReason::Running));
    }
    PREFERENCE.iter().find(|k| installed.contains(k)).map(|k| (*k, PickReason::FirstInstalled))
}

fn run_text(prog: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(prog).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// The desktop file of the system's default web browser, if the system can tell.
fn system_default_desktop() -> Option<String> {
    run_text("xdg-settings", &["get", "default-web-browser"])
        .or_else(|| run_text("xdg-mime", &["query", "default", "x-scheme-handler/https"]))
}

fn running_kinds() -> Vec<Kind> {
    let Some(ps) = run_text("ps", &["-axo", "comm="]) else {
        return vec![];
    };
    let mut out: Vec<Kind> = Vec::new();
    for k in ps.lines().filter_map(kind_from_process) {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// Pick a browser. With `want` set that browser must exist; otherwise see `choose_auto`.
/// The returned reason is only set for automatic picks.
fn pick_kind(want: Option<Kind>) -> Result<(Kind, PathBuf, Option<PickReason>)> {
    if let Some(k) = want {
        return match k.find_binary() {
            Some(b) => Ok((k, b, None)),
            None => bail!("{k} not found on PATH (looked for {}). Pass --binary /path/to/{k}", k.binaries().join(", ")),
        };
    }
    let installed: Vec<Kind> = ALL.into_iter().filter(|k| k.find_binary().is_some()).collect();
    let default = system_default_desktop().as_deref().and_then(kind_from_desktop);
    match choose_auto(default, &running_kinds(), &installed) {
        Some((k, why)) => Ok((k, k.find_binary().expect("installed"), Some(why))),
        None => bail!(
            "no Firefox-family browser found (firefox, zen-browser, librewolf, floorp). Install one or pass --binary"
        ),
    }
}

pub fn port_in_use(port: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok()
}

pub fn launch(o: &LaunchOpts) -> Result<Launched> {
    // 1. browser + profile
    let mut picked = None;
    let (kind, binary, profile, label, agent) = if let Some(name) = &o.profile {
        let all = list_profiles(o.browser);
        let hit = all
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
            .or_else(|| all.iter().find(|p| p.path == Path::new(name)));
        let Some(p) = hit else {
            let names: Vec<String> = all.iter().map(|p| format!("{} ({})", p.name, p.kind)).collect();
            bail!(
                "no profile named {name:?}{}. Known profiles: {}. See `kitfox profiles`",
                o.browser.map(|k| format!(" for {k}")).unwrap_or_default(),
                if names.is_empty() { "none".into() } else { names.join(", ") }
            );
        };
        let binary = match &o.binary {
            Some(b) => b.clone(),
            None => pick_kind(Some(p.kind))?.1,
        };
        (p.kind, binary, p.path.clone(), format!("{} ({})", p.name, p.kind), false)
    } else {
        let (kind, binary) = match (&o.binary, o.browser) {
            (Some(b), k) => (k.unwrap_or(Kind::Firefox), b.clone()),
            (None, k) => {
                let (kind, binary, why) = pick_kind(k)?;
                picked = why.map(|w| format!("picked {kind} ({}): {w}", binary.display()));
                (kind, binary)
            }
        };
        let (dir, label) = match &o.profile_dir {
            Some(d) => (d.clone(), format!("{} (custom dir)", d.display())),
            // one agent profile per browser family: forks run different Gecko versions
            // and refuse profiles last opened by a newer one
            None => {
                let d = paths::agent_profile_dir()?.join(kind.to_string());
                (d, "kitfox agent profile".to_string())
            }
        };
        prepare_agent_profile(&dir)?;
        (kind, binary, dir, label, true)
    };

    // 2. single-instance check
    if let Some(pid) = profile_lock_owner(&profile) {
        if !o.restart {
            bail!(
                "profile {label} is already open in a running browser (pid {pid}).\n\
                 A Firefox profile can only be used by one browser instance at a time, and that \
                 instance was not started with remote debugging.\n\
                 Options: close that browser window yourself and run launch again, or pass --restart \
                 to let kitfox ask it to quit (SIGTERM, your session restore will bring tabs back), \
                 or use the default agent profile (omit --profile)."
            );
        }
        eprintln!("kitfox: asking pid {pid} to quit so the profile can be reopened with remote debugging...");
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        let t0 = Instant::now();
        while pid_alive(pid) && t0.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(200));
        }
        if pid_alive(pid) {
            bail!("pid {pid} did not quit within 20 s; close it manually");
        }
    }

    // 2b. a lock left behind by a killed browser: clean it, but only if nothing uses the profile
    clean_stale_lock(&profile);

    // 3. port
    if port_in_use(o.port) {
        bail!(
            "port {} is already in use. If that is a browser with remote debugging, use \
             `kitfox attach --endpoint 127.0.0.1:{}`; otherwise pick another port with --port",
            o.port,
            o.port
        );
    }

    // 4. one-time warning for real profiles
    let warning = if agent { None } else { first_use_warning(&profile)? };

    // 5. spawn detached
    let log = std::fs::File::create(paths::browser_log()?)?;
    let mut cmd = Command::new(&binary);
    cmd.arg("--profile")
        .arg(&profile)
        .args(["--no-remote", "--new-instance", "--remote-debugging-port"])
        .arg(o.port.to_string());
    if o.headless {
        cmd.arg("--headless");
    }
    // No URL argument: Zen would open it in a "Little Zen" popup. The daemon navigates instead.
    cmd.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().with_context(|| format!("starting {}", binary.display()))?;
    let pid = child.id();

    // 6. wait for the remote agent. A status-0 exit of the spawned process is not a failure:
    // Firefox-family browsers re-exec themselves (crash recovery, first-run restarts).
    let t0 = Instant::now();
    let mut exited = None;
    loop {
        if exited.is_none() {
            exited = child.try_wait().ok().flatten();
        }
        let step =
            wait_step(port_in_use(o.port), exited.map(|s| (s.success(), s.to_string())), t0.elapsed(), LAUNCH_TIMEOUT);
        match step {
            WaitStep::Ready => break,
            WaitStep::Wait => std::thread::sleep(Duration::from_millis(150)),
            WaitStep::Exited(status) => {
                let tail = log_tail(&paths::browser_log()?, 15);
                bail!("{} exited ({status}) before opening port {}.\n{tail}", binary.display(), o.port);
            }
            WaitStep::TimedOut => {
                let tail = log_tail(&paths::browser_log()?, 15);
                bail!(
                    "{} did not open port {} within {} s{}.\n\
                     hint: another instance may hold the profile (stale lock). Run `kitfox stop`, check that no \
                     browser uses {}, and look for {}/.parentlock. Full log: {}\n{tail}",
                    binary.display(),
                    o.port,
                    LAUNCH_TIMEOUT.as_secs(),
                    if exited.is_some() {
                        " (the spawned process had already exited with status 0 and re-exec'd)"
                    } else {
                        ""
                    },
                    profile.display(),
                    profile.display(),
                    paths::browser_log()?.display()
                );
            }
        }
    }
    // if the spawned process re-exec'd, the browser that now owns the profile has another pid
    let pid = if exited.is_some() { profile_lock_owner(&profile).unwrap_or(pid) } else { pid };
    Ok(Launched { kind, binary, profile, profile_label: label, agent_profile: agent, pid, warning, picked })
}

const LAUNCH_TIMEOUT: Duration = Duration::from_secs(40);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitStep {
    /// The debugging port is open.
    Ready,
    /// Keep polling.
    Wait,
    /// The spawned process failed (non-zero exit or killed by a signal): stop at once.
    Exited(String),
    /// The port never opened within the timeout.
    TimedOut,
}

/// What to do next while waiting for the port. `exited` is `(success, description)` of the spawned
/// process once it ended. Success keeps polling because the browser may have re-exec'd itself.
pub fn wait_step(port_open: bool, exited: Option<(bool, String)>, elapsed: Duration, timeout: Duration) -> WaitStep {
    if port_open {
        return WaitStep::Ready;
    }
    if let Some((success, desc)) = exited
        && !success
    {
        return WaitStep::Exited(desc);
    }
    if elapsed > timeout { WaitStep::TimedOut } else { WaitStep::Wait }
}

/// A profile lock may be removed only when its recorded owner is gone and no process mentions the
/// profile directory on its command line (`own_pid` is skipped: we may have been given the path).
pub fn lock_is_stale(owner_alive: bool, processes: &[(u32, String)], dir: &Path, own_pid: u32) -> bool {
    let d = dir.to_string_lossy();
    !owner_alive && !processes.iter().any(|(pid, cmd)| *pid != own_pid && cmd.contains(d.as_ref()))
}

fn process_list() -> Vec<(u32, String)> {
    let Some(ps) = run_text("ps", &["-axww", "-o", "pid=,args="]) else {
        return vec![];
    };
    ps.lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (pid, cmd) = l.split_once(char::is_whitespace)?;
            Some((pid.parse().ok()?, cmd.trim().to_string()))
        })
        .collect()
}

/// Remove `lock` and `.parentlock` left behind by a killed browser. Never touches a live profile.
fn clean_stale_lock(dir: &Path) {
    let lock = dir.join("lock");
    let parent = dir.join(".parentlock");
    if lock.symlink_metadata().is_err() && !parent.exists() {
        return;
    }
    let owner_alive = profile_lock_owner(dir).is_some();
    if lock_is_stale(owner_alive, &process_list(), dir, std::process::id()) {
        if lock.symlink_metadata().is_ok() {
            let _ = std::fs::remove_file(&lock);
        }
        let _ = std::fs::remove_file(&parent);
    }
}

fn first_use_warning(profile: &Path) -> Result<Option<String>> {
    let marker = paths::data_dir()?.join("warned-profiles.txt");
    let key = profile.to_string_lossy().to_string();
    let seen = std::fs::read_to_string(&marker).unwrap_or_default();
    if seen.lines().any(|l| l == key) {
        return Ok(None);
    }
    std::fs::write(&marker, format!("{seen}{key}\n"))?;
    Ok(Some(format!(
        "note: kitfox is driving a real profile ({}). Its cookies, logins and history are reachable by \
         whatever controls kitfox (your agent). Prefer the default agent profile for untrusted tasks. \
         (shown once per profile)",
        profile.display()
    )))
}

pub fn log_tail(path: &Path, n: usize) -> String {
    let s = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

pub fn terminate(pid: u32, wait: Duration) -> bool {
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    let t0 = Instant::now();
    while pid_alive(pid) && t0.elapsed() < wait {
        std::thread::sleep(Duration::from_millis(100));
    }
    if pid_alive(pid) {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        std::thread::sleep(Duration::from_millis(200));
    }
    !pid_alive(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &str = "[Install4F96D1932A9F858E]\nDefault=Profiles/abc.default-release\nLocked=1\n\n\
        [Profile1]\nName=default\nIsRelative=1\nPath=Profiles/xyz.default\nDefault=1\n\n\
        [Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/abc.default-release\n\n\
        [Profile2]\nName=Work Stuff\nIsRelative=0\nPath=/data/ff/work\n\n\
        [General]\nStartWithLastProfile=1\nVersion=2\n";

    #[test]
    fn profiles_ini_install_default_wins() {
        let p = parse_profiles_ini(INI, Path::new("/home/u/.mozilla/firefox"));
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].name, "default");
        assert!(!p[0].default, "Install section overrides Default=1");
        assert_eq!(p[1].path, PathBuf::from("/home/u/.mozilla/firefox/Profiles/abc.default-release"));
        assert!(p[1].default);
        assert_eq!(p[2].name, "Work Stuff");
        assert_eq!(p[2].path, PathBuf::from("/data/ff/work"));
    }

    #[test]
    fn profiles_ini_legacy_default_and_junk() {
        let ini = "; comment\n[General]\nVersion=2\n[Profile0]\nName=a\nPath=a.x\nDefault=1\n[Profile1]\nName=broken\n";
        let p = parse_profiles_ini(ini, Path::new("/r"));
        assert_eq!(p, vec![IniProfile { name: "a".into(), path: "/r/a.x".into(), default: true }]);
    }

    #[test]
    fn zen_style_ini() {
        // Zen's profiles.ini (spaces in names, install section)
        let ini = "[Profile0]\nName=Default (release)\nIsRelative=1\nPath=krh65tp8.Default (release)\n\
                   [Install2D7D]\nDefault=krh65tp8.Default (release)\nLocked=1\n";
        let p = parse_profiles_ini(ini, Path::new("/z"));
        assert!(p[0].default);
        assert_eq!(p[0].path, PathBuf::from("/z/krh65tp8.Default (release)"));
    }

    #[test]
    fn lock_target() {
        assert_eq!(parse_lock_target("127.0.1.1:+12345"), Some(12345));
        assert_eq!(parse_lock_target("garbage"), None);
    }

    fn k(list: &[Kind]) -> Vec<Kind> {
        list.to_vec()
    }

    #[test]
    fn desktop_names_map_to_kinds() {
        for (n, want) in [
            ("zen.desktop", Some(Kind::Zen)),
            ("zen-browser.desktop", Some(Kind::Zen)),
            ("app.zen_browser.zen.desktop", Some(Kind::Zen)),
            ("firefox.desktop", Some(Kind::Firefox)),
            ("org.mozilla.firefox.desktop\n", Some(Kind::Firefox)),
            ("firefox_firefox.desktop", Some(Kind::Firefox)),
            ("librewolf.desktop", Some(Kind::LibreWolf)),
            ("floorp.desktop", Some(Kind::Floorp)),
            ("one.ablaze.floorp.desktop", Some(Kind::Floorp)),
            ("chromium.desktop", None),
            ("google-chrome.desktop", None),
            ("", None),
        ] {
            assert_eq!(kind_from_desktop(n), want, "{n:?}");
        }
    }

    #[test]
    fn process_names_map_to_kinds() {
        assert_eq!(kind_from_process("zen-bin"), Some(Kind::Zen));
        assert_eq!(kind_from_process(" firefox "), Some(Kind::Firefox));
        assert_eq!(kind_from_process("bash"), None);
    }

    #[test]
    fn auto_prefers_system_default() {
        let all = k(&[Kind::Firefox, Kind::Zen]);
        assert_eq!(
            choose_auto(Some(Kind::Zen), &k(&[Kind::Firefox]), &all),
            Some((Kind::Zen, PickReason::SystemDefault))
        );
    }

    #[test]
    fn auto_skips_default_that_is_not_installed() {
        let got = choose_auto(Some(Kind::Floorp), &[], &k(&[Kind::Firefox, Kind::Zen]));
        assert_eq!(got, Some((Kind::Zen, PickReason::FirstInstalled)));
    }

    #[test]
    fn auto_then_running_then_installed_order() {
        let all = k(&[Kind::Firefox, Kind::Zen, Kind::LibreWolf]);
        assert_eq!(choose_auto(None, &k(&[Kind::LibreWolf]), &all), Some((Kind::LibreWolf, PickReason::Running)));
        // two running: preference order decides
        assert_eq!(choose_auto(None, &k(&[Kind::Firefox, Kind::Zen]), &all), Some((Kind::Zen, PickReason::Running)));
        // a running browser that is not installed (flatpak, odd path) is ignored
        assert_eq!(choose_auto(None, &k(&[Kind::Floorp]), &all), Some((Kind::Zen, PickReason::FirstInstalled)));
        assert_eq!(
            choose_auto(None, &[], &k(&[Kind::Floorp, Kind::Firefox])),
            Some((Kind::Firefox, PickReason::FirstInstalled))
        );
        assert_eq!(choose_auto(None, &[], &[]), None);
    }

    const T: Duration = Duration::from_secs(40);

    #[test]
    fn wait_status_zero_exit_keeps_polling() {
        let zero = Some((true, "exit status: 0".to_string()));
        assert_eq!(wait_step(false, zero.clone(), Duration::from_secs(1), T), WaitStep::Wait);
        assert_eq!(wait_step(false, zero.clone(), Duration::from_secs(41), T), WaitStep::TimedOut);
        assert_eq!(wait_step(true, zero, Duration::from_secs(3), T), WaitStep::Ready);
    }

    #[test]
    fn wait_nonzero_exit_fails_fast() {
        let bad = Some((false, "exit status: 1".to_string()));
        assert_eq!(wait_step(false, bad, Duration::from_millis(200), T), WaitStep::Exited("exit status: 1".into()));
        assert_eq!(wait_step(false, None, Duration::from_secs(5), T), WaitStep::Wait);
    }

    #[test]
    fn stale_lock_only_when_unused() {
        let dir = Path::new("/home/u/.local/share/kitfox/profile/zen");
        let other = vec![(10, "/usr/bin/zen --profile /home/u/.zen/default".to_string())];
        assert!(lock_is_stale(false, &other, dir, 99));
        let user = vec![(10, format!("zen-bin --profile {} --no-remote", dir.display()))];
        assert!(!lock_is_stale(false, &user, dir, 99), "a process uses the profile");
        assert!(!lock_is_stale(true, &[], dir, 99), "lock owner is alive");
        // our own command line mentions the dir (kitfox launch --profile-dir ...): not a user
        assert!(lock_is_stale(false, &[(99, format!("kitfox launch --profile-dir {}", dir.display()))], dir, 99));
    }

    #[test]
    fn kinds_parse() {
        assert_eq!("Zen".parse::<Kind>().unwrap(), Kind::Zen);
        assert!("chrome".parse::<Kind>().is_err());
    }
}
