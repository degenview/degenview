//! Live orders on a chart card: the SELL / BUY pills in the card header (with the broker's own best
//! bid and ask), and a line and pill on the plot for each working order.
//!
//! The lines sit on the chart's own price scale, like paper trading's, and look the same on
//! purpose where they can: but they are amber-tagged "LIVE" wherever they could be mistaken for
//! paper, and they behave more carefully:
//!
//! * A line is the order **as the broker has it**. Dragging one shows where it would land, and on
//!   release it proposes a change; the line stays at its price until the broker confirms the edit.
//!   Escape while dragging drops the proposal.
//! * ✕ asks to cancel; the line stays, marked "cancel requested", until the broker confirms.
//! * Nothing here places or changes anything: the card returns actions and the workspace opens the
//!   ticket, the edit sheet or the cancel question, each of which shows what will be sent.
//! * Live orders are never drawn into a shared snapshot of the chart.

use degenview_brokers::{Decimal, Side, validate};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Vec2};

use crate::i18n::tr;
use crate::model::broker::chart::Unavailable;
use crate::model::broker::ticket::display;
use crate::trading::model::{ChartPosition, StatTone};
use crate::ui::accessibility;
use crate::ui::broker::badge::LIVE;
use crate::ui::chart::card::PriceScale;
use crate::ui::kit;
use crate::ui::paper::chart_trading::{Drag, Pill, marker, paint_resting_marker};
use crate::ui::theme;

/// One working order, as a line.
#[derive(Clone, Debug, PartialEq)]
pub struct OrderLine {
    pub id: String,
    pub side: Side,
    /// `LMT`, `STP-LMT`...
    pub tag: String,
    /// Where the line sits (a pixel position; the figures shown come from `price_text`).
    pub price: f64,
    pub price_text: String,
    /// The size still to fill, with its unit.
    pub remaining_text: String,
    /// The line's tint: buy or sell.
    pub tint: Color32,
    /// "Cancel requested" and the like.
    pub note: Option<&'static str>,
    pub can_edit: bool,
    pub can_cancel: bool,
}

/// One line of an open position: its entry or its liquidation price. Nothing on it can be dragged
/// or closed.
#[derive(Clone, Debug, PartialEq)]
pub struct PositionLine {
    pub price: f64,
    pub tag: String,
    pub text: String,
    pub pnl: Option<(String, Color32)>,
    pub tint: Color32,
}

/// The lines of one open position: where it was entered, and where it would be liquidated when the
/// venue says. A price that is not a number is left out.
pub(crate) fn position_lines(position: ChartPosition) -> impl Iterator<Item = PositionLine> {
    let (tag, tint) = if position.long {
        (tr!("LIVE LONG"), theme::up())
    } else {
        (tr!("LIVE SHORT"), theme::down())
    };
    // An old position stays where it was, in gray and without a profit that no longer moves.
    let stale = position.stale;
    let tint = if stale { theme::text_secondary() } else { tint };
    let pnl = position.pnl.filter(|_| !stale).map(|(text, tone)| {
        let color = match tone {
            StatTone::Profit => theme::up(),
            StatTone::Loss => theme::down(),
            _ => theme::text_secondary(),
        };
        (text, color)
    });
    let entry = position
        .entry
        .to_string()
        .parse()
        .ok()
        .map(|price| PositionLine {
            price,
            tag: tag.to_owned(),
            text: if stale {
                tr!(
                    "{size} @ {price} · out of date",
                    size = position.size_text,
                    price = position.entry_text
                )
            } else {
                tr!(
                    "{size} @ {price}",
                    size = position.size_text,
                    price = position.entry_text
                )
            },
            pnl,
            tint,
        });
    let liquidation = position.liquidation.and_then(|(price, text)| {
        Some(PositionLine {
            price: price.to_string().parse().ok()?,
            tag: tr!("LIQUIDATION").to_owned(),
            text,
            pnl: None,
            tint: if stale { tint } else { kit::ORANGE },
        })
    });
    entry.into_iter().chain(liquidation)
}

/// What the user did to the lines this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum BrokerOverlayAction {
    /// ✕: ask to cancel the order.
    Cancel(String),
    /// A line was dropped on a new price: propose the change (nothing is sent yet).
    ProposeEdit {
        id: String,
        price: Decimal,
    },
    /// A line was clicked: show the order.
    Open(String),
    Protection(super::protection::Action),
    MetaTraderPending {
        scope: egui::Id,
        action: crate::model::metatrader::PendingAction,
    },
    MetaTraderPendingEdit {
        scope: egui::Id,
        order: crate::model::metatrader::WorkingOrder,
    },
    /// The floating MetaTrader trade bar requested a market order with its selected volume.
    MetaTraderMarket {
        side: Side,
        lots: Decimal,
    },
    MetaTraderAccountReport,
    /// A protection label was clicked; show its details without changing the order.
    MetaTraderLevelInfo {
        title: String,
        message: String,
        rows: Vec<(String, String)>,
    },
}

/// Everything a chart card needs for live trading, and what the user did to it. The workspace
/// fills the inputs each frame and drains the outputs; the default draws nothing.
#[derive(Default)]
pub struct BrokerCardState {
    /// In: a live venue is active and this chart's market resolves to the broker's: draw its lines.
    pub show_lines: bool,
    /// In: draw the SELL / BUY pills. `Err` says why not and is their tooltip.
    pub order_entry: Option<Result<(), Unavailable>>,
    pub broker_name: String,
    pub bid: Option<String>,
    pub ask: Option<String>,
    pub lines: Vec<OrderLine>,
    /// In: the open positions' prices, drawn with the order lines.
    pub positions: Vec<PositionLine>,
    pub protection: Option<super::protection::Overlay>,
    pub metatrader_account: Option<MetaTraderAccountSummary>,
    pub metatrader_history: Option<std::sync::Arc<crate::model::metatrader::TradeMarkers>>,
    /// In: the market's price step, to put a dropped line on it.
    pub price_increment: Option<Decimal>,
    /// Out: what the user did to the lines.
    pub actions: Vec<BrokerOverlayAction>,
}

pub struct MetaTraderAccountSummary {
    pub currency: crate::model::metatrader::AccountCurrency,
    pub totals: crate::model::metatrader::AccountTotals,
    pub fresh: bool,
}

impl BrokerCardState {
    /// Whether the header has pills to show (a live venue with a market to trade).
    pub fn pills_visible(&self) -> bool {
        self.order_entry.is_some()
    }

    pub(in crate::ui) fn show_markers(
        &self,
        ui: &mut egui::Ui,
        plot: Rect,
        scale: &PriceScale,
    ) -> Vec<BrokerOverlayAction> {
        let mut actions = Vec::new();
        if !self.show_lines {
            return actions;
        }
        // Positions lie under the order lines, so an order at the same price can still be reached.
        self.paint_positions(
            &ui.painter().with_clip_rect(plot),
            plot,
            scale,
            ui.visuals().text_color(),
        );
        let esc = ui.input(|input| input.key_pressed(egui::Key::Escape));
        for line in &self.lines {
            let id = egui::Id::unique(("broker-order", line.id.as_str()));
            let dragging = ui.ctx().data(|data| data.get_temp::<f32>(id.with("y")));
            let dropped_flag = id.with("dropped-by-escape");
            if dragging.is_some() && esc {
                // The press is spent on the drag: nothing else answers it.
                crate::ui::kit::focus::take_escape(ui.ctx());
                // Escape drops the proposal: the line goes back, nothing is asked.
                ui.ctx().data_mut(|data| {
                    data.remove::<f32>(id.with("y"));
                    data.insert_temp(dropped_flag, true);
                });
            }
            let dragging = ui.ctx().data(|data| data.get_temp::<f32>(id.with("y")));
            let landing = dragging.and_then(|y| self.landing_price(scale, y));
            let y = dragging.unwrap_or_else(|| scale.y(line.price));
            let shown = landing.map_or_else(|| line.price_text.clone(), display);
            let pill = line_pill(line, &shown);
            let result = marker(ui, plot, y, &pill, id, line.can_edit);
            if result.closed && line.can_cancel {
                ui.ctx().data_mut(|data| data.remove::<f32>(id.with("y")));
                actions.push(BrokerOverlayAction::Cancel(line.id.clone()));
                continue;
            }
            match result.drag {
                Drag::Moving(y) => {
                    let cancelled = ui
                        .ctx()
                        .data(|data| data.get_temp::<bool>(dropped_flag))
                        .unwrap_or(false);
                    if !cancelled {
                        ui.ctx().data_mut(|data| data.insert_temp(id.with("y"), y));
                    }
                }
                Drag::Dropped(y) => {
                    let cancelled = ui.ctx().data_mut(|data| {
                        data.remove::<f32>(id.with("y"));
                        let flag = data.get_temp::<bool>(dropped_flag).unwrap_or(false);
                        data.remove::<bool>(dropped_flag);
                        flag
                    });
                    if !cancelled
                        && let Some(price) = self.landing_price(scale, y)
                        && Some(price) != price_of(line)
                    {
                        actions.push(BrokerOverlayAction::ProposeEdit {
                            id: line.id.clone(),
                            price,
                        });
                    }
                }
                Drag::None => {}
            }
            if result.clicked && !result.closed && line.can_edit && dragging.is_none() {
                actions.push(BrokerOverlayAction::Open(line.id.clone()));
            }
        }
        actions
    }

    /// The lines as they rest, with nothing to point at.
    pub(in crate::ui) fn paint_markers(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        scale: &PriceScale,
        text_color: Color32,
    ) {
        if !self.show_lines {
            return;
        }
        self.paint_positions(painter, plot, scale, text_color);
        for line in &self.lines {
            let pill = line_pill(line, &line.price_text);
            paint_resting_marker(painter, plot, scale.y(line.price), &pill, text_color);
        }
    }

    fn paint_positions(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        scale: &PriceScale,
        text_color: Color32,
    ) {
        for line in &self.positions {
            let pill = Pill {
                tag: line.tag.clone(),
                tint: line.tint,
                text: line.text.clone(),
                pnl: line.pnl.clone(),
                close_label: String::new(),
            };
            paint_resting_marker(painter, plot, scale.y(line.price), &pill, text_color);
        }
    }

    /// Where a dragged line would land: the pointer's price on the chart's scale, on the market's
    /// increment. `None` without a price step (so nothing is proposed that could not be valid).
    fn landing_price(&self, scale: &PriceScale, y: f32) -> Option<Decimal> {
        validate::snap_to_increment(scale.price(y), self.price_increment?)
    }
}

fn price_of(line: &OrderLine) -> Option<Decimal> {
    validate::snap_to_increment(line.price, Decimal::new(1, 8))
}

/// SELL or BUY, as a pill and a table tag say it.
pub fn side_tag(side: Side) -> &'static str {
    match side {
        Side::Buy => tr!("BUY"),
        Side::Sell => tr!("SELL"),
    }
}

/// What a line's pill says.
pub fn line_pill(line: &OrderLine, price_text: &str) -> Pill {
    let side = side_tag(line.side);
    let text = match line.note {
        Some(note) => tr!(
            "{side} {size} @ {price} · {note}",
            side = side,
            size = line.remaining_text,
            price = price_text,
            note = note
        ),
        None => tr!(
            "{side} {size} @ {price}",
            side = side,
            size = line.remaining_text,
            price = price_text
        ),
    };
    // No label is no ✕: an order that cannot be cancelled from here offers none.
    let close_label = match line.side {
        _ if !line.can_cancel => String::new(),
        Side::Buy => tr!("Cancel live buy order at {price}", price = price_text),
        Side::Sell => tr!("Cancel live sell order at {price}", price = price_text),
    };
    Pill {
        tag: tr!("LIVE {tag}", tag = line.tag),
        tint: line.tint,
        text,
        pnl: None,
        close_label,
    }
}

/// Height of a header pill.
const QUICK_TRADE_HEIGHT: f32 = 24.0;
/// Gap between the two header pills.
const QUICK_TRADE_GAP: f32 = 4.0;

/// What a header pill says: the side and, when the broker quotes one, its price.
fn quick_trade_text(word: &str, price: Option<&str>) -> String {
    match price {
        Some(price) => tr!("{side}  {price}", side = word, price = price),
        None => word.to_owned(),
    }
}

/// The room SELL and BUY take in the header, from the prices they show. A long price (74,396.74
/// against 0.5412) is wider than any fixed guess, and a header that reserved too little pushed the
/// pills out past its own edge, where they could not be clicked.
pub fn quick_trade_width(ui: &egui::Ui, bid: Option<&str>, ask: Option<&str>) -> f32 {
    let pill = |word: &str, price: Option<&str>| {
        ui.painter()
            .layout_no_wrap(
                quick_trade_text(word, price),
                FontId::proportional(11.5),
                theme::down(),
            )
            .size()
            .x
            + 18.0
    };
    pill(side_tag(Side::Sell), bid) + pill(side_tag(Side::Buy), ask) + QUICK_TRADE_GAP
}

/// SELL and BUY in the card header with the broker's own best bid and ask (not the chart's last
/// price: they are not the same price and only the broker's can be traded). They open the ticket;
/// nothing is placed from here. Returns the side pressed.
///
/// The pills are laid out left to right in a block of their own, so SELL is always the left one,
/// even in the header's right-to-left end.
pub fn quick_trade_buttons(
    ui: &mut egui::Ui,
    broker: &str,
    bid: Option<&str>,
    ask: Option<&str>,
    entry: Result<(), Unavailable>,
) -> Option<Side> {
    trade_buttons(ui, broker, bid, ask, entry, true)
}

pub(crate) fn market_trade_buttons(
    ui: &mut egui::Ui,
    broker: &str,
    bid: Option<&str>,
    ask: Option<&str>,
    entry: Result<(), Unavailable>,
) -> Option<Side> {
    trade_buttons(ui, broker, bid, ask, entry, false)
}

fn trade_buttons(
    ui: &mut egui::Ui,
    broker: &str,
    bid: Option<&str>,
    ask: Option<&str>,
    entry: Result<(), Unavailable>,
    opens_ticket: bool,
) -> Option<Side> {
    let size = Vec2::new(quick_trade_width(ui, bid, ask), QUICK_TRADE_HEIGHT);
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Min), |ui| {
        let mut pressed = None;
        ui.spacing_mut().item_spacing.x = QUICK_TRADE_GAP;
        for (side, price, tint) in [
            (Side::Sell, bid, theme::down()),
            (Side::Buy, ask, theme::up()),
        ] {
            let word = side_tag(side);
            let text = quick_trade_text(word, price);
            let galley = ui
                .painter()
                .layout_no_wrap(text, FontId::proportional(11.5), tint);
            let size = Vec2::new(galley.size().x + 18.0, QUICK_TRADE_HEIGHT);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let enabled = entry.is_ok();
            let alpha = match (enabled, response.hovered()) {
                (false, _) => 0.06,
                (true, true) => 0.26,
                (true, false) => 0.14,
            };
            ui.painter()
                .rect_filled(rect, 6.0, tint.gamma_multiply(alpha));
            ui.painter().rect_stroke(
                rect,
                6.0,
                egui::Stroke::new(1.0, LIVE.gamma_multiply(if enabled { 0.55 } else { 0.2 })),
                egui::StrokeKind::Inside,
            );
            ui.painter().galley(
                Pos2::new(rect.left() + 9.0, rect.center().y - galley.size().y / 2.0),
                galley,
                if enabled {
                    tint
                } else {
                    tint.gamma_multiply(0.45)
                },
            );
            let label = tr!("Live {side} at {broker}", side = word, broker = broker);
            let help = match entry {
                Ok(()) if opens_ticket => match side {
                    Side::Sell => tr!(
                        "Live: sell at {broker}. Opens the order ticket; nothing is sent from here.",
                        broker = broker
                    ),
                    Side::Buy => tr!(
                        "Live: buy at {broker}. Opens the order ticket; nothing is sent from here.",
                        broker = broker
                    ),
                },
                Ok(()) => label.clone(),
                Err(reason) => reason.text().to_owned(),
            };
            // The header is drawn over the plot, whose crosshair cursor would show here.
            let cursor = if enabled {
                egui::CursorIcon::PointingHand
            } else {
                egui::CursorIcon::NotAllowed
            };
            let response = accessibility::label(response, label)
                .on_hover_text(help)
                .on_hover_cursor(cursor);
            if enabled && response.clicked() {
                pressed = Some(side);
            }
        }
        pressed
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn d(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    fn line() -> OrderLine {
        OrderLine {
            id: "o1".to_owned(),
            side: Side::Buy,
            tag: "LMT".to_owned(),
            price: 100.0,
            price_text: "100.00".to_owned(),
            remaining_text: "0.5".to_owned(),
            tint: theme::up(),
            note: None,
            can_edit: true,
            can_cancel: true,
        }
    }

    #[test]
    fn an_old_position_says_so_and_shows_no_profit() {
        let position = ChartPosition {
            id: "BTC-USDT:Long".to_owned(),
            long: true,
            size_text: "0.01".to_owned(),
            entry: "90000".parse().unwrap(),
            entry_text: "90,000".to_owned(),
            liquidation: None,
            pnl: Some(("+5 USDT".to_owned(), StatTone::Profit)),
            stale: true,
        };
        let line = position_lines(position).next().unwrap();
        assert_eq!(line.text, "0.01 @ 90,000 · out of date");
        assert!(line.pnl.is_none());
    }

    #[test]
    fn a_pill_says_it_is_live_what_it_is_and_what_cancelling_it_does() {
        let pill = line_pill(&line(), "100.00");
        assert_eq!(pill.tag, "LIVE LMT");
        assert_eq!(pill.text, "BUY 0.5 @ 100.00");
        assert!(pill.close_label.contains("live buy order"));
        let fixed = OrderLine {
            can_cancel: false,
            ..line()
        };
        assert_eq!(line_pill(&fixed, "150.00").close_label, "");
        let mut asked = line();
        asked.note = Some(tr!("cancel requested"));
        assert!(
            line_pill(&asked, "100.00")
                .text
                .ends_with("cancel requested")
        );
    }

    #[test]
    fn a_dropped_line_lands_on_the_markets_price_step_and_never_without_one() {
        let mut state = BrokerCardState {
            price_increment: Some(d("0.5")),
            ..BrokerCardState::default()
        };
        let scale = PriceScale::linear(0.0, 200.0, 0.0, 200.0);
        // y = 100 is price 100; y = 99.8 is 100.2, which rounds to the step 100.0.
        assert_eq!(state.landing_price(&scale, 99.8), Some(d("100")));
        assert_eq!(state.landing_price(&scale, 99.0), Some(d("101")));
        state.price_increment = None;
        assert_eq!(
            state.landing_price(&scale, 99.0),
            None,
            "no step, no proposal"
        );
    }

    #[test]
    fn nothing_is_drawn_or_offered_until_the_workspace_says_so() {
        let state = BrokerCardState::default();
        assert!(!state.pills_visible());
        assert!(!state.show_lines);
        let with_entry = BrokerCardState {
            order_entry: Some(Err(Unavailable::InReplay)),
            ..BrokerCardState::default()
        };
        assert!(
            with_entry.pills_visible(),
            "the pills show, greyed, with the reason"
        );
    }

    // ---- Drag, drop, Escape and cancel, through the real overlay ------------------------------

    use crate::ui::render_tests::Screen;

    fn button(at: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn escape() -> Vec<egui::Event> {
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .collect()
    }

    /// Runs the overlay for a sequence of frames, each with its events; returns the actions asked.
    fn drive(state: &BrokerCardState, frames: Vec<Vec<egui::Event>>) -> Vec<BrokerOverlayAction> {
        let mut screen = Screen::new(Vec2::new(800.0, 400.0));
        let plot = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 400.0));
        // Price 0..200 over 400 points: price 100 sits at y = 200, and a point is half a price.
        let scale = PriceScale::linear(0.0, 200.0, 0.0, 400.0);
        let mut asked = Vec::new();
        for events in frames {
            let _ = screen.run(events, |ui| {
                asked.extend(state.show_markers(ui, plot, &scale));
            });
        }
        asked
    }

    fn state() -> BrokerCardState {
        BrokerCardState {
            show_lines: true,
            lines: vec![line()],
            price_increment: Some(d("0.5")),
            ..BrokerCardState::default()
        }
    }

    const BODY: Pos2 = Pos2::new(700.0, 200.0);

    #[test]
    fn dropping_a_line_proposes_its_landing_price_and_changes_nothing_by_itself() {
        let asked = drive(
            &state(),
            vec![
                vec![egui::Event::PointerMoved(BODY)],
                vec![button(BODY, true)],
                vec![egui::Event::PointerMoved(Pos2::new(700.0, 180.0))],
                vec![egui::Event::PointerMoved(Pos2::new(700.0, 150.0))],
                vec![button(Pos2::new(700.0, 150.0), false)],
                vec![],
            ],
        );
        // y = 150 is price 125.
        assert_eq!(
            asked,
            vec![BrokerOverlayAction::ProposeEdit {
                id: "o1".to_owned(),
                price: d("125")
            }]
        );
    }

    #[test]
    fn escape_while_dragging_drops_the_proposal() {
        let mut frames = vec![
            vec![egui::Event::PointerMoved(BODY)],
            vec![button(BODY, true)],
            vec![egui::Event::PointerMoved(Pos2::new(700.0, 150.0))],
            vec![egui::Event::PointerMoved(Pos2::new(700.0, 140.0))],
            escape(),
            vec![egui::Event::PointerMoved(Pos2::new(700.0, 130.0))],
        ];
        frames.push(vec![button(Pos2::new(700.0, 130.0), false)]);
        frames.push(vec![]);
        assert_eq!(drive(&state(), frames), Vec::new(), "nothing is asked");
    }

    #[test]
    fn the_escape_that_drops_a_drag_is_spent() {
        let state = state();
        let mut screen = Screen::new(Vec2::new(800.0, 400.0));
        let plot = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 400.0));
        let scale = PriceScale::linear(0.0, 200.0, 0.0, 400.0);
        for events in [
            vec![egui::Event::PointerMoved(BODY)],
            vec![button(BODY, true)],
            vec![egui::Event::PointerMoved(Pos2::new(700.0, 150.0))],
            vec![egui::Event::PointerMoved(Pos2::new(700.0, 140.0))],
            escape(),
        ] {
            let _ = screen.run(events, |ui| {
                state.show_markers(ui, plot, &scale);
            });
        }
        assert!(
            !screen
                .ctx
                .input(|input| input.key_pressed(egui::Key::Escape))
        );
    }

    #[test]
    fn a_line_that_is_not_editable_does_not_move_and_one_that_is_clicked_opens() {
        let mut fixed = state();
        fixed.lines[0].can_edit = false;
        let drag = vec![
            vec![egui::Event::PointerMoved(BODY)],
            vec![button(BODY, true)],
            vec![egui::Event::PointerMoved(Pos2::new(700.0, 150.0))],
            vec![button(Pos2::new(700.0, 150.0), false)],
            vec![],
        ];
        assert_eq!(
            drive(&fixed, drag),
            Vec::new(),
            "a line that cannot be edited cannot be dragged"
        );

        let click = vec![
            vec![egui::Event::PointerMoved(BODY)],
            vec![button(BODY, true)],
            vec![button(BODY, false)],
            vec![],
        ];
        assert_eq!(
            drive(&state(), click),
            vec![BrokerOverlayAction::Open("o1".to_owned())]
        );
    }

    #[test]
    fn the_x_asks_to_cancel_and_a_line_already_being_cancelled_cannot_be_asked_again() {
        // The close mark is at the pill's right end, inside the plot's right margin.
        let x_at = Pos2::new(800.0 - 8.0 - 11.0, 200.0);
        let click = vec![
            vec![egui::Event::PointerMoved(x_at)],
            vec![button(x_at, true)],
            vec![button(x_at, false)],
            vec![],
        ];
        assert_eq!(
            drive(&state(), click.clone()),
            vec![BrokerOverlayAction::Cancel("o1".to_owned())]
        );
        let mut cancelling = state();
        cancelling.lines[0].can_cancel = false;
        assert_eq!(drive(&cancelling, click), Vec::new());
    }

    #[test]
    #[ignore = "writes pictures"]
    fn gallery_of_chart_trading() {
        let _restore = theme::RestoreDefaultTheme;
        for light in [false, true] {
            let mut screen = Screen::new(Vec2::new(760.0, 300.0));
            screen.ctx.set_theme(if light {
                egui::ThemePreference::Light
            } else {
                egui::ThemePreference::Dark
            });
            let mut state = state();
            state.lines = vec![
                OrderLine {
                    price: 150.0,
                    price_text: "150.00".into(),
                    ..line()
                },
                OrderLine {
                    id: "o2".to_owned(),
                    side: Side::Sell,
                    tint: theme::down(),
                    price: 60.0,
                    price_text: "60.00".into(),
                    note: Some("cancel requested"),
                    can_cancel: false,
                    can_edit: false,
                    ..line()
                },
            ];
            let plot = Rect::from_min_size(Pos2::new(0.0, 40.0), Vec2::new(760.0, 260.0));
            let scale = PriceScale::linear(0.0, 200.0, 40.0, 260.0);
            let mut output = None;
            for _ in 0..3 {
                output = Some(screen.run(vec![], |ui| {
                    theme::sync(ui.ctx());
                    ui.painter().rect_filled(
                        Rect::from_min_size(Pos2::ZERO, Vec2::new(760.0, 300.0)),
                        0.0,
                        crate::ui::kit::window(),
                    );
                    let _ = state.show_markers(ui, plot, &scale);
                    let mut header = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(Rect::from_min_size(
                                Pos2::new(12.0, 8.0),
                                Vec2::new(740.0, 28.0),
                            ))
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    let _ = quick_trade_buttons(
                        &mut header,
                        "Acme",
                        Some("89,999.50"),
                        Some("90,000.50"),
                        Ok(()),
                    );
                    let _ = quick_trade_buttons(
                        &mut header,
                        "Acme",
                        None,
                        None,
                        Err(Unavailable::InReplay),
                    );
                }));
            }
            screen.save(
                &format!("live-chart-{}", if light { "light" } else { "dark" }),
                output.unwrap(),
            );
        }
    }

    /// Draws the live pills at the right end of a right-to-left row, the way a card header does,
    /// and returns the pills' block, the side pressed and the cursor the frame asked for.
    fn header_row(
        screen: &mut Screen,
        entry: Result<(), Unavailable>,
        events: Vec<egui::Event>,
    ) -> (Rect, Option<Side>, egui::CursorIcon) {
        let mut block = Rect::NOTHING;
        let mut pressed = None;
        let output = screen.run(events, |ui| {
            theme::sync(ui.ctx());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                let drawn = ui.scope(|ui| {
                    quick_trade_buttons(ui, "Coinbase", Some("64,348.10"), Some("64,348.20"), entry)
                });
                block = drawn.response.rect;
                pressed = drawn.inner;
            });
        });
        (block, pressed, output.platform_output.cursor_icon)
    }

    #[test]
    fn sell_is_the_left_pill_and_buy_the_right_even_in_a_right_to_left_row() {
        let mut screen = Screen::new(Vec2::new(600.0, 100.0));
        header_row(&mut screen, Ok(()), vec![]);
        let (block, _, _) = header_row(&mut screen, Ok(()), vec![]);
        for (x, side) in [
            (block.left() + 10.0, Side::Sell),
            (block.right() - 10.0, Side::Buy),
        ] {
            let at = Pos2::new(x, block.center().y);
            header_row(&mut screen, Ok(()), vec![egui::Event::PointerMoved(at)]);
            header_row(&mut screen, Ok(()), vec![button(at, true)]);
            let (_, pressed, _) = header_row(&mut screen, Ok(()), vec![button(at, false)]);
            assert_eq!(pressed, Some(side), "a click at x = {x}");
        }
    }

    #[test]
    fn the_pills_show_a_pointing_hand_and_a_blocked_one_a_not_allowed_cursor() {
        for (entry, cursor) in [
            (Ok(()), egui::CursorIcon::PointingHand),
            (Err(Unavailable::NotConnected), egui::CursorIcon::NotAllowed),
        ] {
            let mut screen = Screen::new(Vec2::new(600.0, 100.0));
            header_row(&mut screen, entry, vec![]);
            let (block, _, _) = header_row(&mut screen, entry, vec![]);
            let at = block.center();
            header_row(&mut screen, entry, vec![egui::Event::PointerMoved(at)]);
            let (_, _, shown) = header_row(&mut screen, entry, vec![]);
            assert_eq!(shown, cursor);
        }
    }
}
