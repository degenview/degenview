//! The sidebar's header: the list selector with its menu, the buttons, and the filter field.

use super::command::Command;
use super::menus::{self, MENU_FRAME};
use super::options::options_button;
use super::{PromptKind, WatchlistAction, WatchlistSidebarInput, WatchlistSidebarState};

use crate::i18n::tr;
use crate::model::watchlist::Watchlist;
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use crate::ui::watchlist::style::{
    self as style, HEADER_BUTTON, HEADER_BUTTON_GAP, LEADING_INSET, MIN_TITLE_WIDTH, TRAILING_INSET,
};
use eframe::egui::{self, Color32, Id, Pos2, Rect, Sense, Vec2};

pub(super) fn header(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
    list: Option<&Watchlist>,
    actions: &mut Vec<WatchlistAction>,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
    let controls_right = rect.right() - TRAILING_INSET;
    let options_rect = Rect::from_center_size(
        Pos2::new(controls_right - HEADER_BUTTON / 2.0, rect.center().y),
        Vec2::splat(HEADER_BUTTON),
    );
    let step = Vec2::new(-(HEADER_BUTTON + HEADER_BUTTON_GAP), 0.0);
    let filter_rect = options_rect.translate(step);
    let view_rect = filter_rect.translate(step);
    let add_rect = view_rect.translate(step);
    let selector_rect = Rect::from_min_max(
        Pos2::new(rect.left() + LEADING_INSET, rect.center().y - 13.0),
        Pos2::new(
            (add_rect.left() - HEADER_BUTTON_GAP)
                .max(rect.left() + LEADING_INSET + MIN_TITLE_WIDTH),
            rect.center().y + 13.0,
        ),
    );

    let picked = list_selector(ui, input, list, selector_rect);
    state.carry_out(picked, actions);
    let enabled = !input.load_failed && list.is_some();
    let add = kit::hover_button(
        ui,
        add_rect,
        Id::unique("watchlist-add"),
        Icon::Plus,
        tr!("Add Symbol"),
        true,
        enabled,
    );
    if add.clicked() {
        actions.push(WatchlistAction::AddSymbol {
            list: list.map(|list| list.id),
        });
    }
    let filtering = state.filter_visible || state.filter.is_active();
    let filter = ui.interact(
        filter_rect,
        Id::unique("watchlist-filter-toggle"),
        Sense::click(),
    );
    let filter = crate::ui::accessibility::label(filter, tr!("Filter this watchlist"))
        .on_hover_text(tr!("Filter this watchlist"));
    if filtering {
        ui.painter()
            .rect_filled(filter_rect, 6.0, theme::selected_tint(filter.hovered()));
    } else if filter.hovered() {
        ui.painter()
            .rect_filled(filter_rect, 6.0, Color32::from_white_alpha(17));
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(filter_rect.center(), Vec2::splat(15.0)),
        Icon::Magnifier,
        theme::text_primary(),
    );
    if filter.clicked() {
        state.filter_visible = !state.filter_visible;
        if state.filter_visible {
            state.focus_filter = true;
        } else {
            state.clear_filter();
        }
    }
    // The button shows the view it leads to.
    let (icon, words) = if state.heatmap {
        (Icon::List, tr!("Show as list"))
    } else {
        (Icon::Heatmap, tr!("Show as heatmap"))
    };
    let view = kit::hover_button(
        ui,
        view_rect,
        Id::unique("watchlist-view"),
        icon,
        words,
        true,
        enabled,
    );
    if view.clicked() {
        state.set_shows_heatmap(!state.heatmap);
    }
    let picked = options_button(ui, state, list, options_rect, enabled);
    state.carry_out(picked, actions);
}

/// The header's list title with its chevron: a plate that hugs them, lit like the other header
/// buttons while hovered and while its menu is open. Returns what was picked in the menu.
pub(super) fn list_selector(
    ui: &mut egui::Ui,
    input: &WatchlistSidebarInput,
    list: Option<&Watchlist>,
    rect: Rect,
) -> Option<Command> {
    const PAD: f32 = 6.0;
    const CHEVRON: f32 = 10.0;
    let title = list.map_or(tr!("Watchlists"), |list| list.name.as_str());
    let color = if input.load_failed {
        theme::text_tertiary()
    } else {
        theme::text_primary()
    };
    let galley = kit::galley(
        ui,
        title,
        14.0,
        kit::SEMIBOLD,
        color,
        (rect.width() - PAD * 3.0 - CHEVRON).max(10.0),
    );
    // The title keeps the panel's leading edge; the plate reaches out behind it.
    let plate = Rect::from_min_size(
        Pos2::new(rect.left() - PAD, rect.center().y - 14.0),
        Vec2::new(PAD * 3.0 + galley.size().x + CHEVRON, 28.0),
    );
    let response = ui.interact(
        plate,
        Id::unique("watchlist-selector"),
        if input.load_failed {
            Sense::hover()
        } else {
            Sense::click()
        },
    );
    let response =
        crate::ui::accessibility::label(response, tr!("Watchlist: {title}", title = title));
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    if !input.load_failed {
        if open || response.is_pointer_button_down_on() {
            ui.painter().rect_filled(plate, 6.0, theme::ink(26));
        } else if response.hovered() {
            ui.painter().rect_filled(plate, 6.0, theme::ink(14));
        }
    }
    ui.painter().galley(
        Pos2::new(rect.left(), rect.center().y - galley.size().y / 2.0),
        galley.clone(),
        color,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            Pos2::new(plate.right() - PAD - CHEVRON / 2.0, rect.center().y),
            Vec2::splat(CHEVRON),
        ),
        Icon::ChevronDown,
        theme::text_secondary(),
    );
    if !(open || response.clicked()) {
        return None;
    }
    let width = list_menu_width(ui, input.lists);
    let mut picked = None;
    kit::menu_popup(&response)
        .width(width)
        .show(|ui| picked = list_menu(ui, input.lists, list, width));
    picked
}

/// As wide as the list names (with their counts) and the fixed rows need, no wider.
fn list_menu_width(ui: &egui::Ui, lists: &[Watchlist]) -> f32 {
    let counts: Vec<String> = lists.iter().map(count).collect();
    let mut rows: Vec<(&str, Option<&str>)> = lists
        .iter()
        .zip(&counts)
        .map(|(candidate, count)| (candidate.name.as_str(), Some(count.as_str())))
        .collect();
    rows.extend(
        [
            tr!("Create New Watchlist…"),
            tr!("Rename Watchlist…"),
            tr!("Make a Copy…"),
            tr!("Delete Watchlist…"),
        ]
        .map(|label| (label, None)),
    );
    kit::menu_width_for_rows(ui, &rows, 0.0)
}

/// How many markets are in `list`, as its row in the menu says it.
fn count(list: &Watchlist) -> String {
    list.instruments().count().to_string()
}

/// The lists to choose from, and what can be done to the one `shown`.
fn list_menu(
    ui: &mut egui::Ui,
    lists: &[Watchlist],
    shown: Option<&Watchlist>,
    width: f32,
) -> Option<Command> {
    kit::menu_scope(ui, width - MENU_FRAME);
    let mut picked = None;
    if !lists.is_empty() {
        kit::menu_heading(ui, tr!("Watchlists"));
        egui::ScrollArea::vertical()
            .max_height(kit::MENU_MAX_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| picked = list_rows(ui, lists, shown));
        kit::menu_separator(ui);
    }
    if menus::item(ui, Icon::Plus, tr!("Create New Watchlist…")) {
        picked = Some(Command::name(PromptKind::NewList));
    }
    let Some(list) = shown else {
        return picked;
    };
    if menus::item(ui, Icon::Pencil, tr!("Rename Watchlist…")) {
        picked = Some(Command::Prompt {
            kind: PromptKind::RenameList(list.id),
            text: list.name.clone(),
        });
    }
    if menus::item(ui, Icon::CopyDoc, tr!("Make a Copy…")) {
        picked = Some(Command::Prompt {
            kind: PromptKind::CopyList(list.id),
            text: tr!("{name} copy", name = list.name),
        });
    }
    kit::menu_separator(ui);
    let deletable = !list.is_favorites;
    let delete = kit::menu_row(
        ui,
        kit::MenuRow {
            icon: Some(Icon::Trash),
            enabled: deletable,
            destructive: true,
            ..kit::MenuRow::new(tr!("Delete Watchlist…"))
        },
    );
    if !deletable {
        delete.on_hover_text(tr!("Favorites can be renamed but not deleted"));
    } else if delete.clicked() {
        picked = Some(Command::ConfirmDelete);
        ui.close();
    }
    picked
}

fn list_rows(ui: &mut egui::Ui, lists: &[Watchlist], shown: Option<&Watchlist>) -> Option<Command> {
    let mut picked = None;
    for candidate in lists {
        let row = kit::MenuRow {
            icon: Some(if candidate.is_favorites {
                Icon::StarFill
            } else {
                Icon::List
            }),
            shortcut: Some(&count(candidate)),
            current: shown.is_some_and(|list| list.id == candidate.id),
            ..kit::MenuRow::new(&candidate.name)
        };
        if menus::pick(ui, row) {
            picked = Some(Command::ShowList(candidate.id));
        }
    }
    picked
}

pub(super) fn filter_field(ui: &mut egui::Ui, state: &mut WatchlistSidebarState) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            Pos2::new(rect.left() + LEADING_INSET + 7.0, rect.top() + 11.0),
            Vec2::splat(14.0),
        ),
        Icon::Magnifier,
        theme::text_secondary(),
    );
    let clear_width = if state.filter.is_active() { 24.0 } else { 0.0 };
    let flag_width = if state.filter.flag.is_some() {
        14.0
    } else {
        0.0
    };
    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + LEADING_INSET + 22.0, rect.top() + 1.0),
        Pos2::new(
            rect.right() - TRAILING_INSET - clear_width - flag_width,
            rect.top() + 25.0,
        ),
    );
    let response = ui.put(
        text_rect,
        crate::ui::kit::TextEdit::singleline(&mut state.filter.text)
            .hint_text(tr!("Filter symbols"))
            .frame(egui::Frame::NONE),
    );
    if response.lost_focus() {
        state.filter_blurred = true;
    }
    if std::mem::take(&mut state.focus_filter) {
        response.request_focus();
    }
    if kit::focus::left_by_escape(&response) {
        state.filter_visible = false;
        state.clear_filter();
    }
    if let Some(flag) = state.filter.flag {
        style::paint_flag(
            ui.painter(),
            rect.right() - TRAILING_INSET - clear_width - 8.0,
            rect.top() + 12.0,
            flag,
        );
    }
    if state.filter.is_active() {
        let clear_rect = Rect::from_center_size(
            Pos2::new(rect.right() - TRAILING_INSET - 10.0, rect.top() + 12.0),
            Vec2::splat(20.0),
        );
        if kit::hover_button(
            ui,
            clear_rect,
            Id::unique("watchlist-filter-clear"),
            Icon::XmarkCircleFill,
            tr!("Clear filter"),
            true,
            true,
        )
        .clicked()
        {
            state.clear_filter();
            response.request_focus();
        }
    }
}
