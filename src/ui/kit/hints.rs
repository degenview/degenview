//! The row of key hints along the foot of a picker ("↵ chart it", "↑↓ move"): keycaps, then what
//! the keys do. A row too narrow for them all shortens a label that can be shorter, then drops the
//! least needed ones.

use crate::ui::kit::keycap::{keycap, keycap_width};
use crate::ui::kit::{self, REGULAR};
use crate::ui::theme;
use eframe::egui::{self, Rect, Ui};

/// Between a hint's keycaps and its label, and between its keycaps.
const KEY_GAP: f32 = 6.0;
/// After each hint, in a pull-down's footer.
const HINT_GAP: f32 = 10.0;
/// After each hint, along the foot of a large sheet.
pub const WIDE_HINT_GAP: f32 = 22.0;

/// One hint: the keys to press, and what they do.
pub struct Hint<'a> {
    pub keys: &'a [&'a str],
    pub label: String,
    /// The label said in less room, each shorter than the one before.
    shorter: Vec<String>,
}

impl<'a> Hint<'a> {
    pub fn new(keys: &'a [&'a str], label: impl Into<String>) -> Self {
        Self {
            keys,
            label: label.into(),
            shorter: Vec::new(),
        }
    }

    /// A hint with a name in it that can be cut: its label in full, then ever shorter. The row uses
    /// the longest that leaves room for the other hints.
    pub fn shortening(keys: &'a [&'a str], labels: impl IntoIterator<Item = String>) -> Self {
        let mut labels: Vec<String> = labels.into_iter().collect();
        labels.dedup();
        let mut labels = labels.into_iter();
        Self {
            keys,
            label: labels.next().unwrap_or_default(),
            shorter: labels.collect(),
        }
    }
}

/// How wide the hints are together, with the gap after each.
pub fn hints_width(ui: &Ui, hints: &[Hint], text_size: f32) -> f32 {
    spaced_width(ui, hints, text_size, HINT_GAP)
}

fn spaced_width(ui: &Ui, hints: &[Hint], text_size: f32, gap: f32) -> f32 {
    hints
        .iter()
        .map(|hint| width(ui, hint, text_size) + gap)
        .sum()
}

fn label_width(ui: &Ui, label: &str, text_size: f32) -> f32 {
    let color = theme::text_secondary();
    kit::galley(ui, label, text_size, REGULAR, color, f32::INFINITY)
        .size()
        .x
}

fn width(ui: &Ui, hint: &Hint, text_size: f32) -> f32 {
    let keys: f32 = hint
        .keys
        .iter()
        .map(|key| keycap_width(ui, key) + KEY_GAP)
        .sum();
    keys + label_width(ui, &hint.label, text_size) + KEY_GAP
}

/// Makes `hints` fit `room`: a label that can be shorter gives way first, then the hints labelled
/// `least_needed` are dropped one by one, and what still does not fit has its longest label cut.
fn fit(ui: &Ui, hints: &mut Vec<Hint>, room: f32, text_size: f32, gap: f32, least_needed: &[&str]) {
    let over = |hints: &[Hint]| spaced_width(ui, hints, text_size, gap) - room;
    let mut least_needed = least_needed.iter();
    loop {
        let excess = over(hints);
        if excess <= 0.0 {
            return;
        }
        for hint in hints.iter_mut() {
            let goal = label_width(ui, &hint.label, text_size) - excess;
            let shorter = hint
                .shorter
                .iter()
                .position(|label| label_width(ui, label, text_size) <= goal);
            if let Some(index) = shorter {
                hint.label = hint.shorter.swap_remove(index);
                return;
            }
        }
        let Some(label) = least_needed.next() else {
            break;
        };
        hints.retain(|hint| hint.label != *label);
    }

    for hint in hints.iter_mut() {
        if let Some(shortest) = hint.shorter.pop() {
            hint.label = shortest;
        }
    }
    let excess = over(hints);
    let longest = hints
        .iter_mut()
        .map(|hint| (label_width(ui, &hint.label, text_size), hint))
        .max_by(|(a, _), (b, _)| a.total_cmp(b));
    if let Some((width, hint)) = longest {
        hint.label = kit::elided(ui, &hint.label, text_size, REGULAR, width - excess);
    }
}

/// Draws `hints` left to right in `row`, labels `text_size` large. While they do not fit, a label
/// that can be shorter is ([`Hint::shortening`]), then the hint whose label is first in
/// `least_needed` (and is present) is dropped, then the next.
pub fn hint_row(ui: &mut Ui, row: Rect, hints: Vec<Hint>, text_size: f32, least_needed: &[&str]) {
    spaced_hint_row(ui, row, hints, text_size, HINT_GAP, least_needed);
}

/// [`hint_row`] with `gap` after each hint. A row too narrow closes the gaps up before it
/// shortens or drops any hint.
pub fn spaced_hint_row(
    ui: &mut Ui,
    row: Rect,
    mut hints: Vec<Hint>,
    text_size: f32,
    gap: f32,
    least_needed: &[&str],
) {
    let gap = if spaced_width(ui, &hints, text_size, gap) <= row.width() {
        gap
    } else {
        HINT_GAP
    };
    fit(ui, &mut hints, row.width(), text_size, gap, least_needed);

    let mut cell = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    cell.spacing_mut().item_spacing.x = KEY_GAP;
    for hint in &hints {
        for key in hint.keys {
            keycap(&mut cell, key);
        }
        cell.label(kit::text(
            &hint.label,
            text_size,
            REGULAR,
            theme::text_secondary(),
        ));
        cell.add_space(gap);
    }
}
