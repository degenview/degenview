//! The menu under the toolbar's layout button: save, autosave, a new layout, a copy, a new name, the
//! import from TradingView, and the saved layouts to open or delete. It reports the row picked; the
//! workspace acts on it.

use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, REGULAR, SEMIBOLD, size};
use crate::ui::{shortcut, theme};
use eframe::egui::{self, Color32, Id, Rect, Response, Sense, Ui, Vec2, pos2, vec2};

/// The layout a tab is on, and the saved ones.
#[derive(Clone, Copy, Debug)]
pub struct LayoutMenu<'a> {
    /// The open layout's name, which the button shows.
    pub name: &'a str,
    pub unsaved: bool,
    pub autosave: AutosaveState,
    /// `(id, name)` of every saved layout.
    pub layouts: &'a [(u64, String)],
    /// Which of them is open.
    pub active: Option<u64>,
}

/// What the layout menu's Autosave row shows.
#[derive(Clone, Copy, Debug, Default)]
pub struct AutosaveState {
    /// The tab is on a saved layout; an unnamed tab has nothing to autosave.
    pub available: bool,
    pub on: bool,
    /// The last autosave did not reach disk.
    pub failed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pick {
    Save,
    ToggleAutosave,
    New,
    /// Save a copy of the open layout under another name.
    Copy,
    Rename,
    ImportTradingView,
    Open(u64),
    Delete(u64),
}

/// The menu under the layout button: what can be done with the layout.
pub fn menu(ui: &Ui, response: &Response, menu: &LayoutMenu) -> Option<Pick> {
    // As wide as the fixed rows and the layout names need. A layout row also holds a trash button
    // at its end, which the two em spaces stand in for when measuring.
    let save_hint = shortcut::SAVE.label();
    let mut rows: Vec<(&str, Option<&str>)> = vec![
        (tr!("Save layout"), Some(&save_hint)),
        (tr!("Autosave"), None),
        (tr!("New layout"), None),
        (tr!("Make a copy"), None),
        (tr!("Rename"), None),
        (tr!("Import from TradingView…"), None),
    ];
    rows.extend(
        menu.layouts
            .iter()
            .map(|(_, name)| (name.as_str(), Some("\u{2003}\u{2003}"))),
    );
    let mut picked = None;
    kit::fitted_menu_rows(ui, response, egui::RectAlign::BOTTOM_END, &rows, |ui| {
        if kit::menu_item_with_shortcut(
            ui,
            Icon::Download,
            tr!("Save layout"),
            Some(&save_hint),
            true,
            false,
        ) {
            picked = Some(Pick::Save);
            ui.close();
        }
        if autosave_row(ui, menu.autosave) {
            picked = Some(Pick::ToggleAutosave);
            ui.close();
        }
        kit::menu_separator(ui);
        if kit::menu_item(ui, Icon::Plus, tr!("New layout"), true, false) {
            picked = Some(Pick::New);
            ui.close();
        }
        if kit::menu_item(
            ui,
            Icon::CopyDoc,
            tr!("Make a copy"),
            menu.active.is_some(),
            false,
        ) {
            picked = Some(Pick::Copy);
            ui.close();
        }
        if kit::menu_item(
            ui,
            Icon::Pencil,
            tr!("Rename"),
            menu.active.is_some(),
            false,
        ) {
            picked = Some(Pick::Rename);
            ui.close();
        }
        if kit::menu_item(
            ui,
            Icon::Download,
            tr!("Import from TradingView…"),
            true,
            false,
        ) {
            picked = Some(Pick::ImportTradingView);
            ui.close();
        }
        if !menu.layouts.is_empty() {
            kit::menu_separator(ui);
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.label(kit::text(
                    tr!("Layouts"),
                    size::CAPTION + 0.5,
                    SEMIBOLD,
                    theme::text_tertiary(),
                ));
            });
            ui.add_space(4.0);
            for (id, name) in menu.layouts {
                if let Some(pick) = layout_row(ui, *id, name, menu.active == Some(*id)) {
                    picked = Some(pick);
                    ui.close();
                }
            }
        }
    });
    picked
}

/// The Autosave toggle: a check while it is on, dimmed for a tab with no saved layout, and a
/// warning tint when the last autosave failed.
fn autosave_row(ui: &mut Ui, state: AutosaveState) -> bool {
    let width = ui.available_width();
    let sense = if state.available {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 24.0), sense);
    let hovered = state.available && response.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, 5.0, theme::selected_tint(true));
    }
    let color = if state.available {
        theme::text_primary()
    } else {
        theme::text_tertiary()
    };
    if state.on {
        icons::paint(
            painter,
            Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(11.0)),
            Icon::Check,
            color,
        );
    }
    let label = kit::galley(
        ui,
        tr!("Autosave"),
        size::BODY,
        REGULAR,
        color,
        width - 70.0,
    );
    let label_width = label.size().x;
    painter.galley(
        pos2(rect.left() + 32.0, rect.center().y - label.size().y / 2.0),
        label,
        color,
    );
    if state.failed {
        icons::paint(
            painter,
            Rect::from_center_size(
                pos2(rect.left() + 32.0 + label_width + 14.0, rect.center().y),
                Vec2::splat(11.0),
            ),
            Icon::TriangleFill,
            if hovered { Color32::WHITE } else { kit::ORANGE },
        );
    }
    let response = crate::ui::accessibility::label(
        response,
        if state.on {
            tr!("Autosave, on")
        } else {
            tr!("Autosave, off")
        },
    );
    let response = if state.available {
        response.on_hover_text(if state.failed {
            tr!("The last autosave could not be written. Choose Save layout.")
        } else {
            tr!("Write changes to this layout a moment after you make them.")
        })
    } else {
        response.on_hover_text(tr!(
            "Save the layout first, then Autosave can keep it up to date."
        ))
    };
    state.available && response.clicked()
}

/// A saved layout in the menu: a check on the open one, the name, and a trash button on hover.
fn layout_row(ui: &mut Ui, id: u64, name: &str, current: bool) -> Option<Pick> {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
    let trash = Rect::from_min_size(
        pos2(rect.right() - 26.0, rect.top() + 2.0),
        Vec2::splat(20.0),
    );
    let row = ui.interact(rect, Id::unique(("toolbar-layout-row", id)), Sense::click());
    let delete = ui
        .interact(
            trash,
            Id::unique(("toolbar-layout-delete", id)),
            Sense::click(),
        )
        .on_hover_text(tr!("Delete this layout"));
    let hovered = row.hovered() || delete.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, 5.0, theme::selected_tint(true));
    }
    let color = theme::text_primary();
    if current {
        icons::paint(
            painter,
            Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(11.0)),
            Icon::Check,
            color,
        );
    }
    let label = kit::galley(ui, name, size::BODY, REGULAR, color, width - 70.0);
    painter.galley(
        pos2(rect.left() + 32.0, rect.center().y - label.size().y / 2.0),
        label,
        color,
    );
    if hovered {
        if delete.hovered() {
            painter.rect_filled(trash, 5.0, theme::ink(40));
        }
        icons::paint(
            painter,
            Rect::from_center_size(trash.center(), Vec2::splat(11.0)),
            Icon::Trash,
            theme::text_primary(),
        );
    }
    if delete.clicked() {
        Some(Pick::Delete(id))
    } else if row.clicked() {
        Some(Pick::Open(id))
    } else {
        None
    }
}
