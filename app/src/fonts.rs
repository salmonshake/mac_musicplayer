use eframe::egui;
use eframe::epaint::text::{FontData, FontInsert, FontPriority, FontTweak, InsertFontFamily};
use std::path::PathBuf;

/// CJK font candidates on macOS.
const CANDIDATES: &[&str] = &[
    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/Library/Fonts/Arial Unicode.ttf",
];

/// Moves egui's bundled monochrome emoji fonts (the ⚙ ☰ ◐ 🔀 🔁 icons) down
/// so they sit level with the text and the drawn transport icons; since
/// egui 0.38 they lay out higher than before. Call before `install_cjk_fonts`.
pub fn lower_emoji_fonts(ctx: &egui::Context) {
    const Y_OFFSET: f32 = 0.12;
    let mut defs = egui::FontDefinitions::default();
    for name in ["NotoEmoji-Regular", "emoji-icon-font"] {
        if let Some(data) = defs.font_data.get_mut(name) {
            std::sync::Arc::make_mut(data).tweak.y_offset_factor = Y_OFFSET;
        }
    }
    ctx.set_fonts(defs);
}

/// Install CJK fonts into the egui context.
///
/// Prioritizes Hiragino for all characters (including Latin) to eliminate
/// vertical misalignment between CJK and Latin text.
///
/// Environment variables (development only):
/// - `MAPLAY_CJK_Y`: y_offset_factor override (default 0.20)
/// - `MAPLAY_CJK_SCALE`: scale override (default 1.0)
/// - `MAPLAY_CJK_PRIORITY`: "lowest" only overrides; default is "highest"
pub fn install_cjk_fonts(ctx: &egui::Context) -> Option<PathBuf> {
    for p in CANDIDATES {
        if let Ok(bytes) = std::fs::read(p) {
            let y = std::env::var("MAPLAY_CJK_Y")
                .ok()
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.20);
            let scale = std::env::var("MAPLAY_CJK_SCALE")
                .ok()
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(1.0);
            let lowest = std::env::var("MAPLAY_CJK_PRIORITY")
                .map(|v| v == "lowest")
                .unwrap_or(false);
            let priority = if lowest {
                FontPriority::Lowest
            } else {
                FontPriority::Highest
            };
            let mut data = FontData::from_owned(bytes);
            data.tweak = FontTweak {
                y_offset_factor: y,
                scale,
                ..Default::default()
            };
            ctx.add_font(FontInsert {
                name: "cjk".to_owned(),
                data,
                families: vec![
                    InsertFontFamily {
                        family: egui::FontFamily::Proportional,
                        priority,
                    },
                    InsertFontFamily {
                        family: egui::FontFamily::Monospace,
                        priority,
                    },
                ],
            });
            return Some(PathBuf::from(p));
        }
    }
    None
}
