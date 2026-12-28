//! One indicator's card in the grid, and what it shares with the detail panel: its glyph, its
//! line of facts and the star button.

use super::sections::type_glyph;
use super::{PREVIEW_HEIGHT, preview};
use crate::i18n::tr;
use crate::model::indicators::catalog::{CatalogEntry, EntryKey};
use crate::model::pine::script::ScriptType;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, MEDIUM, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{self, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

pub(super) fn glyph_for(entry: &CatalogEntry) -> Icon {
    match &entry.key {
        EntryKey::Native(kind) => kind.icon(),
        EntryKey::Bundled(_) if entry.overlay => Icon::ChartUptrend,
        EntryKey::Bundled(_) => Icon::Waveform,
        EntryKey::Script(_) => entry
            .script
            .as_ref()
            .map_or(Icon::ChartLine, |script| type_glyph(script.script_type)),
    }
}

/// `Momentum · Separate pane`, `Trend · Overlay`, `Your script`.
pub(super) fn meta_line(entry: &CatalogEntry) -> String {
    match (entry.family, entry.overlay) {
        (Some(family), true) => tr!("{family} · Overlay", family = family.title()),
        (Some(family), false) => tr!("{family} · Separate pane", family = family.title()),
        (None, _) => match entry.script.as_ref() {
            Some(script) if script.language == crate::model::pine::script::ScriptLanguage::Mql5 => {
                match script.script_type {
                    ScriptType::Library => tr!("MQL5 · Your library").to_owned(),
                    _ => tr!("MQL5 · Your indicator").to_owned(),
                }
            }
            Some(script) => match script.script_type {
                ScriptType::Strategy => tr!("Your strategy").to_owned(),
                ScriptType::Library => tr!("Your library").to_owned(),
                _ => tr!("Your script").to_owned(),
            },
            None => tr!("Your script").to_owned(),
        },
    }
}

pub(super) struct CardLook {
    pub selected: bool,
    pub badge: Option<&'static str>,
    pub favorite: bool,
    pub blocked: bool,
    pub missing: bool,
}

pub(super) struct CardOutcome {
    pub clicked: bool,
    pub double: bool,
    pub star: bool,
    /// The card itself, for a right-click menu.
    pub response: egui::Response,
}

pub(super) fn card_ui(
    ui: &mut Ui,
    salt: Id,
    rect: Rect,
    entry: &CatalogEntry,
    look: &CardLook,
    preview: Option<&preview::Preview>,
) -> CardOutcome {
    let id = salt.with(("indicator_card", entry.key.stored()));
    let response = ui.interact(rect, id, Sense::click());
    let star_rect = Rect::from_min_size(
        pos2(rect.right() - 34.0, rect.top() + 8.0),
        vec2(26.0, 26.0),
    );
    let star = ui.interact(star_rect, id.with("star"), Sense::click());
    let hovered = response.hovered() || star.hovered();
    let painter = ui.painter();
    let fill = if look.selected {
        theme::selected_tint(hovered)
    } else {
        theme::card_fill(hovered)
    };
    painter.rect_filled(rect, kit::CARD_RADIUS, fill);
    painter.rect_stroke(
        rect,
        kit::CARD_RADIUS,
        if look.selected {
            Stroke::new(1.5, theme::selected_stroke().color)
        } else {
            Stroke::new(1.0, theme::card_border(hovered))
        },
        StrokeKind::Inside,
    );
    let art = Rect::from_min_size(
        rect.min + vec2(6.0, 6.0),
        vec2(rect.width() - 12.0, PREVIEW_HEIGHT),
    );
    painter.rect_filled(art, 7.0, theme::well_fill());
    if look.missing || matches!(entry.key, EntryKey::Script(_)) {
        icons::paint(
            painter,
            Rect::from_center_size(art.center(), vec2(30.0, 30.0)),
            glyph_for(entry),
            theme::text_tertiary(),
        );
    } else if preview.is_some() || matches!(entry.key, EntryKey::Native(_)) {
        preview::paint(painter, art, preview);
    } else {
        // A bundled script's run is still on its way: candles only.
        preview::paint(painter, art, None);
    }
    let alpha = if look.blocked { 0.5 } else { 1.0 };
    let title = kit::galley(
        ui,
        &entry.title,
        size::BODY,
        SEMIBOLD,
        theme::with_alpha(theme::text_primary(), alpha),
        rect.width() - 24.0,
    );
    let sub = kit::galley(
        ui,
        &meta_line(entry),
        size::CAPTION + 0.5,
        kit::REGULAR,
        theme::text_secondary(),
        rect.width() - 24.0,
    );
    let painter = ui.painter();
    painter.galley(
        pos2(rect.left() + 12.0, art.bottom() + 10.0),
        title,
        theme::text_primary(),
    );
    painter.galley(
        pos2(rect.left() + 12.0, art.bottom() + 30.0),
        sub,
        theme::text_secondary(),
    );
    if let Some(badge) = look.badge {
        let tag = kit::galley(
            ui,
            badge,
            size::CAPTION,
            MEDIUM,
            theme::text_secondary(),
            80.0,
        );
        let size = tag.size() + vec2(12.0, 4.0);
        let tag_rect = Rect::from_min_size(
            pos2(rect.right() - 12.0 - size.x, art.bottom() + 12.0),
            size,
        );
        let painter = ui.painter();
        painter.rect_filled(tag_rect, 4.0, kit::primary(0.08));
        painter.galley(tag_rect.min + vec2(6.0, 2.0), tag, theme::text_secondary());
    }
    // The star sits on the preview; it brightens with the favorite state or the pointer.
    let painter = ui.painter();
    if hovered || look.favorite {
        painter.rect_filled(
            star_rect,
            6.0,
            theme::with_alpha(theme::floating(), if star.hovered() { 0.95 } else { 0.75 }),
        );
        icons::paint(
            painter,
            star_rect.shrink(6.0),
            if look.favorite {
                Icon::StarFill
            } else {
                Icon::Star
            },
            if look.favorite {
                theme::text_primary()
            } else {
                theme::text_secondary()
            },
        );
    }
    CardOutcome {
        clicked: response.clicked() || star.clicked(),
        double: response.double_clicked(),
        star: star.clicked(),
        response,
    }
}

/// A square star button beside the add button: filled while the indicator is a favorite.
pub(super) fn star_button(ui: &mut Ui, favorite: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, theme::card_fill(response.hovered()));
    painter.rect_stroke(
        rect,
        8.0,
        Stroke::new(1.0, theme::card_border(response.hovered())),
        StrokeKind::Inside,
    );
    icons::paint(
        painter,
        Rect::from_center_size(rect.center(), vec2(15.0, 15.0)),
        if favorite { Icon::StarFill } else { Icon::Star },
        theme::text_primary(),
    );
    response.on_hover_text(if favorite {
        tr!("Remove from favorites")
    } else {
        tr!("Add to favorites")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::pine::script_catalog::sample;
    use std::sync::Arc;

    #[test]
    fn mql5_scripts_name_their_kind() {
        let mut indicator = sample("i", "MQL Indicator", ScriptType::Indicator);
        indicator.language = crate::model::pine::script::ScriptLanguage::Mql5;
        let mut library = sample("l", "MQL Library", ScriptType::Library);
        library.language = crate::model::pine::script::ScriptLanguage::Mql5;
        let entries =
            crate::model::indicators::catalog::all(&[Arc::new(indicator), Arc::new(library)]);
        let meta = |title: &str| {
            let entry = entries.iter().find(|entry| entry.title == title).unwrap();
            meta_line(entry)
        };
        assert_eq!(meta("MQL Indicator"), "MQL5 · Your indicator");
        assert_eq!(meta("MQL Library"), "MQL5 · Your library");
    }
}
