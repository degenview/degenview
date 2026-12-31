//! The colour editor of an app theme: every colour in its group, under a picture of the app. The
//! app itself wears the theme while it is edited, so a change is seen where it lands.
//!
//! As in the Pine editor's theme editor, changes apply as they are made: there is no Apply. *Reset
//! Changes* puts the theme back as it was when the editor was opened and *Reset Theme* back to the
//! theme it started from, both in the menu beside the name.

use super::{Dialog, miniature};
use crate::host::app_theme::{AppThemeHost, View};
use crate::i18n::{tr, tr_n};
use crate::model::app_theme::{AppColor, AppColorGroup, CustomTheme};
use crate::ui::icons::{self, Icon};
use crate::ui::settings::theme_parts::{self, ColorEdit, ColorRow};
use crate::ui::settings::window::{INSET, card};
use crate::ui::{kit, theme};
use eframe::egui::{self, Color32, Id, Rect, Sense, Ui, pos2, vec2};

/// The picture of the app at the top, no wider than reads as one.
const PREVIEW_HEIGHT: f32 = 130.0;
const PREVIEW_WIDTH: f32 = 420.0;
/// Under this height of page the picture is left out, so the colours keep their room.
const PREVIEW_FROM_HEIGHT: f32 = 480.0;

/// The theme being edited, and how it was when the editor was opened.
pub(super) struct Editing {
    pub(super) id: crate::model::editor_theme::ThemeId,
    /// What Reset Changes goes back to.
    entry: CustomTheme,
    /// How many changes from elsewhere `entry` has taken in.
    arrivals: u64,
    query: String,
}

impl Editing {
    pub(super) fn new(theme: CustomTheme, view: &View) -> Self {
        Self {
            id: theme.id,
            arrivals: view.arrivals.get(&theme.id).copied().unwrap_or(0),
            entry: theme,
            query: String::new(),
        }
    }

    /// The theme was renamed: its new name is what Reset Changes keeps, not a change to undo.
    pub(super) fn renamed(&mut self, name: &str) {
        self.entry.name = name.to_owned();
    }

    /// A change that arrived from another Mac is the theme now, not something of this editor's to
    /// undo.
    fn take_arrivals(&mut self, theme: &CustomTheme, view: &View) {
        let arrivals = view.arrivals.get(&self.id).copied().unwrap_or(0);
        if arrivals != self.arrivals {
            self.arrivals = arrivals;
            self.entry = theme.clone();
        }
    }

    pub(super) fn changed(&self, theme: &CustomTheme) -> bool {
        theme.overrides != self.entry.overrides
    }
}

/// Whether a colour matches the search: its name, its group's, or its key.
fn matches(query: &str, key: AppColor) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || key.label().to_lowercase().contains(&query)
        || key.group().label().to_lowercase().contains(&query)
        || key.key().to_lowercase().contains(&query)
}

/// Draws the editor. Returns whether to leave it.
pub(super) fn show(
    ui: &mut Ui,
    editing: &mut Editing,
    dialog: &mut Option<Dialog>,
    host: &AppThemeHost,
    view: &View,
) -> bool {
    let Some(theme) = view.customs.iter().find(|theme| theme.id == editing.id) else {
        return true;
    };
    if view.unwritable.is_some() {
        return true;
    }
    editing.take_arrivals(theme, view);
    let area = ui.max_rect();
    let body_rect = Rect::from_min_max(
        pos2(area.left() + INSET, area.top() + 18.0),
        pos2(area.right() - INSET, area.bottom() - 18.0),
    );
    let mut body = ui.new_child(egui::UiBuilder::new().max_rect(body_rect));
    body.spacing_mut().item_spacing = vec2(8.0, 0.0);
    let top = header(&mut body, editing, theme, dialog);
    if top.reset_changes {
        // Only fails if the theme went away, which the next frame notices.
        let _ = host.restore(editing.entry.clone());
    }
    if top.reset_theme {
        *dialog = Some(Dialog::ResetAll(editing.id));
    }
    body.add_space(10.0);
    if body_rect.height() >= PREVIEW_FROM_HEIGHT {
        let size = vec2(body_rect.width().min(PREVIEW_WIDTH), PREVIEW_HEIGHT);
        let (rect, _) = body.allocate_exact_size(size, Sense::hover());
        miniature(body.painter(), rect, &theme.palette());
        body.add_space(10.0);
    }
    kit::search_field(
        &mut body,
        Id::unique("app-theme-search"),
        &mut editing.query,
        tr!("Search colors"),
        body_rect.width(),
    );
    body.add_space(10.0);
    let remaining = body.available_height();
    egui::ScrollArea::vertical()
        .id_salt("app-theme-rows")
        .max_height(remaining)
        .min_scrolled_height(0.0)
        .auto_shrink([false, false])
        .show(&mut body, |ui| {
            ui.set_width(body_rect.width() - 8.0);
            if theme.text_is_unreadable() {
                kit::notice_card(
                    ui,
                    Icon::Triangle,
                    kit::ORANGE,
                    tr!("The text color cannot be read"),
                    Some(tr!(
                        "It is too close to what it is written on, so another color is used until you change it."
                    )),
                    None,
                );
                ui.add_space(12.0);
            }
            let mut any = false;
            for group in AppColorGroup::ALL {
                any |= group_rows(ui, host, theme, &editing.query, group);
            }
            if !any {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    ui.label(kit::text(
                        tr!("No colors match “{query}”.", query = editing.query.trim()),
                        kit::size::BODY,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                });
            }
            ui.add_space(8.0);
        });
    top.back
}

/// What the editor's top rows asked for.
#[derive(Default)]
struct Header {
    back: bool,
    reset_changes: bool,
    reset_theme: bool,
}

/// The way back with what the theme is based on, then its name with a rename button and the menu
/// of resets.
fn header(
    ui: &mut Ui,
    editing: &Editing,
    theme: &CustomTheme,
    dialog: &mut Option<Dialog>,
) -> Header {
    let mut out = Header::default();
    let changed = editing.changed(theme);
    let has_overrides = !theme.overrides.is_empty();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        out.back = theme_parts::back_button(ui);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let base = theme.base_theme().name();
            ui.label(kit::text(
                match theme.override_count() {
                    0 => tr!("Based on {theme} · no colors changed", theme = base),
                    count => tr_n!(
                        count,
                        "Based on {theme} · {count} color changed",
                        "Based on {theme} · {count} colors changed",
                        theme = base
                    ),
                },
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_secondary(),
            ));
        });
    });
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let width = ui.available_width() - 34.0 - 34.0;
        let title = kit::galley(
            ui,
            &tr!("Edit Theme: {name}", name = theme.name),
            kit::size::TITLE2 + 1.0,
            kit::SEMIBOLD,
            theme::text_primary(),
            width,
        );
        let (rect, _) = ui.allocate_exact_size(
            vec2(title.size().x.min(width), title.size().y),
            Sense::hover(),
        );
        ui.painter().galley(rect.min, title, Color32::PLACEHOLDER);
        if icons::button(
            ui,
            Icon::Pencil,
            26.0,
            theme::text_secondary(),
            tr!("Rename this theme"),
        )
        .clicked()
        {
            *dialog = Some(Dialog::Rename {
                id: theme.id,
                name: theme.name.clone(),
                focus: true,
                error: None,
            });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let more = icons::button(
                ui,
                Icon::Ellipsis,
                26.0,
                theme::text_secondary(),
                tr!("Reset colors"),
            );
            kit::fitted_menu(
                ui,
                &more,
                egui::RectAlign::BOTTOM_END,
                &[tr!("Reset Changes"), tr!("Reset Theme…")],
                |ui| {
                    if kit::menu_item(ui, Icon::Undo, tr!("Reset Changes"), changed, false) {
                        out.reset_changes = true;
                        ui.close();
                    }
                    if kit::menu_item(ui, Icon::Trash, tr!("Reset Theme…"), has_overrides, true) {
                        out.reset_theme = true;
                        ui.close();
                    }
                },
            );
        });
    });
    out
}

/// One group: its heading, a menu to reset it, and a card of its colours that match the search.
/// Returns whether anything was shown.
fn group_rows(
    ui: &mut Ui,
    host: &AppThemeHost,
    theme: &CustomTheme,
    query: &str,
    group: AppColorGroup,
) -> bool {
    let keys: Vec<AppColor> = group.colors().filter(|key| matches(query, *key)).collect();
    if keys.is_empty() {
        return false;
    }
    let changed: Vec<AppColor> = group
        .colors()
        .filter(|key| theme.is_overridden(*key))
        .collect();
    if theme_parts::group_heading(ui, group.label(), changed.len()) {
        let _ = host.reset_colors(theme.id, &changed);
    }
    ui.add_space(4.0);
    // The colours as chosen, so a swatch shows what was picked even where text is replaced.
    let colors = theme.colors();
    let base = theme.base_theme();
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        for (index, key) in keys.iter().enumerate() {
            let key = *key;
            if index > 0 {
                kit::divider(ui);
            }
            let edit = theme_parts::color_row(
                ui,
                &ColorRow {
                    id: Id::unique(("app-theme-color", key)),
                    label: key.label(),
                    hint: None,
                    color: colors.get(key),
                    translucent: key.translucent(),
                    overridden: theme.is_overridden(key),
                    base_name: base.name(),
                    base_color: base.color(key),
                },
            );
            // Only fails if the theme went away, which the next frame notices.
            match edit {
                Some(ColorEdit::Set(color)) => {
                    let _ = host.set_color(theme.id, key, color);
                }
                Some(ColorEdit::Reset) => {
                    let _ = host.reset_colors(theme.id, &[key]);
                }
                None => {}
            }
        }
    });
    ui.add_space(16.0);
    true
}
