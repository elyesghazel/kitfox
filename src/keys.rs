//! Key-combo parsing: "Enter", "ctrl+a", "Shift+Tab", "left", "F5" -> W3C key actions.

use crate::backend::KeyAction;
use anyhow::{Result, bail};

/// W3C WebDriver key value for a named key, case-insensitive. `None` for unknown names.
pub fn named_key(name: &str) -> Option<char> {
    let n = name.to_ascii_lowercase();
    let c = match n.as_str() {
        "cancel" => '\u{E001}',
        "help" => '\u{E002}',
        "backspace" | "bs" => '\u{E003}',
        "tab" => '\u{E004}',
        "clear" => '\u{E005}',
        "return" => '\u{E006}',
        "enter" => '\u{E007}',
        "shift" => '\u{E008}',
        "control" | "ctrl" => '\u{E009}',
        "alt" | "option" => '\u{E00A}',
        "pause" => '\u{E00B}',
        "escape" | "esc" => '\u{E00C}',
        "space" => '\u{E00D}',
        "pageup" | "pgup" => '\u{E00E}',
        "pagedown" | "pgdn" => '\u{E00F}',
        "end" => '\u{E010}',
        "home" => '\u{E011}',
        "arrowleft" | "left" => '\u{E012}',
        "arrowup" | "up" => '\u{E013}',
        "arrowright" | "right" => '\u{E014}',
        "arrowdown" | "down" => '\u{E015}',
        "insert" => '\u{E016}',
        "delete" | "del" => '\u{E017}',
        "meta" | "cmd" | "command" | "super" | "win" => '\u{E03D}',
        _ => {
            if let Some(num) = n.strip_prefix('f')
                && let Ok(i) = num.parse::<u32>()
                && (1..=12).contains(&i)
            {
                return char::from_u32(0xE031 + i - 1);
            }
            return None;
        }
    };
    Some(c)
}

fn is_modifier(c: char) -> bool {
    matches!(c, '\u{E008}' | '\u{E009}' | '\u{E00A}' | '\u{E03D}')
}

/// Name of an arrow key for the overlay key hints ("left", "up", ...), if `combo` is a bare arrow.
pub fn arrow_name(combo: &str) -> Option<&'static str> {
    match named_key(combo)? {
        '\u{E012}' => Some("left"),
        '\u{E013}' => Some("up"),
        '\u{E014}' => Some("right"),
        '\u{E015}' => Some("down"),
        _ => None,
    }
}

/// Parse one combo like `Control+Shift+t` into key actions: modifiers down, key down/up,
/// modifiers up in reverse order. A literal `+` key is written as `+` or `Shift++`.
pub fn parse_combo(combo: &str) -> Result<Vec<KeyAction>> {
    let combo = combo.trim();
    if combo.is_empty() {
        bail!("empty key combo");
    }
    let parts: Vec<&str> = if combo == "+" {
        vec!["+"]
    } else if let Some(head) = combo.strip_suffix("++") {
        let mut p: Vec<&str> = head.split('+').collect();
        p.push("+");
        p
    } else {
        combo.split('+').collect()
    };
    let mut keys = Vec::with_capacity(parts.len());
    for p in &parts {
        let p = p.trim();
        if p.is_empty() {
            bail!("bad key combo {combo:?}");
        }
        let mut chars = p.chars();
        let k = match (chars.next(), chars.next()) {
            (Some(c), None) => c,
            _ => match named_key(p) {
                Some(c) => c,
                None => bail!(
                    "unknown key {p:?} in {combo:?}. Use a single character or a name like \
                     Enter, Tab, Escape, Backspace, Delete, Space, Home, End, PageUp, PageDown, \
                     ArrowLeft/left, F1-F12, with modifiers Control/Ctrl, Shift, Alt, Meta"
                ),
            },
        };
        keys.push(k);
    }
    let (last, mods) = keys.split_last().expect("non-empty");
    if let Some(m) = mods.iter().find(|m| !is_modifier(**m)) {
        bail!("{combo:?}: only modifiers may come before the last key (got {m:?})");
    }
    let mut out = Vec::new();
    for m in mods {
        out.push(KeyAction::Down(m.to_string()));
    }
    out.push(KeyAction::Down(last.to_string()));
    out.push(KeyAction::Up(last.to_string()));
    for m in mods.iter().rev() {
        out.push(KeyAction::Up(m.to_string()));
    }
    Ok(out)
}

/// Key actions that type `text` character by character (`\n` becomes Enter).
pub fn type_text(text: &str) -> Vec<KeyAction> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for c in text.chars() {
        let v = if c == '\n' { '\u{E007}'.to_string() } else { c.to_string() };
        out.push(KeyAction::Down(v.clone()));
        out.push(KeyAction::Up(v));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyAction::{Down, Up};

    fn s(c: char) -> String {
        c.to_string()
    }

    #[test]
    fn single_named_key() {
        assert_eq!(parse_combo("Enter").unwrap(), vec![Down(s('\u{E007}')), Up(s('\u{E007}'))]);
        assert_eq!(parse_combo("left").unwrap(), parse_combo("ArrowLeft").unwrap());
        assert_eq!(parse_combo("F5").unwrap()[0], Down(s('\u{E035}')));
        assert_eq!(parse_combo("f12").unwrap()[0], Down(s('\u{E03C}')));
    }

    #[test]
    fn modifiers_wrap_key() {
        let a = parse_combo("ctrl+Shift+t").unwrap();
        assert_eq!(
            a,
            vec![
                Down(s('\u{E009}')),
                Down(s('\u{E008}')),
                Down("t".into()),
                Up("t".into()),
                Up(s('\u{E008}')),
                Up(s('\u{E009}')),
            ]
        );
    }

    #[test]
    fn plus_key() {
        assert_eq!(parse_combo("+").unwrap(), vec![Down("+".into()), Up("+".into())]);
        assert_eq!(parse_combo("Shift++").unwrap()[1], Down("+".into()));
    }

    #[test]
    fn errors() {
        assert!(parse_combo("").is_err());
        assert!(parse_combo("Hyper+x").is_err());
        assert!(parse_combo("a+b").is_err());
        assert!(parse_combo("ctrl+").is_err());
    }

    #[test]
    fn arrows_and_text() {
        assert_eq!(arrow_name("Down"), Some("down"));
        assert_eq!(arrow_name("Enter"), None);
        assert_eq!(type_text("a\n").len(), 4);
        assert_eq!(type_text("a\n")[2], Down(s('\u{E007}')));
    }
}
