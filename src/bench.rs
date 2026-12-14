//! Snapshot vs screenshot measurements. Timings and sizes are measured; token counts are
//! estimates: image tokens = ceil(w*h/750) (Anthropic's published approximation for images,
//! before any downscaling of very large images), text tokens ~ chars/3.2.

use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

pub fn image_tokens(w: u32, h: u32) -> u64 {
    (u64::from(w) * u64::from(h)).div_ceil(750)
}

pub fn text_tokens(chars: usize) -> u64 {
    (chars as f64 / 3.2).ceil() as u64
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Timing {
    pub median_ms: f64,
    pub p95_ms: f64,
}

impl Timing {
    pub fn from_samples(mut v: Vec<f64>) -> Self {
        if v.is_empty() {
            return Self { median_ms: 0.0, p95_ms: 0.0 };
        }
        v.sort_by(|a, b| a.total_cmp(b));
        let p95 = ((v.len() as f64 * 0.95).ceil() as usize).clamp(1, v.len()) - 1;
        Self { median_ms: round1(v[v.len() / 2]), p95_ms: round1(v[p95]) }
    }
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextResult {
    pub chars: usize,
    pub bytes: usize,
    pub refs: u32,
    pub timing: Timing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageResult {
    pub bytes: usize,
    pub width: u32,
    pub height: u32,
    pub timing: Timing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchReport {
    pub url: String,
    pub title: String,
    pub runs: u32,
    pub viewport: (u32, u32),
    pub page_height: i64,
    pub snapshot_viewport: TextResult,
    pub snapshot_full: TextResult,
    pub screenshot_png: ImageResult,
}

/// "87% fewer" / "14% more": how a text cost compares to an image cost.
pub fn compare(text: u64, img: u64) -> String {
    if img == 0 {
        return "n/a".into();
    }
    let pct = 100.0 * (text as f64 - img as f64) / img as f64;
    if pct <= 0.0 { format!("{:.0}% fewer", -pct) } else { format!("{:.0}% more", pct) }
}

impl BenchReport {
    pub fn screens(&self) -> u64 {
        if self.viewport.1 == 0 {
            return 1;
        }
        ((self.page_height as f64) / f64::from(self.viewport.1)).ceil().max(1.0) as u64
    }

    pub fn render(&self) -> String {
        let shot_tok = image_tokens(self.screenshot_png.width, self.screenshot_png.height);
        let vp_tok = text_tokens(self.snapshot_viewport.chars);
        let full_tok = text_tokens(self.snapshot_full.chars);
        let screens = self.screens();
        let saving = |text: u64, img: u64| compare(text, img);
        let mut o = String::new();
        let _ = writeln!(o, "page:     {} ({})", self.title, self.url);
        let _ = writeln!(
            o,
            "viewport: {}x{} CSS px, page height {} px ({} screens), {} runs each, median / p95",
            self.viewport.0, self.viewport.1, self.page_height, screens, self.runs
        );
        let _ = writeln!(o);
        let _ = writeln!(o, "{:<28} {:>9} {:>9} {:>14} {:>13}", "measured", "median", "p95", "size", "~tokens (est)");
        let row = |o: &mut String, name: &str, t: &Timing, size: String, tok: u64| {
            let _ = writeln!(o, "{:<28} {:>7.1}ms {:>7.1}ms {:>14} {:>13}", name, t.median_ms, t.p95_ms, size, tok);
        };
        row(
            &mut o,
            "snapshot --viewport-only",
            &self.snapshot_viewport.timing,
            format!("{} chars", self.snapshot_viewport.chars),
            vp_tok,
        );
        row(
            &mut o,
            "snapshot (full page)",
            &self.snapshot_full.timing,
            format!("{} chars", self.snapshot_full.chars),
            full_tok,
        );
        row(
            &mut o,
            &format!("screenshot PNG {}x{}", self.screenshot_png.width, self.screenshot_png.height),
            &self.screenshot_png.timing,
            format!("{:.1} KB", self.screenshot_png.bytes as f64 / 1024.0),
            shot_tok,
        );
        let _ = writeln!(o);
        let _ = writeln!(
            o,
            "estimate: viewport snapshot uses {} tokens than one screenshot ({} vs {})",
            saving(vp_tok, shot_tok),
            vp_tok,
            shot_tok
        );
        let _ = writeln!(
            o,
            "estimate: full-page snapshot vs {} screenshots to see the whole page: {} ({} vs {})",
            screens,
            saving(full_tok, shot_tok * screens),
            full_tok,
            shot_tok * screens
        );
        let _ = writeln!(
            o,
            "speed:    viewport snapshot {:.1}x faster than a screenshot (median)",
            if self.snapshot_viewport.timing.median_ms > 0.0 {
                self.screenshot_png.timing.median_ms / self.snapshot_viewport.timing.median_ms
            } else {
                0.0
            }
        );
        let _ = writeln!(
            o,
            "(token counts are estimates: image = ceil(w*h/750), text = chars/3.2; snapshots measured uncapped)"
        );
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_wording() {
        assert_eq!(compare(60, 1229), "95% fewer");
        assert_eq!(compare(1403, 1229), "14% more");
        assert_eq!(compare(5, 0), "n/a");
    }

    #[test]
    fn estimates() {
        assert_eq!(image_tokens(900, 760), 912);
        assert_eq!(image_tokens(1280, 800), 1366);
        assert_eq!(text_tokens(32), 10);
        assert_eq!(text_tokens(33), 11);
    }

    #[test]
    fn timing_stats() {
        let t = Timing::from_samples(vec![5.0, 1.0, 3.0, 2.0, 4.0]);
        assert_eq!(t.median_ms, 3.0);
        assert_eq!(t.p95_ms, 5.0);
    }
}
