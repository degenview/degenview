//! The timeframe picker behind the toolbar's timeframe button (and Pine Studio's): a field that
//! reads any timeframe ("22m", "3h", "2D"), the presets and the custom timeframes as chips by
//! section, each with its favorite star, and behind "Customize" a sidebar that adds new ones and
//! removes any. A line warns when a chart's source cannot draw the highlighted one. It only
//! reports what was picked; the caller applies it. [`bar_buttons`] are the buttons a bar shows
//! for it.

mod buttons;
mod chip_menu;
mod chips;
mod grid;
mod header;
mod keys;
mod sidebar;
mod state;
#[cfg(test)]
mod tests;
mod warning;

use super::search_box::compact_search_box;
use super::{
    HEADING_INSET, MEDIUM, MENU_FRAME_MARGIN, REGULAR, galley, menu_frame, menu_scope, paint_star,
    size, star_button, tile_chip_text_width,
};
use crate::i18n::tr;
use crate::model::labels;
use crate::store::timeframe_picker::TimeframeEdit;
use crate::ui::icons::Icon;
use crate::ui::theme;
pub use buttons::bar_buttons;
use degenview_market_core::{Listing, Timeframe};
use eframe::egui::{self, Id, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2};
use grid::{COLUMNS, Grid};
use keys::Keys;
use state::{State, Typed};

/// A chip's height.
const CHIP_HEIGHT: f32 = 28.0;
/// The narrowest chip: room for the customize mark, the label and the star.
const CHIP_MIN_WIDTH: f32 = 64.0;
/// The fewest chips the picker is wide for, however many are left in a section.
const MIN_COLUMNS: usize = 5;
/// Space either side of a chip's label.
const CHIP_PADDING: f32 = 20.0;
/// Between two chips, across and down.
const CHIP_GAP: f32 = 7.0;
const ROW_HEIGHT: f32 = 30.0;
/// A line of caption text (an error, a warning).
const NOTE_HEIGHT: f32 = 24.0;

/// What the picker needs from its caller.
pub struct TimeframePickerInput<'a> {
    /// The timeframe the tab (or the preview chart) is on: lit, and what an empty field points at.
    pub current: Timeframe,
    /// The custom timeframes the person added, in any order.
    pub pinned: &'a [Timeframe],
    /// The presets the person removed.
    pub hidden: &'a [Timeframe],
    /// The starred timeframes, which the bar shows as buttons.
    pub favorites: &'a [Timeframe],
    /// The market sources of the charts the pick would reach, for the line that warns of one that
    /// cannot draw it.
    pub sources: &'a [Listing],
}

/// What the person picked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeframePick {
    Chart(Timeframe),
    /// Chart it and keep it among the chips.
    ChartAndKeep(Timeframe),
    /// Change the picker's lists; it stays open.
    Edit(TimeframeEdit),
}

/// The popover under `button`, open while the button's popup is. Returns what was picked this
/// frame; a pick closes it.
pub fn show(ui: &Ui, button: &Response, input: &TimeframePickerInput) -> Option<TimeframePick> {
    let popup_id = egui::Popup::default_response_id(button);
    let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let state_id = popup_id.with("timeframe-picker");
    if !open {
        ui.data_mut(|data| data.remove::<State>(state_id));
        // Measuring a menu nobody opened would cost every frame.
        if !button.clicked() {
            return None;
        }
    }
    let mut state = ui
        .data(|data| data.get_temp::<State>(state_id))
        .unwrap_or_default();
    let hidden = if state.customize { &[] } else { input.hidden };
    let grid = Grid::new(input.pinned, input.favorites, hidden);
    // Sized from every chip there could be, so Customize does not resize them.
    let chip = chip_size(ui, &Grid::new(input.pinned, input.favorites, &[]));
    // As many chips across as the fullest section has (never fewer than a few), so removing
    // timeframes narrows the picker, but not past what its header and keys need.
    let columns = grid.widest_row().clamp(MIN_COLUMNS, COLUMNS);
    let row = chip.x * columns as f32 + CHIP_GAP * (columns - 1) as f32 + 2.0 * HEADING_INSET;
    let main = row.max(header::footer_width(ui)).ceil();
    let content = if state.customize {
        main + sidebar::WIDTH
    } else {
        main
    };
    let width = content + MENU_FRAME_MARGIN;
    // A click on a chip's menu is one outside the picker, to egui.
    let close_behavior = if state.menu.is_some() {
        egui::PopupCloseBehavior::IgnoreClicks
    } else {
        egui::PopupCloseBehavior::CloseOnClickOutside
    };
    let pick = egui::Popup::menu(button)
        .frame(menu_frame())
        .close_behavior(close_behavior)
        .align(egui::RectAlign::BOTTOM_START)
        .gap(4.0)
        .width(width)
        .show(|ui| {
            menu_scope(ui, 0.0);
            ui.set_width(content);
            Body {
                input,
                grid: &grid,
                chip,
                main,
            }
            .show(ui, &mut state, state_id)
        })
        .and_then(|shown| shown.inner);
    ui.data_mut(|data| data.insert_temp(state_id, state));
    pick
}

/// Every chip as wide as the longest label needs.
fn chip_size(ui: &Ui, grid: &Grid) -> Vec2 {
    let label = grid
        .all()
        .map(|timeframe| tile_chip_text_width(ui, &timeframe.label()))
        .fold(0.0, f32::max);
    let width = (label + 2.0 * CHIP_PADDING).max(CHIP_MIN_WIDTH);
    vec2(width.ceil(), CHIP_HEIGHT)
}

/// One frame of the open popover.
struct Body<'a> {
    input: &'a TimeframePickerInput<'a>,
    grid: &'a Grid,
    chip: Vec2,
    /// The width of the chips' column.
    main: f32,
}

impl Body<'_> {
    fn show(&self, ui: &mut Ui, state: &mut State, id: Id) -> Option<TimeframePick> {
        let current = self.input.current;
        let in_form =
            state.customize && ui.memory(|memory| memory.has_focus(sidebar::count_id(id)));
        let keys = Keys::read(ui.ctx(), state.query.is_empty(), in_form);
        if let Some(step) = keys.step
            && let Some(from) = state.highlighted(current)
            && let Some(to) = self.grid.step(from, step)
        {
            state.moved = Some(to);
        }

        let mut pick = None;
        let top = ui.cursor().min;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let customize = state.customize;
            ui.vertical(|ui| {
                ui.set_width(self.main);
                pick = self.column(ui, state, id);
            });
            if customize {
                ui.vertical(|ui| {
                    ui.set_width(sidebar::WIDTH);
                    let mut custom = self.input.pinned.to_vec();
                    custom.sort();
                    pick = sidebar::show(
                        ui,
                        &mut state.form,
                        &custom,
                        self.input.favorites,
                        !self.input.hidden.is_empty(),
                        id,
                    )
                    .or(pick);
                });
                ui.painter().vline(
                    top.x + self.main,
                    top.y + 10.0..=ui.min_rect().bottom() - 4.0,
                    Stroke::new(1.0, theme::separator()),
                );
            }
        });
        header::separator(ui);
        header::footer(ui, self.main);

        if let Some(timeframe) = state.highlighted(current) {
            if keys.keep {
                pick = Some(TimeframePick::ChartAndKeep(timeframe));
            } else if keys.chart {
                pick = Some(TimeframePick::Chart(timeframe));
            }
        }
        // Editing the lists leaves the picker open.
        if matches!(
            pick,
            Some(TimeframePick::Chart(_) | TimeframePick::ChartAndKeep(_))
        ) || keys.close
        {
            ui.close();
        }
        pick
    }

    /// The header, the field and the chips.
    fn column(&self, ui: &mut Ui, state: &mut State, id: Id) -> Option<TimeframePick> {
        if header::header(ui, state.customize) {
            state.customize = !state.customize;
        }
        // Level with the chips: the field and the lines under it keep the same margins.
        let field = ui
            .horizontal(|ui| {
                ui.add_space(HEADING_INSET);
                ui.vertical(|ui| {
                    ui.set_width(self.main - 2.0 * HEADING_INSET);
                    compact_search_box(
                        ui,
                        Icon::Clock,
                        &mut state.query,
                        false,
                        tr!("Type any timeframe: 22m, 3h, 2D"),
                        id.with("field"),
                        !state.focused_once,
                    )
                })
                .inner
            })
            .inner;
        state.focused_once = true;
        if field.cleared {
            state.query.clear();
        }
        if field.changed || field.cleared {
            state.moved = None;
        }
        header::separator(ui);

        let typed = Typed::read(&state.query);
        let highlighted = state.highlighted(self.input.current);
        let mut pick = None;
        match typed {
            Typed::Valid(timeframe) if !self.grid.contains(timeframe) => {
                pick = typed_row(
                    ui,
                    timeframe,
                    highlighted == Some(timeframe),
                    self.input.favorites.contains(&timeframe),
                );
            }
            Typed::Invalid(error) => note(ui, &error.to_string()),
            Typed::Empty | Typed::Valid(_) => {}
        }
        pick = self.chips(ui, state, highlighted).or(pick);
        if let Some(warning) =
            highlighted.and_then(|timeframe| warning::cannot_chart(self.input.sources, timeframe))
        {
            note(ui, &warning);
        }
        pick
    }
}

/// The row that offers a typed timeframe none of the chips is: "Chart 22m", what it is, and a
/// star that adds it to the favorites.
fn typed_row(
    ui: &mut Ui,
    timeframe: Timeframe,
    highlighted: bool,
    favorite: bool,
) -> Option<TimeframePick> {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let target = Rect::from_center_size(
        pos2(rect.right() - HEADING_INSET - 11.0, rect.center().y),
        Vec2::splat(22.0),
    );
    let star = star_button(
        ui,
        target,
        response.id.with("star"),
        &timeframe.label(),
        favorite,
    );
    let lit = highlighted || response.hovered() || star.hovered();
    if lit {
        ui.painter().rect_filled(
            rect.shrink2(vec2(HEADING_INSET - 6.0, 0.0)),
            5.0,
            theme::selected_tint(true),
        );
    }
    let label = galley(
        ui,
        &tr!("Chart {timeframe}", timeframe = timeframe),
        size::BODY,
        MEDIUM,
        theme::text_primary(),
        rect.width(),
    );
    let description = galley(
        ui,
        &labels::timeframe_description(timeframe),
        size::SUBHEADLINE,
        REGULAR,
        theme::text_secondary(),
        rect.width(),
    );
    let middle = rect.center().y;
    ui.painter().galley(
        pos2(rect.left() + HEADING_INSET, middle - label.size().y / 2.0),
        label,
        theme::text_primary(),
    );
    ui.painter().galley(
        pos2(
            target.left() - 8.0 - description.size().x,
            middle - description.size().y / 2.0,
        ),
        description,
        theme::text_secondary(),
    );
    paint_star(ui, &star, favorite, lit, None, 13.0);
    if star.clicked() {
        Some(TimeframePick::Edit(TimeframeEdit::ToggleFavorite(
            timeframe,
        )))
    } else {
        response
            .clicked()
            .then_some(TimeframePick::Chart(timeframe))
    }
}

/// One line of caption text, cut at the popover's edge.
fn note(ui: &mut Ui, message: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), NOTE_HEIGHT), Sense::hover());
    let line = galley(
        ui,
        message,
        size::CAPTION,
        REGULAR,
        theme::text_secondary(),
        rect.width() - 2.0 * HEADING_INSET,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + HEADING_INSET,
            rect.center().y - line.size().y / 2.0,
        ),
        line,
        theme::text_secondary(),
    );
}
