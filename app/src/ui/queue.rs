//! Up Next panel: shows upcoming queued tracks with click-to-jump.

use crate::state::AppState;
use crate::ui::tracks::format_duration;
use eframe::egui;

const ROW_HEIGHT: f32 = 30.0;

fn row_label(title: &str, artist: &str) -> String {
    format!("{title} — {artist}")
}

/// Show the "Up Next" right panel.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    egui::Panel::right("queue")
        .exact_size(300.0)
        .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(crate::style::PANEL_MARGIN))
        .show(ui, |ui| {
            ui.heading("Up Next");
            ui.separator();

            let upcoming: &[usize] = &state.now.upcoming;
            if upcoming.is_empty() {
                ui.label(egui::RichText::new("No upcoming tracks").weak());
                return;
            }

            let mut jump_to: Option<usize> = None;
            egui::ScrollArea::vertical()
                .id_salt("up_next")
                .auto_shrink([false, false])
                .show_rows(ui, ROW_HEIGHT, upcoming.len(), |ui, range| {
                    let width = ui.available_width();
                    let Some(rows) = upcoming.get(range) else {
                        return;
                    };
                    for &idx in rows {
                        let Some(track) = state.queue_items.get(idx) else {
                            continue;
                        };
                        let label = row_label(&track.title, &track.artist);
                        let b = egui::Button::new(())
                            .left_text(&label)
                            .right_text(format_duration(track.duration_ms))
                            .truncate()
                            .frame_when_inactive(true)
                            .min_size(egui::vec2(width, ROW_HEIGHT));
                        if ui.add(b).clicked() {
                            jump_to = Some(idx);
                        }
                    }
                });
            if let Some(idx) = jump_to {
                state.player.jump_to_item(idx);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_label_matches_previous_format() {
        assert_eq!(row_label("Title", "Artist"), "Title — Artist");
        assert_eq!(row_label("", ""), " — ");
    }
}
