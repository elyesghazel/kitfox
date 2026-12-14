//! Where kitfox keeps its runtime files (socket, state, logs) and data (agent profile).

use anyhow::{Context, Result};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// `$XDG_RUNTIME_DIR/kitfox`, or `/tmp/kitfox-<uid>` when there is no runtime dir.
/// Created with mode 0700 because the socket inside grants full browser control.
pub fn runtime_dir() -> Result<PathBuf> {
    let dir = match std::env::var_os("KITFOX_RUNTIME_DIR") {
        Some(d) => PathBuf::from(d),
        None => match dirs::runtime_dir() {
            Some(d) => d.join("kitfox"),
            None => std::env::temp_dir().join(format!("kitfox-{}", unsafe { libc::getuid() })),
        },
    };
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}

pub fn socket_path() -> Result<PathBuf> {
    Ok(runtime_dir()?.join("daemon.sock"))
}

pub fn state_path() -> Result<PathBuf> {
    Ok(runtime_dir()?.join("state.json"))
}

pub fn daemon_log() -> Result<PathBuf> {
    Ok(runtime_dir()?.join("daemon.log"))
}

pub fn browser_log() -> Result<PathBuf> {
    Ok(runtime_dir()?.join("browser.log"))
}

/// `~/.local/share/kitfox` (or the platform equivalent).
pub fn data_dir() -> Result<PathBuf> {
    let base = dirs::data_local_dir().context("no data directory (is $HOME set?)")?;
    let dir = base.join("kitfox");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// The dedicated agent profile used when no `--profile` is given.
pub fn agent_profile_dir() -> Result<PathBuf> {
    Ok(data_dir()?.join("profile"))
}
