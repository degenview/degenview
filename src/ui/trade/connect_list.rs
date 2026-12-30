//! What the trading screens show when no venue is enabled: the list of places to trade, each to
//! be chosen. Nothing is connected, and nothing is sent anywhere, until the user picks one.

use eframe::egui;

use crate::i18n::{tr, tr_c};
use crate::model::broker::venue::TradingVenue;
use crate::trading::model::{VenueInfo, VenueKind};
use crate::ui::broker::badge::LIVE;
use crate::ui::kit::{self, Tone};
use crate::ui::theme;

/// Draws the list; returns the venue whose button was pressed.
pub fn show(ui: &mut egui::Ui, venues: &[VenueInfo]) -> Option<TradingVenue> {
    let mut chosen = None;
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.label(kit::text(
            tr!("Choose where to trade"),
            kit::size::TITLE2,
            kit::SEMIBOLD,
            theme::text_primary(),
        ));
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(kit::text(
                tr!(
                    "Nothing is connected until you choose. You can add or remove places at any time in Settings."
                ),
                kit::size::CAPTION + 1.0,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .wrap(),
        );
    });
    ui.add_space(16.0);
    for info in venues {
        egui::Frame::new()
            .fill(theme::quaternary(0.35))
            .stroke(egui::Stroke::new(
                1.0,
                theme::with_alpha(theme::separator(), 0.5),
            ))
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (label, tone) = match info.kind {
                    VenueKind::Live => (tr!("Real money"), Tone::Warning),
                    VenueKind::Test => (tr_c!("test environment badge", "Test"), Tone::Neutral),
                    VenueKind::Simulated => (tr!("Simulated"), Tone::Neutral),
                };
                let name = kit::galley(
                    ui,
                    &info.name,
                    kit::size::BODY,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                    f32::INFINITY,
                );
                let room =
                    ui.available_width() - kit::sheet_button_width(ui, tr!("Connect"), false) - 8.0;
                // A badge that has no room between the name and the button goes under them, and a
                // name that has none by itself is broken in two.
                let fits = name.size().x + 8.0 + kit::status_badge_size(ui, label).x <= room;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.scope(|ui| {
                        ui.set_max_width(room);
                        ui.add(
                            egui::Label::new(kit::text(
                                &info.name,
                                kit::size::BODY,
                                kit::SEMIBOLD,
                                theme::text_primary(),
                            ))
                            .wrap(),
                        );
                    });
                    if fits {
                        kit::status_badge(ui, label, tone);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if kit::sheet_button(ui, tr!("Connect"), false, true).clicked() {
                            chosen = Some(info.venue);
                        }
                    });
                });
                if !fits {
                    kit::status_badge(ui, label, tone);
                }
                ui.add_space(4.0);
                let note_color = if info.kind == VenueKind::Live {
                    LIVE
                } else {
                    theme::text_secondary()
                };
                ui.add(
                    egui::Label::new(kit::text(
                        &info.summary,
                        kit::size::CAPTION + 1.0,
                        kit::REGULAR,
                        note_color,
                    ))
                    .wrap(),
                );
            });
        ui.add_space(8.0);
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, with_locale};
    use crate::ui::render_tests::Clicker;

    /// In the order sheet at its narrowest, in every language: the badge never lies under the button.
    #[test]
    fn a_venues_badge_and_its_button_never_overlap() {
        let venues = [
            ("Coinbase", VenueKind::Live),
            ("BingX Futures Demo", VenueKind::Test),
        ]
        .map(|(name, kind)| VenueInfo {
            venue: TradingVenue::Paper,
            name: name.to_owned(),
            kind,
            summary: "Orders.".to_owned(),
            needs_no_credentials: false,
        });
        for locale in Locale::all() {
            with_locale(locale, || {
                let mut screen = Clicker::new(egui::vec2(272.0, 400.0));
                for _ in 0..3 {
                    screen.frame(Vec::new(), &mut |ui: &mut egui::Ui| {
                        show(ui, &venues);
                    });
                }
                let buttons = screen.buttons(tr!("Connect"));
                assert_eq!(buttons.len(), 2);
                for (text, rect) in screen.texts() {
                    for (button, _) in &buttons {
                        assert!(
                            text == tr!("Connect") || !button.intersects(*rect),
                            "{}: {text:?} is under the button",
                            locale.tag()
                        );
                    }
                }
            });
        }
    }
}
