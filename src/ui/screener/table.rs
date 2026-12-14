//! The results: one row for each market, its symbol and a column for each plot the script
//! shows. Before a scan the columns are there and the rows are not; while it runs rows fill in as
//! markets answer.

use super::{ScreenerAction, ScreenerTab, states};
use crate::host::screener::{ScreenerHost, ScriptView, cell_text};
use crate::i18n::{tr, tr_n};
use crate::model::screener::{Column, RowError, RowState, SortKey};
use crate::ui::icons::Icon;
use crate::ui::kit::grid::{self, Col, RowContext, TableSpec};
use crate::ui::kit::{self, REGULAR, SEMIBOLD};
use crate::ui::theme;
use eframe::egui::{Color32, Rect, ScrollArea, Sense, Ui, Vec2, pos2, vec2};

const ROW_HEIGHT: f32 = 44.0;

fn symbol_column() -> Col {
    Col::new(150.0, 2.2, false)
}

fn plot_column() -> Col {
    Col::new(96.0, 1.0, true)
}

/// A plot's colour on the last bar, as the chart would draw it.
fn plot_colour(rgba: Option<u32>) -> Color32 {
    rgba.map_or_else(theme::text_primary, |rgba| {
        Color32::from_rgba_unmultiplied(
            (rgba >> 24) as u8,
            (rgba >> 16) as u8,
            (rgba >> 8) as u8,
            rgba as u8,
        )
    })
}

impl ScreenerTab {
    pub(super) fn show_body(&mut self, ui: &mut Ui, actions: &mut Vec<ScreenerAction>) {
        let shown = self.host.shown();
        let columns: Vec<Col> = std::iter::once(symbol_column())
            .chain(shown.iter().map(|_| plot_column()))
            .collect();
        let minimum: f32 = columns.iter().map(|column| column.min).sum::<f32>()
            + 2.0 * (grid::ROW_INSET + grid::INSET);
        let width = ui.available_width().max(minimum);
        let height = ui.available_height().max(140.0);
        ScrollArea::horizontal()
            .id_salt(("screener-x", self.id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
                let outer = Rect::from_min_max(
                    pos2(rect.left() + grid::INSET, rect.top()),
                    pos2(rect.right() - grid::INSET, rect.bottom()),
                );
                grid::paint_page_frame(ui, outer);
                self.show_table(ui, outer, &shown, &columns, actions);
            });
    }

    fn show_table(
        &mut self,
        ui: &mut Ui,
        outer: Rect,
        shown: &[Column],
        columns: &[Col],
        actions: &mut Vec<ScreenerAction>,
    ) {
        let visible = self.host.visible();
        let headers: Vec<String> = std::iter::once(tr!("Symbol").to_owned())
            .chain(shown.iter().map(Column::name))
            .collect();
        let sorted = self.host.spec().sort.and_then(|sort| {
            let column = match sort.key {
                SortKey::Symbol => Some(0),
                SortKey::Plot(site) => shown
                    .iter()
                    .position(|column| column.site == site)
                    .map(|position| position + 1),
            }?;
            Some((column, !sort.descending))
        });
        let selected = self
            .selected
            .and_then(|row| visible.iter().position(|index| *index == row));
        let host = &self.host;
        let ctx = ui.ctx().clone();
        let mut opened: Option<usize> = None;
        let output = grid::show_table(
            ui,
            outer,
            &TableSpec {
                id: "screener-results",
                columns,
                headers: &headers,
                row_height: ROW_HEIGHT,
                count: visible.len(),
                sorted,
                selected,
                has_footer: true,
            },
            &mut self.navigation,
            |ui, row| {
                let index = visible[row.index];
                paint_row(ui, host, index, shown, row);
                if row.response.double_clicked() {
                    opened = Some(index);
                }
                let label = host.rows()[index].label.clone();
                kit::fitted_context_menu(
                    ui,
                    row.response,
                    &[(tr!("Open in New Tab"), None), (tr!("Copy Symbol"), None)],
                    |ui| {
                        if kit::header_controls::action(
                            ui,
                            Icon::ArrowUpRightSquare,
                            tr!("Open in New Tab"),
                        ) {
                            opened = Some(index);
                        }
                        if kit::header_controls::action(ui, Icon::CopyDoc, tr!("Copy Symbol")) {
                            ctx.copy_text(label.clone());
                        }
                    },
                );
            },
        );
        if let Some(position) = output.row_clicked.or(output.moved_to) {
            self.selected = visible.get(position).copied();
        }
        if output.activated
            && let Some(position) = selected
        {
            opened = visible.get(position).copied();
        }
        if let Some(column) = output.header_clicked {
            let key = match column {
                0 => SortKey::Symbol,
                position => SortKey::Plot(shown[position - 1].site),
            };
            self.host.set_sort(key);
        }
        if let Some(index) = opened
            && let Some(item) = self.host.item(index)
        {
            actions.push(ScreenerAction::OpenMarket(item.clone()));
        }

        self.body_message(ui, outer, visible.len());
        self.footer(ui, outer, visible.len());
    }

    /// What stands in the table's body while there is nothing to list.
    fn body_message(&mut self, ui: &mut Ui, outer: Rect, visible: usize) {
        let area = grid::body_rect(outer).shrink2(vec2(0.0, grid::HEADER_HEIGHT));
        let area = Rect::from_min_max(
            pos2(area.left(), area.top() + grid::HEADER_HEIGHT),
            area.max,
        );
        match self.host.script() {
            ScriptView::Loading => {
                grid::loading_message(ui, area, tr!("Reading the indicator…"));
                return;
            }
            ScriptView::Refused(refusal) => {
                let (title, detail) = refusal_words(refusal);
                let detail = detail.to_owned();
                if states::message(
                    ui,
                    area,
                    Icon::InfoCircle,
                    title,
                    &detail,
                    Some((Icon::Indicators, tr!("Choose an Indicator"))),
                ) {
                    self.open_picker();
                }
                return;
            }
            ScriptView::Ready(_) => {}
        }
        if visible > 0 {
            return;
        }
        let Some(list) = self.host.chosen_list() else {
            states::message(
                ui,
                area,
                Icon::List,
                tr!("No watchlists"),
                tr!("Create a watchlist in the sidebar, then scan it here."),
                None,
            );
            return;
        };
        if list.count == 0 {
            states::message(
                ui,
                area,
                Icon::List,
                tr!("This watchlist is empty"),
                tr!("Add markets to it, or choose another watchlist."),
                None,
            );
            return;
        }
        if self.host.is_scanning() {
            grid::loading_message(ui, area, tr!("Waiting for the first markets…"));
            return;
        }
        if !self.host.has_results() {
            let detail = tr_n!(
                list.count,
                "Run the indicator over the {count} market in “{list}”.",
                "Run the indicator over the {count} markets in “{list}”.",
                list = list.name
            );
            if states::message(
                ui,
                area,
                Icon::Screener,
                tr!("Nothing scanned yet"),
                &detail,
                Some((Icon::PlayFill, tr!("Scan"))),
            ) {
                self.selected = None;
                self.host.start_scan();
            }
            return;
        }
        // Results, and the filters keep none of them.
        if states::message(
            ui,
            area,
            Icon::Filter,
            tr!("No market matches"),
            tr!("Loosen the filters to see more."),
            Some((Icon::Trash, tr!("Remove All Filters"))),
        ) {
            self.host.set_filters(Vec::new());
        }
    }

    fn footer(&self, ui: &mut Ui, outer: Rect, visible: usize) {
        let total = self.host.rows().len();
        let count = if total == 0 {
            String::new()
        } else {
            tr!("{shown} of {total}", shown = visible, total = total)
        };
        let note = if self.host.is_scanning() {
            let (done, total) = self.host.progress();
            tr!("Scanning {done} of {total}", done = done, total = total)
        } else {
            tr!(
                "Values are of the last bar of the {timeframe} chart.",
                timeframe = self.host.spec().timeframe.label()
            )
        };
        grid::footer(ui, outer, &count, &note);
    }
}

fn refusal_words(refusal: &crate::host::screener::ScriptRefusal) -> (&'static str, String) {
    use crate::host::screener::ScriptRefusal as Refusal;
    match refusal {
        Refusal::Missing => (
            tr!("This indicator is not here"),
            tr!("It was deleted, or it was saved on another computer.").to_owned(),
        ),
        Refusal::Compile(message) => (tr!("This indicator does not compile"), message.clone()),
        Refusal::Strategy => (
            tr!("A strategy cannot be screened"),
            tr!("It places orders. Choose an indicator.").to_owned(),
        ),
        Refusal::Library => (
            tr!("A library cannot be screened"),
            tr!("It draws nothing. Choose an indicator.").to_owned(),
        ),
        Refusal::NoOutput => (
            tr!("Nothing to screen"),
            tr!("The indicator shows no plot and no alert condition.").to_owned(),
        ),
    }
}

fn paint_row(ui: &mut Ui, host: &ScreenerHost, index: usize, shown: &[Column], row: &RowContext) {
    let data = &host.rows()[index];
    let cells = row.cells;
    let primary = theme::text_primary();
    let secondary = theme::text_secondary();

    // Symbol: the market's mark, then its ticker over its name.
    let symbol = cells[0];
    if let Some(item) = host.item(index) {
        let icon = Rect::from_center_size(
            pos2(symbol.left() + grid::CELL_PAD + 13.0, symbol.center().y),
            Vec2::splat(26.0),
        );
        kit::ticker_icon(
            ui,
            icon,
            &item.instrument.symbol,
            &item.label,
            item.instrument.source,
        );
        let left = icon.right() + 10.0;
        let width = (symbol.right() - left - 6.0).max(20.0);
        let ticker = kit::galley(ui, &data.label, kit::size::BODY, SEMIBOLD, primary, width);
        let name = kit::galley(
            ui,
            &item.name,
            kit::size::CAPTION,
            REGULAR,
            secondary,
            width,
        );
        let total = ticker.size().y + name.size().y + 1.0;
        let top = symbol.center().y - total / 2.0;
        let name_top = top + ticker.size().y + 1.0;
        ui.painter()
            .galley(pos2(left, top), ticker, Color32::PLACEHOLDER);
        ui.painter()
            .galley(pos2(left, name_top), name, Color32::PLACEHOLDER);
    }

    match &data.state {
        RowState::Ready => {
            for (position, column) in shown.iter().enumerate() {
                let cell = row.cells[position + 1];
                let value = data.cell(column.site);
                let text = cell_text(column, value.and_then(|cell| cell.last));
                let colour = match value.and_then(|cell| cell.last) {
                    Some(_) => plot_colour(value.and_then(|cell| cell.colour)),
                    None => theme::text_tertiary(),
                };
                grid::cell_text(
                    ui,
                    cell,
                    &Col::new(0.0, 0.0, true),
                    &text,
                    kit::size::BODY,
                    REGULAR,
                    colour,
                );
            }
        }
        RowState::Waiting => {
            for position in 0..shown.len() {
                grid::cell_text(
                    ui,
                    row.cells[position + 1],
                    &Col::new(0.0, 0.0, true),
                    "…",
                    kit::size::BODY,
                    REGULAR,
                    theme::text_tertiary(),
                );
            }
        }
        RowState::Failed(error) => {
            // The reason takes the plots' room, on one line.
            if let (Some(first), Some(last)) = (row.cells.get(1), row.cells.last()) {
                let span = Rect::from_min_max(first.min, last.max);
                let reason = error_text(error);
                let rect = grid::cell_text(
                    ui,
                    span,
                    &Col::new(0.0, 0.0, false),
                    &reason,
                    kit::size::SUBHEADLINE,
                    REGULAR,
                    theme::text_tertiary(),
                );
                ui.interact(rect, row.response.id.with("reason"), Sense::hover())
                    .on_hover_text(reason);
            }
        }
    }
}

fn error_text(error: &RowError) -> String {
    match error {
        RowError::NoCandles => tr!("No candles for this market").to_owned(),
        RowError::Candles(message) => message.clone(),
        RowError::Script(message) => message.clone(),
        RowError::Incomplete => tr!("Not scanned").to_owned(),
    }
}
