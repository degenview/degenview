//! Account report over the current account snapshot and shared execution history.

use crate::i18n::{tr, tr_n};
use crate::model::metatrader::AccountCurrency;
use crate::model::portfolio::format::Tone;
use crate::service::metatrader::{
    history::{
        Execution, HistoryPeriod, HistoryView, Performance, PositionSummary, ReportHistory,
        ReportSelection, ReportTable,
    },
    positions::Positions,
};
use crate::ui::broker::chart_trading::side_tag;
use crate::ui::kit::{self, sheet, size, time_text};
use crate::ui::portfolio::blocks::{StatCard, stat_card, tone_or};
use crate::ui::theme;
use degenview_brokers::Decimal;
use eframe::egui::{self, Pos2, Sense, Stroke, Ui, vec2};
use egui_extras::{Column, TableBuilder};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    None,
    Close,
    CloseAll,
    Export(ReportSelection),
}

pub(crate) fn show(
    ctx: &egui::Context,
    id: egui::Id,
    book: &Positions,
    fresh: bool,
    can_close_positions: bool,
    history: &ReportHistory,
    exporting: bool,
) -> Action {
    let viewport = ctx.content_rect();
    let width = (viewport.width() - 24.0).clamp(180.0, 760.0);
    let body_height = (viewport.height() - 176.0).clamp(96.0, 680.0);
    let id = sheet::window_id(ctx, id);
    let selection_id = id.with("selection");
    let mut selection = ctx
        .data(|data| data.get_temp::<ReportSelection>(selection_id))
        .unwrap_or_default();
    let (action, escaped) = sheet::show_escapable(ctx, id, width, |ui| {
        sheet::inset(ui, |ui| {
            ui.add_space(18.0);
            sheet::header_with(
                ui,
                tr!("MetaTrader 5 account report"),
                &format!("{} #{}", book.account.server, book.account.login),
                |_| {},
            );
            ui.add_space(14.0);
        });
        kit::divider(ui);
        // Size the scroll area from the viewport. Using the modal's previous size
        // makes the footer move on each pass while the body grows to its limit.
        let body = ui
            .allocate_ui_with_layout(
                vec2(ui.available_width(), body_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    kit::scroll::keep_bars_visible(ui);
                    egui::ScrollArea::vertical()
                        .max_height(body_height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            sheet::inset(ui, |ui| {
                                contents(
                                    ui,
                                    id,
                                    book,
                                    fresh,
                                    can_close_positions,
                                    history,
                                    &mut selection,
                                )
                            })
                        })
                },
            )
            .inner;
        kit::scroll::fade_edges(
            ui.painter(),
            body.inner_rect,
            theme::floating(),
            kit::scroll::Beyond::of(
                body.state.clamped_offset().y,
                body.content_size.y,
                body.inner_rect.height(),
            ),
        );
        let mut close = false;
        let mut export = false;
        let can_export = !exporting
            && matches!(history, ReportHistory::Ready(history)
            if !history.window(selection.period, selection.symbol.as_deref()).executions.is_empty());
        sheet::footer_split(
            ui,
            |ui| {
                export = kit::sheet_button(ui, tr!("Export CSV…"), false, can_export).clicked();
            },
            |ui| close = kit::sheet_button(ui, tr!("Close"), true, true).clicked(),
        );
        if close {
            Action::Close
        } else if body.inner {
            Action::CloseAll
        } else if export {
            Action::Export(selection.clone())
        } else {
            Action::None
        }
    });
    ctx.data_mut(|data| data.insert_temp(selection_id, selection));
    if escaped { Action::Close } else { action }
}

fn contents(
    ui: &mut Ui,
    id: egui::Id,
    book: &Positions,
    fresh: bool,
    can_close_positions: bool,
    history: &ReportHistory,
    selection: &mut ReportSelection,
) -> bool {
    let currency = &book.currency;
    ui.add_space(14.0);
    if !fresh {
        text(ui, tr!("Out of date"), size::BODY, theme::text_secondary());
        ui.add_space(8.0);
    }
    cards(
        ui,
        &[
            StatCard::new(tr!("Balance"), money(currency, book.totals.balance, false)),
            StatCard::new(tr!("Equity"), money(currency, book.totals.equity, false)),
            StatCard::new(
                tr!("Floating P&L"),
                money(currency, book.totals.floating, true),
            )
            .tone(tone(book.totals.floating)),
        ],
    );
    ui.add_space(14.0);
    let open_count = if book.positions.is_empty() {
        String::new()
    } else {
        book.positions.len().to_string()
    };
    let close_all = ui
        .horizontal_wrapped(|ui| {
            ui.label(kit::text(
                tr!("Open positions"),
                size::HEADLINE,
                kit::SEMIBOLD,
                theme::text_primary(),
            ));
            if !open_count.is_empty() {
                text(ui, &open_count, size::CAPTION, theme::text_secondary());
            }
            ui.add_enabled_ui(can_close_positions && !book.positions.is_empty(), |ui| {
                kit::destructive_button(ui, tr!("Close All")).clicked()
            })
            .inner
        })
        .inner;
    ui.add_space(6.0);
    if book.positions.is_empty() {
        text(
            ui,
            tr!("No open positions"),
            size::BODY,
            theme::text_secondary(),
        );
    }
    for position in book.positions.iter().take(3) {
        let pnl = book.floating.get(&position.ticket).copied();
        ui.horizontal_wrapped(|ui| {
            text(ui, &position.symbol, size::BODY, theme::text_primary());
            text(
                ui,
                side_tag(position.side),
                size::BODY,
                theme::text_secondary(),
            );
            text(
                ui,
                &position.lots.to_string(),
                size::BODY,
                theme::text_secondary(),
            );
            text(
                ui,
                &money(currency, pnl, true),
                size::BODY,
                tone_or(tone(pnl), theme::text_secondary()),
            );
        });
    }
    if let Some(count) = book
        .positions
        .len()
        .checked_sub(3)
        .filter(|count| *count > 0)
    {
        text(
            ui,
            &tr!("{count} more", count = count),
            size::CAPTION,
            theme::text_secondary(),
        );
    }
    ui.add_space(16.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(kit::text(
            tr!("History"),
            size::HEADLINE,
            kit::SEMIBOLD,
            theme::text_primary(),
        ));
        let labels =
            HistoryPeriod::ALL.map(|choice| tr_n!(choice.days(), "{count} day", "{count} days"));
        if let Some(index) =
            kit::menu_picker_fitted(ui, 0.0, &labels, selection.period as usize, true)
        {
            selection.period = HistoryPeriod::ALL[index];
        }
        if let ReportHistory::Ready(history) = history {
            let mut labels: Vec<_> = std::iter::once(tr!("All symbols"))
                .chain(history.symbols())
                .map(str::to_owned)
                .collect();
            // A rolling refresh can age out every fill for the selected symbol.
            let selected = selection.symbol.as_ref().map_or(0, |name| {
                if let Some(index) = labels[1..].iter().position(|symbol| symbol == name) {
                    index + 1
                } else {
                    labels.push(name.clone());
                    labels.len() - 1
                }
            });
            let width = kit::fitted_picker_width(ui, 0.0, &labels).min(ui.max_rect().width());
            if let Some(index) = kit::menu_picker(ui, width, &labels, selected, labels.len() > 1) {
                selection.symbol = (index != 0).then(|| labels[index].clone());
            }
        }
    });
    ui.add_space(6.0);
    match history {
        ReportHistory::Loading => {
            let area = ui
                .allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::hover())
                .0;
            kit::loading::message(ui, area, tr!("Loading…"));
        }
        ReportHistory::Unavailable => {
            text(
                ui,
                tr!("History Unavailable"),
                size::BODY,
                theme::text_secondary(),
            );
        }
        ReportHistory::Ready(history) => {
            let view = history.window(selection.period, selection.symbol.as_deref());
            if view.executions.is_empty() {
                text(
                    ui,
                    tr!("No History Yet"),
                    size::BODY,
                    theme::text_secondary(),
                );
            } else {
                history_body(ui, id, currency, view, &mut selection.table);
            }
        }
    }
    ui.add_space(14.0);
    close_all
}

fn history_body(
    ui: &mut Ui,
    id: egui::Id,
    currency: &AccountCurrency,
    view: HistoryView<'_>,
    table: &mut ReportTable,
) {
    let performance = view.performance;
    let net = performance.map(|stats| stats.net);
    let win_rate = performance
        .filter(|stats| stats.closes > 0)
        .map(|stats| format!("{:.1}%", 100.0 * stats.wins as f64 / stats.closes as f64))
        .unwrap_or_else(|| "—".to_owned());
    let factor = performance
        .and_then(|stats| stats.profit_factor)
        .map(|value| format!("{value:.2}"))
        .unwrap_or_else(|| "—".to_owned());
    let closing_fills = Some(tr!("Closing executions").to_owned());
    cards(
        ui,
        &[
            StatCard::new(tr!("Realized P&L"), money(currency, net, true)).tone(tone(net)),
            StatCard::new(tr!("Win rate"), win_rate).caption(closing_fills.clone()),
            StatCard::new(tr!("Profit factor"), factor).caption(closing_fills),
            StatCard::new(
                tr!("Max drawdown"),
                money(currency, performance.map(|stats| stats.drawdown), false),
            ),
        ],
    );
    if let Some(stats) = performance {
        ui.add_space(12.0);
        heading(
            ui,
            tr!("Cumulative realized P&L"),
            &money(currency, net, true),
        );
        curve(ui, stats);
    }
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        kit::segmented(
            ui,
            id.with("table"),
            &[
                (ReportTable::Executions, tr!("Executions")),
                (ReportTable::Positions, tr!("Positions")),
            ],
            table,
        );
        let count = match table {
            ReportTable::Executions => view.executions.len(),
            ReportTable::Positions => view.positions.len(),
        };
        text(
            ui,
            &count.to_string(),
            size::CAPTION,
            theme::text_secondary(),
        );
    });
    ui.add_space(6.0);
    match table {
        ReportTable::Executions => executions(ui, currency, view.executions),
        ReportTable::Positions => positions(ui, currency, view.positions),
    }
}

fn positions(ui: &mut Ui, currency: &AccountCurrency, positions: &[PositionSummary]) {
    let width = ui.available_width();
    let detailed = width >= 480.0;
    let mut table = TableBuilder::new(ui)
        .striped(true)
        .vscroll(false)
        .column(Column::remainder().clip(true));
    if detailed {
        table = table.column(Column::exact(width * 0.18));
    }
    table
        .columns(Column::exact(width * 0.18), 2)
        .column(Column::exact(width * 0.24))
        .header(25.0, |mut row| {
            row.col(|ui| table_cell(ui, tr!("Symbol"), theme::text_secondary()));
            if detailed {
                row.col(|ui| table_cell(ui, tr!("Position ID"), theme::text_secondary()));
            }
            for label in [tr!("First entry"), tr!("Last exit"), tr!("Net profit")] {
                row.col(|ui| table_cell(ui, label, theme::text_secondary()));
            }
        })
        .body(|body| {
            body.rows(24.0, positions.len(), |mut row| {
                let position = &positions[row.index()];
                let color = theme::text_primary();
                row.col(|ui| {
                    ui.add(
                        egui::Label::new(kit::text(
                            &position.symbol,
                            size::CAPTION,
                            kit::REGULAR,
                            color,
                        ))
                        .truncate(),
                    )
                    .on_hover_text(format!("{} · #{}", position.symbol, position.position));
                });
                if detailed {
                    row.col(|ui| table_cell(ui, &position.position.to_string(), color));
                }
                for point in [position.first_entry, position.last_exit] {
                    row.col(|ui| match point {
                        Some(point) => {
                            let price = point.price.to_string();
                            ui.add(
                                egui::Label::new(kit::text(
                                    &price,
                                    size::CAPTION,
                                    kit::REGULAR,
                                    color,
                                ))
                                .truncate(),
                            )
                            .on_hover_text(format!(
                                "{price} · {} {}",
                                report_date(point.time_ms),
                                time_text::clock_time_seconds(Some(point.time_ms))
                            ));
                        }
                        None => table_cell(ui, "—", theme::text_secondary()),
                    });
                }
                row.col(|ui| {
                    table_cell(
                        ui,
                        &money(currency, position.net, true),
                        tone_or(tone(position.net), color),
                    )
                });
            })
        });
}

fn executions(ui: &mut Ui, currency: &AccountCurrency, fills: &[Execution]) {
    let width = ui.available_width();
    let detailed = width >= 470.0;
    let mut table = TableBuilder::new(ui)
        .striped(true)
        .vscroll(false)
        .column(Column::exact(width * 0.20))
        .column(Column::remainder().clip(true))
        .column(Column::exact(width * 0.13));
    if detailed {
        table = table.columns(Column::exact(width * 0.13), 2);
    }
    table
        .column(Column::exact(width * 0.24))
        .header(25.0, |mut row| {
            for title in [tr!("Date"), tr!("Symbol"), tr!("Side")] {
                row.col(|ui| table_cell(ui, title, theme::text_secondary()));
            }
            if detailed {
                for title in [tr!("Volume"), tr!("Price")] {
                    row.col(|ui| table_cell(ui, title, theme::text_secondary()));
                }
            }
            row.col(|ui| table_cell(ui, tr!("Net profit"), theme::text_secondary()));
        })
        .body(|body| {
            body.rows(24.0, fills.len(), |mut row| {
                let fill = &fills[row.index()];
                let color = theme::text_primary();
                row.col(|ui| {
                    let date = report_date(fill.point.time_ms);
                    ui.add(
                        egui::Label::new(kit::text(&date, size::CAPTION, kit::REGULAR, color))
                            .truncate(),
                    )
                    .on_hover_text(format!(
                        "{date} {}",
                        time_text::clock_time_seconds(Some(fill.point.time_ms))
                    ));
                });
                row.col(|ui| table_cell(ui, &fill.symbol, color));
                row.col(|ui| table_cell(ui, side_tag(fill.point.side), color));
                if detailed {
                    row.col(|ui| table_cell(ui, &fill.volume.to_string(), color));
                    row.col(|ui| table_cell(ui, &fill.point.price.to_string(), color));
                }
                row.col(|ui| {
                    table_cell(
                        ui,
                        &money(currency, fill.net, true),
                        tone_or(tone(fill.net), color),
                    )
                });
            })
        });
}

fn report_date(ms: i64) -> String {
    let offset = crate::model::timezone::effective_offset_secs(ms);
    time_text::date_text(ms + offset * 1_000)
}

fn curve(ui: &mut Ui, stats: &Performance) {
    let values = &stats.curve;
    let Some((&(first, _), &(last, _))) = values.first().zip(values.last()) else {
        return;
    };
    let rect = ui
        .allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover())
        .0;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, kit::CARD_RADIUS, theme::card_fill(false));
    let plot = rect.shrink(10.0);
    let (low, high) = values
        .iter()
        .fold((Decimal::ZERO, Decimal::ZERO), |(low, high), (_, pnl)| {
            (low.min(*pnl), high.max(*pnl))
        });
    let number = |value: Decimal| value.to_string().parse::<f64>().unwrap_or(0.0);
    let (low, high) = (number(low), number(high));
    let y = |value: Decimal| {
        let value = number(value);
        let fraction = if low == high {
            0.5
        } else {
            ((value - low) / (high - low)) as f32
        };
        plot.bottom() - fraction * plot.height()
    };
    painter.hline(
        plot.x_range(),
        y(Decimal::ZERO),
        Stroke::new(1.0, theme::separator()),
    );
    let points: Vec<_> = values
        .iter()
        .enumerate()
        .map(|(index, &(time, pnl))| {
            let fraction = if last == first {
                index as f32 / (values.len() - 1).max(1) as f32
            } else {
                ((time - first) as f64 / (last - first) as f64) as f32
            };
            Pos2::new(plot.left() + fraction * plot.width(), y(pnl))
        })
        .collect();
    painter.add(egui::Shape::line(
        points,
        Stroke::new(1.5, tone_or(tone(Some(stats.net)), theme::text_secondary())),
    ));
}

fn cards(ui: &mut Ui, cards: &[StatCard<'_>]) {
    let width = ui.available_width();
    let columns = if width >= 450.0 { cards.len() } else { 2 };
    for row in cards.chunks(columns) {
        ui.columns(columns, |columns| {
            for (ui, card) in columns.iter_mut().zip(row) {
                if width >= 360.0 {
                    stat_card(ui, card);
                } else {
                    kit::card_frame(false).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.set_min_height(49.0);
                        text(ui, card.title, size::CAPTION, theme::text_secondary());
                        ui.add(
                            egui::Label::new(kit::text(
                                &card.value,
                                size::HEADLINE,
                                kit::SEMIBOLD,
                                tone_or(card.tone, theme::text_primary()),
                            ))
                            .wrap(),
                        );
                        if let Some(caption) = &card.caption {
                            text(ui, caption, size::CAPTION, theme::text_secondary());
                        }
                    });
                }
            }
        });
        ui.add_space(6.0);
    }
}

fn money(currency: &AccountCurrency, value: Option<Decimal>, signed: bool) -> String {
    value
        .and_then(|value| currency.money(value, signed))
        .unwrap_or_else(|| "—".to_owned())
}

fn tone(value: Option<Decimal>) -> Option<Tone> {
    match value?.cmp(&Decimal::ZERO) {
        std::cmp::Ordering::Greater => Some(Tone::Gain),
        std::cmp::Ordering::Less => Some(Tone::Loss),
        std::cmp::Ordering::Equal => None,
    }
}

fn heading(ui: &mut Ui, title: &str, detail: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(kit::text(
            title,
            size::HEADLINE,
            kit::SEMIBOLD,
            theme::text_primary(),
        ));
        if !detail.is_empty() {
            text(ui, detail, size::CAPTION, theme::text_secondary());
        }
    });
    ui.add_space(6.0);
}

fn text(ui: &mut Ui, value: &str, size: f32, color: egui::Color32) {
    ui.label(kit::text(value, size, kit::REGULAR, color));
}

fn table_cell(ui: &mut Ui, value: &str, color: egui::Color32) {
    ui.add(egui::Label::new(kit::text(value, size::CAPTION, kit::REGULAR, color)).truncate())
        .on_hover_text(value);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::app_theme::AppTheme;
    use crate::model::metatrader::{AccountTotals, ExecutionPoint, Position};
    use crate::service::metatrader::{history::AccountHistory, positions::Account};
    use crate::ui::render_tests::Clicker;
    use degenview_brokers::Side;
    use std::sync::Arc;

    fn sample() -> (Positions, ReportHistory) {
        let book = Positions {
            account: Account {
                server: "Demo".into(),
                login: 12345,
                mode: 0,
            },
            editable: true,
            positions: vec![Position {
                ticket: 1,
                identifier: 1,
                symbol: "EURUSD.a".into(),
                side: Side::Buy,
                lots: Decimal::new(5, 2),
                entry: Decimal::ONE,
                sl: None,
                tp: None,
            }],
            currency: AccountCurrency {
                code: "IDR".into(),
                digits: 2,
            },
            totals: AccountTotals {
                balance: Some(Decimal::from(2_815_794)),
                equity: Some(Decimal::from(2_841_562)),
                floating: Some(Decimal::from(25_768)),
            },
            floating: [(1, Decimal::from(25_768))].into(),
            orders: None,
        };
        let amounts = [0, 1250, 8600, 6500, 9800];
        let values: Vec<_> = amounts
            .into_iter()
            .enumerate()
            .map(|(index, pnl)| {
                (
                    1_800_000_000_000 + index as i64 * 86_400_000,
                    Decimal::from(pnl),
                )
            })
            .collect();
        let executions = values
            .windows(2)
            .rev()
            .map(|pair| Execution {
                symbol: "XAUUSD.a".into(),
                position: 42,
                point: ExecutionPoint {
                    time_ms: pair[1].0,
                    price: 3314.15,
                    side: Side::Sell,
                },
                volume: Decimal::new(5, 2),
                net: Some(pair[1].1 - pair[0].1),
                closing: true,
                initial_entry: false,
            })
            .chain(std::iter::once(Execution {
                symbol: "XAUUSD.a".into(),
                position: 42,
                point: ExecutionPoint {
                    time_ms: values[0].0,
                    price: 3290.75,
                    side: Side::Buy,
                },
                volume: Decimal::new(20, 2),
                net: Some(Decimal::ZERO),
                closing: false,
                initial_entry: true,
            }))
            .collect();
        let history = ReportHistory::Ready(Arc::new(AccountHistory::new(
            executions,
            values.last().unwrap().0 + 8 * 86_400_000,
        )));
        (book, history)
    }

    #[test]
    fn metatrader_account_report_shows_cached_executions_and_can_close() {
        let (book, history) = sample();
        let mut open = true;
        let exported = std::cell::RefCell::new(None);
        let mut draw = |ui: &mut Ui| {
            if open {
                match show(
                    ui.ctx(),
                    egui::Id::unique("mt5-report-test"),
                    &book,
                    true,
                    true,
                    &history,
                    false,
                ) {
                    Action::Close => open = false,
                    Action::Export(selection) => {
                        exported.replace(Some(selection));
                    }
                    _ => {}
                }
            }
        };
        let mut screen = Clicker::new(vec2(850.0, 900.0));
        for _ in 0..4 {
            screen.frame(Vec::new(), &mut draw);
        }
        let words = screen.words();
        assert!(
            words
                .iter()
                .any(|word| word == "MetaTrader 5 account report")
        );
        assert!(words.iter().any(|word| word == "XAUUSD.a"));
        screen.click_text("30 days", &mut draw);
        screen.click_text("7 days", &mut draw);
        assert!(screen.words().iter().any(|word| word == "No History Yet"));
        screen.click_text("All symbols", &mut draw);
        screen.click_text("XAUUSD.a", &mut draw);
        screen.click_text("7 days", &mut draw);
        screen.click_text("14 days", &mut draw);
        screen.click_text("Positions", &mut draw);
        assert!(screen.words().iter().any(|word| word == "42"));
        screen.click("Export CSV…", &mut draw);
        assert_eq!(
            *exported.borrow(),
            Some(ReportSelection {
                period: HistoryPeriod::TwoWeeks,
                symbol: Some("XAUUSD.a".into()),
                table: ReportTable::Positions,
            })
        );
        screen.click("Close", &mut draw);
        assert!(!open);
    }

    #[test]
    #[ignore = "writes pictures"]
    fn gallery_of_metatrader_account_report() {
        let _restore = theme::RestoreDefaultTheme;
        let (book, history) = sample();
        for (width, app_theme, name) in [
            (800.0, AppTheme::Dark, "metatrader-account-report-dark"),
            (
                410.0,
                AppTheme::Light,
                "metatrader-account-report-light-narrow",
            ),
        ] {
            let mut screen = Clicker::new(vec2(width, 850.0));
            theme::install(&screen.context(), app_theme);
            let id = egui::Id::unique(name);
            let ctx = screen.context();
            let selection_id = sheet::window_id(&ctx, id).with("selection");
            ctx.data_mut(|data| {
                data.insert_temp(
                    selection_id,
                    ReportSelection {
                        table: ReportTable::Positions,
                        ..Default::default()
                    },
                )
            });
            let mut draw = |ui: &mut Ui| {
                show(ui.ctx(), id, &book, true, true, &history, false);
            };
            for _ in 0..4 {
                screen.frame(Vec::new(), &mut draw);
            }
            screen.save(name, &mut draw);
        }
    }
}
