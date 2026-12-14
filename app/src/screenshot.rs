//! Development screenshot capture: environment variable `MAPLAY_SCREENSHOT` triggers
//! a single PNG output, then the app closes itself.
//!
//! With `MAPLAY_SCREENSHOT` set, these also shape what is captured:
//! - `MAPLAY_THEME=light|dark` — theme (not saved)
//! - `MAPLAY_NAV=albums|artists|genres|album` — view (`album` = the first album)
//! - `MAPLAY_PLAY=<row>` — play that row of the view, muted unless
//!   `MAPLAY_VOLUME=<0-100>` is given (only for silent demo libraries)
//! - `MAPLAY_SELECT=<row>` — select that row
//! - `MAPLAY_WINDOW=<width>x<height>` — window size in points

use eframe::egui;
use maplay_core::settings::ThemeMode;
use std::path::PathBuf;

use crate::state::{self, AppState, Nav};

/// Screenshot capture plus the view set-up requested by environment variables.
pub struct DevHooks {
    shot: Screenshotter,
    open_album: bool,
    play: Option<usize>,
    select: Option<usize>,
    volume: f32,
}

impl DevHooks {
    /// Returns `Some` only when `MAPLAY_SCREENSHOT` is set.
    pub fn from_env() -> Option<Self> {
        let shot = Screenshotter::from_env()?;
        let index = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<usize>().ok());
        Some(Self {
            shot,
            open_album: std::env::var("MAPLAY_NAV").is_ok_and(|v| v == "album"),
            play: index("MAPLAY_PLAY"),
            select: index("MAPLAY_SELECT"),
            volume: index("MAPLAY_VOLUME").map_or(0.0, |v| v.min(100) as f32 / 100.0),
        })
    }

    /// Theme and list views, applied once at startup.
    pub fn apply_startup(&self, ctx: &egui::Context, s: &mut AppState) {
        if let Some(t) = std::env::var("MAPLAY_THEME")
            .ok()
            .and_then(|v| ThemeMode::from_str_opt(&v))
        {
            ctx.set_theme(state::theme_pref(t));
        }
        match std::env::var("MAPLAY_NAV").as_deref() {
            Ok("albums") => s.set_nav(Nav::Albums),
            Ok("artists") => s.set_nav(Nav::Artists),
            Ok("genres") => s.set_nav(Nav::Genres),
            _ => {}
        }
    }

    /// Call every frame. Once the initial scan is done (its reload clears the
    /// selection) opens the album and plays / selects rows, then captures.
    pub fn tick(&mut self, ctx: &egui::Context, s: &mut AppState) {
        if !s.scanning {
            if std::mem::take(&mut self.open_album) {
                s.set_nav(Nav::Albums);
                if let Some(k) = s.albums.first().map(|a| a.album_key.clone()) {
                    s.set_nav(Nav::Album(k));
                }
            }
            if let Some(i) = self.play.take() {
                s.player.set_volume(self.volume);
                s.play_from(i);
            }
            if let Some(i) = self.select.take() {
                s.selected_track = Some(i);
            }
        }
        self.shot.tick(ctx, s.scanning);
    }
}

/// Window size from `MAPLAY_WINDOW=<w>x<h>`, only in screenshot mode.
pub fn window_size() -> Option<[f32; 2]> {
    std::env::var_os("MAPLAY_SCREENSHOT")?;
    let v = std::env::var("MAPLAY_WINDOW").ok()?;
    let (w, h) = v.split_once('x')?;
    Some([w.trim().parse().ok()?, h.trim().parse().ok()?])
}

/// Captures one screenshot when the `MAPLAY_SCREENSHOT` environment variable is set.
pub struct Screenshotter {
    png: PathBuf,
    frames: u32,
    /// Receives the image once requested (egui hands it to a callback).
    shot: Option<std::sync::mpsc::Receiver<std::sync::Arc<egui::ColorImage>>>,
    done: bool,
}

impl Screenshotter {
    /// Returns `Some` when `MAPLAY_SCREENSHOT` is set, otherwise `None`.
    pub fn from_env() -> Option<Self> {
        let png = std::env::var_os("MAPLAY_SCREENSHOT")?;
        Some(Self {
            png: PathBuf::from(png),
            frames: 0,
            shot: None,
            done: false,
        })
    }

    /// Call every frame. Waits while `scanning` is true (max 600 frames).
    pub fn tick(&mut self, ctx: &egui::Context, scanning: bool) {
        if self.done {
            return;
        }
        ctx.request_repaint();
        self.frames += 1;

        if let Some(image) = self.shot.as_ref().and_then(|rx| rx.try_recv().ok()) {
            if let Err(e) = self.save(&image) {
                eprintln!("screenshot failed: {e}");
            }
            self.done = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        let ready = (!scanning && self.frames >= 30) || self.frames >= 600;
        if ready && self.shot.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            self.shot = Some(rx);
            ctx.request_screenshot(move |image| {
                let _ = tx.send(image);
            });
        }
    }

    fn save(&self, img: &egui::ColorImage) -> std::io::Result<()> {
        let bmp = self.png.with_extension("bmp");
        std::fs::write(&bmp, encode_bmp(img))?;
        let st = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "png"])
            .arg(&bmp)
            .arg("--out")
            .arg(&self.png)
            .output()?;
        let _ = std::fs::remove_file(&bmp);
        if !st.status.success() {
            return Err(std::io::Error::other("sips failed"));
        }
        Ok(())
    }
}

/// Encodes a ColorImage as a 24-bit BMP (bottom-up, 4-byte row padding).
pub fn encode_bmp(img: &egui::ColorImage) -> Vec<u8> {
    let w = img.width();
    let h = img.height();
    let row_size = (w * 3 + 3) & !3; // 4-byte aligned
    let padding = row_size - w * 3;
    let data_size = row_size * h;
    let file_size = 54 + data_size;

    let mut buf = Vec::with_capacity(file_size);

    // BMP file header (14 bytes)
    buf.extend_from_slice(b"BM");
    buf.extend_from_slice(&(file_size as u32).to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&54u32.to_le_bytes());

    // BITMAPINFOHEADER (40 bytes)
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&(w as i32).to_le_bytes());
    buf.extend_from_slice(&(h as i32).to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&24u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&(data_size as u32).to_le_bytes());
    buf.extend_from_slice(&2835i32.to_le_bytes());
    buf.extend_from_slice(&2835i32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());

    // Pixel data: bottom-up, BGR, rows padded to 4 bytes
    for y in (0..h).rev() {
        for p in &img.pixels()[y * w..(y + 1) * w] {
            buf.extend_from_slice(&[p.b(), p.g(), p.r()]);
        }
        buf.resize(buf.len() + padding, 0);
    }

    buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Color32, ColorImage};

    #[test]
    fn encode_bmp_basic() {
        let img = ColorImage::new([2, 1], vec![Color32::RED, Color32::BLUE]);
        let data = encode_bmp(&img);

        // Header: "BM"
        assert_eq!(&data[0..2], b"BM");

        // File length: 54 + (2*3 + 0) = 60
        assert_eq!(data.len(), 54 + 8);

        // First pixel (top-left = RED) → BGR = [0, 0, 255]
        let start = 54usize;
        assert_eq!(data[start], 0); // B
        assert_eq!(data[start + 1], 0); // G
        assert_eq!(data[start + 2], 255); // R
    }
}
