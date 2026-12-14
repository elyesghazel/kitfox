//! Screen recording: a capture loop of JPEG frames over the backend, encoded with ffmpeg.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Timestamped frames on disk, turned into an ffmpeg concat list with real frame durations.
pub struct Frames {
    pub dir: PathBuf,
    pub times_ms: Vec<(String, u64)>,
}

impl Frames {
    pub fn concat_list(&self) -> String {
        let mut txt = String::new();
        for (k, (f, t)) in self.times_ms.iter().enumerate() {
            let next = self.times_ms.get(k + 1).map(|x| x.1).unwrap_or(t + 100);
            txt.push_str(&format!("file '{f}'\nduration {:.3}\n", (next.saturating_sub(*t)) as f64 / 1000.0));
        }
        if let Some((f, _)) = self.times_ms.last() {
            // the concat demuxer ignores the last duration unless the file is repeated
            txt.push_str(&format!("file '{f}'\n"));
        }
        txt
    }

    pub fn duration_s(&self) -> f64 {
        match (self.times_ms.first(), self.times_ms.last()) {
            (Some(a), Some(b)) => (b.1 - a.1) as f64 / 1000.0,
            _ => 0.0,
        }
    }
}

pub fn ffmpeg_available() -> bool {
    crate::browser::which("ffmpeg").is_some()
}

/// Encode frames to an H.264 MP4 at a constant `fps`, even dimensions, max 1280 px wide.
pub async fn encode(frames: &Frames, out: &Path, fps: u32) -> Result<()> {
    if frames.times_ms.is_empty() {
        bail!("no frames were captured");
    }
    let list = frames.dir.join("list.txt");
    std::fs::write(&list, frames.concat_list())?;
    let vf = format!("fps={fps},scale='min(1280,iw)':-2,format=yuv420p");
    let status = tokio::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list)
        .args(["-vf", &vf, "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-movflags", "+faststart"])
        .arg(out)
        .status()
        .await
        .context("running ffmpeg")?;
    if !status.success() {
        bail!("ffmpeg failed ({status}); frames kept in {}", frames.dir.display());
    }
    Ok(())
}

pub fn frame_interval(fps: u32) -> Duration {
    Duration::from_micros(1_000_000 / u64::from(fps.clamp(1, 60)))
}

/// Width and height of a PNG or JPEG image, read from its header.
pub fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() > 24 && &b[..8] == b"\x89PNG\r\n\x1a\n" {
        let w = u32::from_be_bytes(b[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(b[20..24].try_into().ok()?);
        return Some((w, h));
    }
    if b.len() > 4 && b[0] == 0xFF && b[1] == 0xD8 {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = b[i + 1];
            let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
            if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
                let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
                return Some((w, h));
            }
            i += 2 + len;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concat_list_uses_real_durations() {
        let f = Frames {
            dir: "/x".into(),
            times_ms: vec![("a.jpg".into(), 0), ("b.jpg".into(), 40), ("c.jpg".into(), 140)],
        };
        assert_eq!(
            f.concat_list(),
            "file 'a.jpg'\nduration 0.040\nfile 'b.jpg'\nduration 0.100\nfile 'c.jpg'\nduration 0.100\nfile 'c.jpg'\n"
        );
        assert!((f.duration_s() - 0.14).abs() < 1e-9);
    }

    #[test]
    fn png_size() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&1280u32.to_be_bytes());
        png.extend_from_slice(&720u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        assert_eq!(image_size(&png), Some((1280, 720)));
    }

    #[test]
    fn jpeg_size() {
        // SOI, APP0 (len 4, 2 payload bytes), SOF0 with h=600 w=800
        let jpg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x02, 0x58, 0x03, 0x20, 0x03,
        ];
        assert_eq!(image_size(&jpg), Some((800, 600)));
    }
}
