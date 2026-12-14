//! Top toolbar: search box, status text, settings menu and theme toggle.

use eframe::egui;
use maplay_core::coreaudio::device;
use maplay_core::settings::ThemeMode;

use crate::state::{AppState, Nav};
use crate::ui::tracks::count;

/// Show the top toolbar panel.
pub fn show(ui: &mut egui::Ui, state: &mut AppState) {
    egui::Panel::top("toolbar")
        .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(16, 8)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                search_box(ui, state);
                // Right side, laid out from the right edge.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    theme_button(ui, state);
                    ui.add_space(8.0);
                    settings_menu(ui, state);
                    ui.add_space(12.0);
                    ui.label(status_text(state));
                });
            });
        });
}

/// Search field: ⌘F focuses it, Esc clears it.
fn search_box(ui: &mut egui::Ui, state: &mut AppState) {
    let mut q = state.search.clone();
    let resp = ui.add(
        egui::TextEdit::singleline(&mut q)
            .id(egui::Id::unique("search_box"))
            .hint_text("Search")
            .desired_width(320.0),
    );
    if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
        resp.request_focus();
    }
    if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        q.clear();
    }
    state.set_search(q);
}

/// Cycles System → Light → Dark.
fn theme_button(ui: &mut egui::Ui, state: &mut AppState) {
    let mode = state.settings.theme;
    let (icon, name) = match mode {
        ThemeMode::System => ("◐", "System"),
        ThemeMode::Light => ("☀", "Light"),
        // "☾" is missing from the bundled fonts.
        ThemeMode::Dark => ("🌙", "Dark"),
    };
    let clicked = ui
        .add(egui::Button::new(egui::RichText::new(icon).size(16.0)).frame(false))
        .on_hover_text(format!("Theme: {name}"))
        .clicked();
    if clicked {
        let ctx = ui.ctx().clone();
        state.set_theme(&ctx, mode.next());
    }
}

/// ⚙ menu: bit-perfect / hog mode and the output device. Stays open while
/// options are toggled.
fn settings_menu(ui: &mut egui::Ui, state: &mut AppState) {
    let gear = egui::Button::new(egui::RichText::new("⚙").size(16.0)).frame(false);
    egui::containers::menu::MenuButton::from_button(gear)
        .config(
            egui::containers::menu::MenuConfig::new()
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
        )
        .ui(ui, |ui| {
            output_mode_options(ui, state);
            ui.separator();
            output_device_options(ui, state);
        });
}

fn output_mode_options(ui: &mut egui::Ui, state: &mut AppState) {
    let available = state.now.bit_perfect_available;
    let mut bp = state.settings.bit_perfect;
    // Allow turning it off even when the device no longer supports it.
    let r = ui
        .add_enabled(
            available || bp,
            egui::Checkbox::new(&mut bp, "Bit-perfect mode"),
        )
        .on_hover_text("Match the device sample rate to each track; volume fixed at 100%");
    if r.changed() {
        state.set_bit_perfect(bp);
    }
    if !available {
        ui.label(
            egui::RichText::new("Not available on Bluetooth or AirPlay outputs")
                .small()
                .weak(),
        );
    }

    let mut hog = state.settings.hog_mode;
    let r = ui
        .add_enabled(
            state.settings.bit_perfect,
            egui::Checkbox::new(&mut hog, "Exclusive access (hog mode)"),
        )
        .on_hover_text("Other apps cannot play sound while this app uses the device");
    if r.changed() {
        state.set_hog_mode(hog);
    }
}

fn output_device_options(ui: &mut egui::Ui, state: &mut AppState) {
    ui.label(egui::RichText::new("Output").small().strong().weak());
    // Queried only while the menu is open.
    let devices = device::output_devices().unwrap_or_default();
    let current = state.settings.output_device.clone();
    if ui.radio(current.is_none(), "System default").clicked() && current.is_some() {
        state.set_output_device(None);
    }
    for d in &devices {
        let selected = current.as_deref() == Some(d.uid.as_str());
        let label = if d.is_bit_perfect_capable() {
            d.name.clone()
        } else {
            format!("{} (wireless)", d.name)
        };
        if ui.radio(selected, label).clicked() && !selected {
            state.set_output_device(Some(d.uid.clone()));
        }
    }
}

/// Status text: `state.status` when non-empty, otherwise a count for the view.
fn status_text(state: &AppState) -> String {
    if !state.status.is_empty() {
        return state.status.clone();
    }
    match &state.nav {
        Nav::AllTracks | Nav::Album(_) | Nav::Artist(_) | Nav::Genre(_) | Nav::Playlist(_) => {
            count(state.tracks.len(), "track", "tracks")
        }
        Nav::Albums => count(state.albums.len(), "album", "albums"),
        Nav::Artists => count(state.artists.len(), "artist", "artists"),
        Nav::Genres => count(state.genres.len(), "genre", "genres"),
    }
}
