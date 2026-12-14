//! Page snapshots: the in-page collector (`page.js`) returns structured lines; this module
//! turns them into compact, deterministic text, and parses action targets (`@e3`, css, text).

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write as _;

/// The in-page runtime: snapshot collector, target resolution and small action helpers.
pub const PAGE_JS: &str = include_str!("page.js");

/// Build an isolated-realm function body that ensures the runtime exists, then runs `call`
/// (an expression using `__kfrt`).
pub fn runtime_call(call: &str) -> String {
    format!("if(!globalThis.__kfrt){{{PAGE_JS}}}\nreturn {call};")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SnapshotOpts {
    /// Only elements that intersect the viewport.
    #[serde(default)]
    pub viewport_only: bool,
    /// Cap on the body text in characters (0 = no cap).
    #[serde(default = "default_max_chars")]
    pub max_chars: usize,
    /// Return the raw structured snapshot instead of text.
    #[serde(default)]
    pub json: bool,
    /// Keep every href, even ones that only repeat the link text, uncut.
    #[serde(default)]
    pub hrefs: bool,
}

pub fn default_max_chars() -> usize {
    8000
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Element {
    #[serde(rename = "ref")]
    pub r#ref: String,
    pub role: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "type")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub states: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Seg {
    Text(String),
    El(Box<Element>),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Line {
    /// Block kind: h1..h6, li, or none for plain text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub k: Option<String>,
    pub s: Vec<Seg>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub title: String,
    pub url: String,
    pub vw: u32,
    pub vh: u32,
    pub sy: i64,
    pub sh: i64,
    pub lines: Vec<Line>,
    pub refs: u32,
    #[serde(default)]
    pub capped: bool,
}

fn quote(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
}

/// Standalone form: `@e3 textbox "Email" (email) = "a@b.c" [required]`.
pub fn format_element(e: &Element) -> String {
    let mut s = format!("@{} {}", e.r#ref, e.role);
    if !e.name.is_empty() {
        let _ = write!(s, " {}", quote(&e.name));
    }
    if let Some(t) = &e.kind {
        let _ = write!(s, " ({t})");
    }
    if let Some(v) = &e.value {
        let _ = write!(s, " = {}", quote(v));
    }
    if let Some(p) = &e.placeholder {
        let _ = write!(s, " placeholder={}", quote(p));
    }
    let mut flags: Vec<String> = Vec::new();
    match &e.checked {
        Some(Value::Bool(true)) => flags.push("checked".into()),
        Some(Value::Bool(false)) => flags.push("unchecked".into()),
        Some(Value::String(m)) => flags.push(m.clone()),
        _ => {}
    }
    flags.extend(e.states.iter().cloned());
    if !flags.is_empty() {
        let _ = write!(s, " [{}]", flags.join(", "));
    }
    if !e.options.is_empty() {
        let more = e.more.map(|m| format!("|+{m} more")).unwrap_or_default();
        let _ = write!(s, " {{{}{more}}}", e.options.join("|"));
    }
    if let Some(h) = &e.href {
        let _ = write!(s, " -> {h}");
    }
    s
}

/// Inline form inside running text: links read as `[Tokyo @e12]`, other controls keep their role.
fn format_inline(e: &Element) -> String {
    if e.role == "link" { format!("[{} @{}]", e.name, e.r#ref) } else { format!("[{}]", format_element(e)) }
}

pub fn format_line(l: &Line) -> String {
    let prefix = match l.k.as_deref() {
        Some(k) if k.len() == 2 && k.starts_with('h') => {
            let n = k[1..].parse::<usize>().unwrap_or(2).clamp(1, 6);
            format!("{} ", "#".repeat(n))
        }
        Some("li") => "- ".to_string(),
        _ => String::new(),
    };
    let els: Vec<&Element> =
        l.s.iter().filter_map(|s| if let Seg::El(e) = s { Some(e.as_ref()) } else { None }).collect();
    let only_space_text = l.s.iter().all(|s| match s {
        Seg::Text(t) => t.trim().is_empty(),
        Seg::El(_) => true,
    });
    let body = if els.len() == 1 && only_space_text {
        format_element(els[0])
    } else {
        let mut out = String::new();
        for s in &l.s {
            match s {
                Seg::Text(t) => out.push_str(t),
                Seg::El(e) => out.push_str(&format_inline(e)),
            }
        }
        collapse_ws(&out)
    };
    format!("{prefix}{body}")
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            space = true;
        } else {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
    }
    out
}

/// Render the snapshot as text. `max_chars` caps the body (0 = unlimited).
pub fn format_snapshot(s: &Snapshot, max_chars: usize, viewport_only: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "page: {}", if s.title.is_empty() { "(untitled)" } else { &s.title });
    let _ = writeln!(out, "url: {}", s.url);
    let pages = if s.vh > 0 { (s.sh as f64 / s.vh as f64).ceil().max(1.0) as i64 } else { 1 };
    let _ = writeln!(
        out,
        "view: {}x{}, scroll {} of {} ({} screen{}), {} refs{}",
        s.vw,
        s.vh,
        s.sy,
        (s.sh - s.vh as i64).max(0),
        pages,
        if pages == 1 { "" } else { "s" },
        s.refs,
        if viewport_only { ", viewport only" } else { "" }
    );
    out.push_str("---\n");
    let mut used = 0usize;
    for (i, line) in s.lines.iter().enumerate() {
        let text = format_line(line);
        if text.is_empty() {
            continue;
        }
        if max_chars > 0 && used + text.len() + 1 > max_chars && used > 0 {
            let rest = s.lines.len() - i;
            let _ = writeln!(
                out,
                "[... truncated at {max_chars} chars, {rest} more lines. Use --max-chars N (0 = no limit), \
                 or scroll and use --viewport-only]"
            );
            return out;
        }
        used += text.len() + 1;
        out.push_str(&text);
        out.push('\n');
    }
    if s.capped {
        out.push_str("[... page too large, stopped after 60000 nodes]\n");
    }
    out
}

/// What an action points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// `@e12` from the latest snapshot.
    Ref(String),
    /// `css:main button.primary`
    Css(String),
    /// `text:Sign in`
    Text(String),
    /// Anything else: tried as a CSS selector first, then as visible text / accessible name.
    Auto(String),
}

impl Target {
    pub fn parse(s: &str) -> Result<Self> {
        let s = s.trim();
        if s.is_empty() {
            bail!("empty target. Use @e3 (from `kitfox snapshot`), a CSS selector, or visible text");
        }
        if let Some(r) = s.strip_prefix("css:") {
            return Ok(Target::Css(r.trim().to_string()));
        }
        if let Some(r) = s.strip_prefix("text:") {
            return Ok(Target::Text(r.trim().to_string()));
        }
        let bare = s.strip_prefix('@').unwrap_or(s);
        if bare.len() > 1 && bare.starts_with('e') && bare[1..].bytes().all(|b| b.is_ascii_digit()) {
            return Ok(Target::Ref(bare.to_string()));
        }
        if s.starts_with('@') {
            bail!("{s:?} is not a ref. Refs look like @e12 and come from `kitfox snapshot`");
        }
        Ok(Target::Auto(s.to_string()))
    }

    pub fn to_js(&self) -> Value {
        let (kind, q) = match self {
            Target::Ref(q) => ("ref", q),
            Target::Css(q) => ("css", q),
            Target::Text(q) => ("text", q),
            Target::Auto(q) => ("auto", q),
        };
        json!({ "kind": kind, "q": q })
    }

    pub fn describe(&self) -> String {
        match self {
            Target::Ref(r) => format!("@{r}"),
            Target::Css(q) | Target::Text(q) | Target::Auto(q) => q.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(r: &str, role: &str, name: &str) -> Element {
        Element { r#ref: r.into(), role: role.into(), name: name.into(), ..Default::default() }
    }

    #[test]
    fn element_forms() {
        let mut e = el("e3", "textbox", "Email");
        e.kind = Some("email".into());
        e.value = Some("a@b.c".into());
        e.states = vec!["required".into()];
        assert_eq!(format_element(&e), r#"@e3 textbox "Email" (email) = "a@b.c" [required]"#);

        let mut c = el("e4", "checkbox", "Remember me");
        c.checked = Some(Value::Bool(false));
        assert_eq!(format_element(&c), r#"@e4 checkbox "Remember me" [unchecked]"#);

        let mut l = el("e5", "link", "Tokyo");
        l.href = Some("/wiki/Tokyo".into());
        assert_eq!(format_element(&l), r#"@e5 link "Tokyo" -> /wiki/Tokyo"#);

        let mut s = el("e6", "combobox", "Size");
        s.value = Some("M".into());
        s.options = vec!["S".into(), "M".into()];
        s.more = Some(3);
        assert_eq!(format_element(&s), r#"@e6 combobox "Size" = "M" {S|M|+3 more}"#);

        assert_eq!(format_element(&el("e7", "button", "")), "@e7 button");
    }

    #[test]
    fn lines_inline_and_standalone() {
        let mut link = el("e1", "link", "mollusc");
        link.href = Some("/wiki/Mollusca".into());
        let para = Line {
            k: None,
            s: vec![
                Seg::Text("An  octopus is a ".into()),
                Seg::El(Box::new(link.clone())),
                Seg::Text(" of the\norder.".into()),
            ],
        };
        assert_eq!(format_line(&para), "An octopus is a [mollusc @e1] of the order.");

        let solo = Line { k: Some("li".into()), s: vec![Seg::El(Box::new(link))] };
        assert_eq!(format_line(&solo), r#"- @e1 link "mollusc" -> /wiki/Mollusca"#);

        let h = Line { k: Some("h2".into()), s: vec![Seg::Text("Anatomy".into())] };
        assert_eq!(format_line(&h), "## Anatomy");

        let b = el("e2", "button", "Go");
        let mixed = Line { k: None, s: vec![Seg::Text("Search ".into()), Seg::El(Box::new(b))] };
        assert_eq!(format_line(&mixed), r#"Search [@e2 button "Go"]"#);
    }

    fn snap(lines: Vec<Line>) -> Snapshot {
        Snapshot {
            title: "T".into(),
            url: "http://x/".into(),
            vw: 800,
            vh: 600,
            sy: 0,
            sh: 1800,
            refs: 1,
            capped: false,
            lines,
        }
    }

    fn text(s: &str) -> Line {
        Line { k: None, s: vec![Seg::Text(s.into())] }
    }

    #[test]
    fn header_and_truncation() {
        let s = snap(vec![text("aaaa"), text("aaaa"), text("bbbb"), text("cccc")]);
        let full = format_snapshot(&s, 0, false);
        assert!(
            full.starts_with("page: T\nurl: http://x/\nview: 800x600, scroll 0 of 1200 (3 screens), 1 refs\n---\n")
        );
        assert_eq!(full.matches("aaaa").count(), 2, "repeated lines are kept");
        assert!(full.contains("cccc"));

        let cut = format_snapshot(&s, 10, false);
        assert!(cut.contains("aaaa\naaaa\n"));
        assert!(!cut.contains("bbbb"));
        assert!(cut.contains("[... truncated at 10 chars, 2 more lines."));
    }

    #[test]
    fn parses_page_json() {
        let v = json!({"title":"t","url":"u","vw":1,"vh":1,"sy":0,"sh":1,"refs":1,
            "lines":[{"k":"h1","s":["Hi ",{"ref":"e1","role":"link","name":"x","href":"/x"}]}]});
        let s: Snapshot = serde_json::from_value(v).unwrap();
        assert_eq!(format_line(&s.lines[0]), "# Hi [x @e1]");
    }

    #[test]
    fn targets() {
        assert_eq!(Target::parse("@e12").unwrap(), Target::Ref("e12".into()));
        assert_eq!(Target::parse("e3").unwrap(), Target::Ref("e3".into()));
        assert_eq!(Target::parse("css:#go").unwrap(), Target::Css("#go".into()));
        assert_eq!(Target::parse("text:Sign in").unwrap(), Target::Text("Sign in".into()));
        assert_eq!(Target::parse("New Game").unwrap(), Target::Auto("New Game".into()));
        assert_eq!(Target::parse("button.primary").unwrap(), Target::Auto("button.primary".into()));
        assert_eq!(Target::parse("email").unwrap(), Target::Auto("email".into()));
        assert!(Target::parse("@foo").is_err());
        assert!(Target::parse("  ").is_err());
        assert_eq!(Target::Ref("e2".into()).to_js(), json!({"kind":"ref","q":"e2"}));
    }
}
