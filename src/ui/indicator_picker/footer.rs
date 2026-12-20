//! The footer: the host's buttons, the keys that work, how many are listed and Done.

use super::host::{Host, Then, Wording};
use super::{Asked, FOOTER};
use crate::i18n::{tr, tr_n};
use crate::ui::kit::keycap::{keycap, keycap_width};
use crate::ui::kit::{self, size};
use crate::ui::theme;
use eframe::egui::{self, Rect, Ui, pos2, vec2};

const GAP_IN_HINT: f32 = 6.0;
const GAP_AFTER_HINT: f32 = 10.0;

pub(super) fn show(
    ui: &mut Ui,
    full: Rect,
    wording: &Wording,
    shown: usize,
    host: &mut dyn Host,
    asked: &mut Asked,
) {
    let bar = Rect::from_min_max(pos2(full.left(), full.bottom() - FOOTER), full.max)
        .shrink2(vec2(24.0, 0.0));
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bar)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    right.spacing_mut().item_spacing.x = GAP_IN_HINT;
    if kit::sheet_button(&mut right, tr!("Done"), true, true).clicked() {
        asked.close = true;
    }
    right.add_space(8.0);
    right.label(kit::text(
        tr_n!(shown, "{count} shown", "{count} shown"),
        size::SUBHEADLINE,
        kit::REGULAR,
        theme::text_tertiary(),
    ));

    let room = Rect::from_min_max(bar.min, pos2(right.min_rect().left() - 16.0, bar.bottom()));
    let mut left = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    left.spacing_mut().item_spacing.x = GAP_IN_HINT;
    if host.footer(&mut left) == Then::Close {
        asked.close = true;
    }
    let mut hints: Vec<(&[&str], &str)> = vec![
        (&["\u{2191}", "\u{2193}"], tr!("Browse")),
        (&["\u{21b5}"], wording.return_hint),
    ];
    if let Some(label) = wording.shift_return_hint {
        hints.push((&["\u{21e7}", "\u{21b5}"], label));
    }
    hints.push((&["F"], tr!("Favorite")));
    hints.push((&["Esc"], tr!("Close")));
    let mut used = left.min_rect().width();
    for (keys, label) in hints {
        let text = kit::galley(
            &left,
            label,
            size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
            f32::INFINITY,
        );
        let width: f32 = keys
            .iter()
            .map(|key| keycap_width(&left, key) + GAP_IN_HINT)
            .sum::<f32>()
            + text.size().x
            + GAP_AFTER_HINT;
        // A narrow window, or a long translation, shows the hints that fit.
        if used + width > room.width() {
            break;
        }
        used += width + GAP_IN_HINT;
        for key in keys {
            keycap(&mut left, key);
        }
        left.label(kit::text(
            label,
            size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        ));
        left.add_space(GAP_AFTER_HINT);
    }
}
