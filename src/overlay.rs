//! The in-page "agent cursor" overlay. Purely visual: real input goes through the backend.

use serde_json::Value;

const OVERLAY_JS: &str = include_str!("overlay.js");

/// Overlay source with the cursor label filled in. `autostart` turns the glow and cursor on
/// as soon as the script runs (used for the init script, so the overlay survives navigations).
pub fn source(agent_name: &str, autostart: bool) -> String {
    let name = serde_json::to_string(agent_name).unwrap_or_else(|_| "\"agent\"".into());
    OVERLAY_JS.replace("__KF_AGENT_NAME__", &name).replace("__KF_AUTOSTART__", if autostart { "true" } else { "false" })
}

/// Function body (isolated realm) that installs the overlay if missing, then runs `calls`
/// (statements using `__kf`). Errors inside are swallowed: the overlay must never break an action.
pub fn call(agent_name: &str, calls: &str) -> String {
    format!(
        "if(!globalThis.__kf){{{}}}\ntry{{const __k=globalThis.__kf;{calls}}}catch(e){{}}\nreturn null;",
        source(agent_name, true)
    )
}

pub fn js_str(s: &str) -> String {
    Value::String(s.to_string()).to_string()
}

/// Caption text for an action, shortened so the pill stays on one line.
pub fn caption(verb: &str, what: &str) -> String {
    let what: String = if what.chars().count() > 48 {
        what.chars().take(47).chain(std::iter::once('…')).collect()
    } else {
        what.to_string()
    };
    if what.is_empty() { verb.to_string() } else { format!("{verb} \"{what}\"") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_replaced() {
        let s = source("Claude \"Fox\"", false);
        assert!(s.contains(r#"const AGENT = "Claude \"Fox\"";"#));
        assert!(!s.contains("__KF_"));
        assert!(s.contains("if (false) api.start()"));
    }

    #[test]
    fn captions() {
        assert_eq!(caption("click", "New Game"), "click \"New Game\"");
        assert_eq!(caption("scroll down", ""), "scroll down");
        assert_eq!(caption("type", &"x".repeat(60)).chars().count(), "type \"\"".len() + 48);
    }
}
