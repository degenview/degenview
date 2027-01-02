//! Position prices and drag targets on the live chart.

use super::chart_trading::BrokerOverlayAction;
use crate::i18n::tr;
use crate::model::metatrader::{
    AccountCurrency, PendingAction, PendingAmendment, Position, PositionAction, PositionProfit,
    PriceSpec, Protection, WorkingOrder,
};
use crate::ui::chart::card::PriceScale;
use crate::ui::paper::chart_trading::{
    PILL_HEIGHT, Pill, marker_label, paint_marker_label, paint_marker_preview,
};
use crate::ui::{kit, theme};
use degenview_brokers::{Decimal, Side, validate};
use degenview_market_core::market::metatrader::TerminalMarket;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};

const ROW: f32 = PILL_HEIGHT + 4.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub scope: egui::Id,
    pub position: Position,
    pub operation: PositionAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LevelTarget {
    Position(u64, u64),
    Limit(u64),
}

impl LevelTarget {
    fn position(position: &Position) -> Self {
        Self::Position(position.ticket, position.identifier)
    }
}

#[derive(Clone, Copy)]
pub struct ProposedLevel {
    pub scope: egui::Id,
    pub target: LevelTarget,
    /// `None` targets a pending limit entry; `Some` targets an SL or TP.
    pub kind: Option<Protection>,
    /// `None` marks the current target for removal or cancellation.
    pub price: Option<Decimal>,
}

pub struct Overlay {
    pub proposed: Option<ProposedLevel>,
    pub snapshot: Weak<crate::service::metatrader::positions::Snapshot>,
    pub scope: egui::Id,
    pub positions: Vec<Position>,
    pub orders: Vec<WorkingOrder>,
    pub orders_available: bool,
    pub currency: AccountCurrency,
    pub profits: HashMap<u64, PositionProfit>,
    pub labels: OnceLock<Labels>,
    pub market: Option<Arc<TerminalMarket>>,
    pub prices: PriceSpec,
    pub fresh: bool,
    pub show_handles: bool,
    pub editable: bool,
}

#[derive(Default)]
pub struct Labels {
    positions: HashMap<(u64, Option<Protection>), PositionLabel>,
    orders: HashMap<(u64, Option<Protection>), String>,
    normal: Vec<PriceRow>,
    inverted: Vec<PriceRow>,
}

struct PositionLabel {
    plain: String,
    with_ticket: String,
    pnl: Option<(String, Ordering)>,
}

impl Labels {
    fn prepare(overlay: &Overlay) -> Self {
        let mut labels = Self::default();
        for (index, position) in overlay.positions.iter().enumerate() {
            let profit = overlay
                .profits
                .get(&position.ticket)
                .copied()
                .unwrap_or_default();
            for (kind, price, value) in [
                (None, Some(position.entry), profit.floating),
                (Some(Protection::StopLoss), position.sl, profit.sl),
                (Some(Protection::TakeProfit), position.tp, profit.tp),
            ] {
                let Some(price) = price else { continue };
                labels.add_row(price, position.ticket, Row::Position(index, kind));
                let plain = if kind.is_some() {
                    overlay.prices.format(price)
                } else {
                    position.lots.to_string()
                };
                let with_ticket = format!("{plain} · #{:04}", position.ticket % 10_000);
                let pnl = value.and_then(|value| {
                    let value = value.round_dp(overlay.currency.digits.min(12));
                    let text = overlay.currency.signed(value)?;
                    let text = if kind.is_some() {
                        format!("≈{text}")
                    } else {
                        text
                    };
                    Some((text, value.cmp(&Decimal::ZERO)))
                });
                labels.positions.insert(
                    (position.ticket, kind),
                    PositionLabel {
                        plain,
                        with_ticket,
                        pnl,
                    },
                );
            }
        }
        for (index, order) in overlay.orders.iter().enumerate() {
            labels.add_row(order.draft.price, order.ticket, Row::Pending(index, None));
            labels.orders.insert(
                (order.ticket, None),
                format!(
                    "{} · {}",
                    order.draft.lots,
                    overlay.prices.format(order.draft.price)
                ),
            );
            if order.draft.kind.is_limit() {
                for kind in [Protection::StopLoss, Protection::TakeProfit] {
                    if let Some(price) = order.draft.level(kind) {
                        labels.add_row(price, order.ticket, Row::Pending(index, Some(kind)));
                        labels
                            .orders
                            .insert((order.ticket, Some(kind)), overlay.prices.format(price));
                    }
                }
            }
        }
        labels.inverted = labels.normal.clone();
        labels
            .normal
            .sort_by(|a, b| b.price.total_cmp(&a.price).then(a.ticket.cmp(&b.ticket)));
        labels
            .inverted
            .sort_by(|a, b| a.price.total_cmp(&b.price).then(a.ticket.cmp(&b.ticket)));
        labels
    }

    fn add_row(&mut self, price: Decimal, ticket: u64, row: Row) {
        if let Some(price) = price_as_number(price) {
            self.normal.push(PriceRow { price, ticket, row });
        }
    }

    fn visible_rows(&self, plot: Rect, scale: &PriceScale) -> &[PriceRow] {
        let rows = if scale.inverted {
            &self.inverted
        } else {
            &self.normal
        };
        // Search in screen space, including levels that project onto the plot edge.
        let start = rows.partition_point(|row| scale.y(row.price) < plot.top());
        let visible = &rows[start..];
        let end = visible.partition_point(|row| scale.y(row.price) <= plot.bottom());
        &visible[..end.min((plot.height() / ROW) as usize)]
    }
}

#[derive(Clone)]
struct DragPreview {
    source: egui::Id,
    y: f32,
    entry_y: Option<f32>,
    label: Pill,
    dashed: bool,
}

#[derive(Clone, Copy)]
struct ChartPrices<'a> {
    plot: Rect,
    scale: &'a PriceScale,
}

struct DragLabel<'a> {
    original: Option<Decimal>,
    tag: &'a str,
    color: Color32,
    entry_y: Option<f32>,
    dashed: bool,
    show_on_release: bool,
}

struct PendingRow<'a> {
    order: &'a WorkingOrder,
    kind: Option<Protection>,
    text: &'a str,
    clustered: bool,
}

#[derive(Clone, Copy)]
enum Row {
    Position(usize, Option<Protection>),
    Pending(usize, Option<Protection>),
}

#[derive(Clone, Copy)]
struct PriceRow {
    price: f64,
    ticket: u64,
    row: Row,
}

pub fn level_name(kind: Protection) -> &'static str {
    match kind {
        Protection::StopLoss => tr!("Stop loss"),
        Protection::TakeProfit => tr!("Take profit"),
    }
}

pub fn remove_label(kind: Protection) -> &'static str {
    match kind {
        Protection::StopLoss => tr!("Remove stop loss"),
        Protection::TakeProfit => tr!("Remove take profit"),
    }
}

fn level_tag(kind: Protection, exists: bool) -> &'static str {
    match (kind, exists) {
        (Protection::StopLoss, true) => "SL",
        (Protection::TakeProfit, true) => "TP",
        (Protection::StopLoss, false) => "+SL",
        (Protection::TakeProfit, false) => "+TP",
    }
}

fn tint(side: Side, kind: Option<Protection>) -> Color32 {
    match kind {
        Some(Protection::StopLoss) => theme::caution(),
        Some(Protection::TakeProfit) => theme::up(),
        None => match side {
            Side::Buy => theme::up(),
            Side::Sell => theme::down(),
        },
    }
}

fn limit_tag(kind: Protection) -> &'static str {
    match kind {
        Protection::StopLoss => tr!("Limit SL"),
        Protection::TakeProfit => tr!("Limit TP"),
    }
}

fn pill(tag: &str, text: String, tint: Color32) -> Pill {
    Pill {
        tag: tag.to_owned(),
        text,
        tint,
        pnl: None,
        close_label: String::new(),
    }
}

impl Overlay {
    fn replaces(&self, target: LevelTarget, kind: Option<Protection>) -> bool {
        self.proposed.is_some_and(|level| {
            level.scope == self.scope && level.target == target && level.kind == kind
        })
    }

    fn proposed_price(&self, proposed: ProposedLevel) -> Option<Decimal> {
        proposed
            .price
            .or_else(|| match (proposed.target, proposed.kind) {
                (LevelTarget::Position(..), Some(kind)) => self
                    .positions
                    .iter()
                    .find(|position| LevelTarget::position(position) == proposed.target)
                    .and_then(|position| position.level(kind)),
                (LevelTarget::Limit(ticket), Some(kind)) => self
                    .orders
                    .iter()
                    .find(|order| order.ticket == ticket && order.draft.kind.is_limit())
                    .and_then(|order| order.draft.level(kind)),
                (LevelTarget::Limit(ticket), None) => self
                    .orders
                    .iter()
                    .find(|order| order.ticket == ticket && order.draft.kind.is_limit())
                    .map(|order| order.draft.price),
                (LevelTarget::Position(..), None) => None,
            })
    }

    fn proposed_marker(&self, proposed: ProposedLevel) -> Option<Pill> {
        if proposed.scope != self.scope {
            return None;
        }
        let price = self.proposed_price(proposed)?;
        let (tag, text) = match (proposed.target, proposed.kind) {
            (LevelTarget::Position(..), Some(kind)) => {
                let position = self
                    .positions
                    .iter()
                    .find(|p| LevelTarget::position(p) == proposed.target)?;
                (
                    level_tag(kind, true),
                    self.price_preview(position.entry, price, || {
                        position.reward_to_risk(kind, price)
                    }),
                )
            }
            (LevelTarget::Limit(ticket), Some(kind)) => {
                let draft = &self
                    .orders
                    .iter()
                    .find(|order| order.ticket == ticket && order.draft.kind.is_limit())?
                    .draft;
                (
                    limit_tag(kind),
                    self.price_preview(draft.price, price, || draft.reward_to_risk(kind, price)),
                )
            }
            (LevelTarget::Limit(ticket), None) => {
                let order = self
                    .orders
                    .iter()
                    .find(|order| order.ticket == ticket && order.draft.kind.is_limit())?;
                (
                    order.draft.kind.label(),
                    format!("{} · {}", order.draft.lots, self.prices.format(price)),
                )
            }
            (LevelTarget::Position(..), None) => return None,
        };
        Some(pill(tag, text, theme::text_secondary()))
    }

    pub(in crate::ui) fn draw(
        &self,
        ui: &mut egui::Ui,
        plot: Rect,
        scale: &PriceScale,
        interactive: bool,
        gutter: f32,
    ) -> Option<BrokerOverlayAction> {
        if plot.height() < ROW || plot.width() <= gutter {
            return None;
        }
        let room = Rect::from_min_max(plot.min, Pos2::new(plot.right() - gutter, plot.bottom()));
        let chart = ChartPrices { plot, scale };
        let prepared = self.labels.get_or_init(|| Labels::prepare(self));
        let visible = prepared.visible_rows(plot, scale);
        let preview_id = self.scope.with("drag-preview");
        let seen_id = self.scope.with("drag-seen");
        ui.ctx().data_mut(|data| {
            data.remove::<DragPreview>(preview_id);
            data.remove::<bool>(seen_id);
            if visible.is_empty() {
                data.remove::<egui::Id>(self.scope.with("drag-owner"));
            }
        });
        if visible.is_empty() && self.proposed.is_none() {
            return None;
        }
        let mut previous = plot.top() - ROW / 2.0;
        let rows = visible.iter().filter(|row| {
            let replaced = match row.row {
                Row::Position(index, kind) => {
                    self.replaces(LevelTarget::position(&self.positions[index]), kind)
                }
                Row::Pending(index, kind) => {
                    self.replaces(LevelTarget::Limit(self.orders[index].ticket), kind)
                }
            };
            let keep_for_anchor = self.proposed.is_some_and(|proposal| {
                matches!(row.row, Row::Pending(index, kind)
                    if proposal.target == LevelTarget::Limit(self.orders[index].ticket)
                        && proposal.kind == kind)
            });
            let keep_position_removal = self.proposed.is_some_and(|proposal| {
                matches!(row.row, Row::Position(index, kind)
                    if proposal.target == LevelTarget::position(&self.positions[index])
                        && proposal.kind == kind
                        && proposal.price.is_none())
            });
            !replaced || keep_for_anchor || keep_position_removal
        });
        let count = rows.clone().count();
        let painter = ui.painter().with_clip_rect(plot);
        let fill_layer = painter.add(egui::Shape::Noop);
        let rule_layer = painter.add(egui::Shape::Noop);
        let mut rules = Vec::with_capacity(count);
        let mut marker_left = room.right();
        let mut pending_replacement = false;
        let mut entry_anchor = None;
        let mut dropped = None;
        let can_act = self.editable && self.fresh && interactive;
        let dragged = can_act.then(|| ui.ctx().dragged_id()).flatten();
        let mut rows = rows
            .map(|row| (scale.y(row.price), row.row))
            .enumerate()
            .peekable();
        let mut previous_price = f32::NEG_INFINITY;
        while let Some((index, (price_y, row))) = rows.next() {
            let clustered = price_y - previous_price < ROW
                || rows
                    .peek()
                    .is_some_and(|(_, (next, _))| next - price_y < ROW);
            previous_price = price_y;
            let ceiling = plot.bottom() - (count - index - 1) as f32 * ROW - ROW / 2.0;
            let y = price_y.max(previous + ROW).min(ceiling);
            previous = y;
            let (position, kind) = match row {
                Row::Position(index, kind) => (&self.positions[index], kind),
                Row::Pending(index, kind) => {
                    let order = &self.orders[index];
                    let (bounds, ink, proposal) = self.draw_pending(
                        ui,
                        chart,
                        room,
                        y,
                        PendingRow {
                            order,
                            kind,
                            text: &prepared.orders[&(order.ticket, kind)],
                            clustered,
                        },
                        can_act,
                    );
                    dropped = dropped.or(proposal);
                    if let Some(bounds) = bounds {
                        let replaced = self.replaces(LevelTarget::Limit(order.ticket), kind)
                            && self
                                .proposed
                                .is_some_and(|proposal| proposal.price.is_some());
                        let dragging_preview = ui.ctx().data(|data| {
                            data.get_temp::<DragPreview>(self.scope.with("drag-preview"))
                                .is_some_and(|preview| {
                                    preview.source == self.pending_id(order, kind)
                                })
                        });
                        if kind.is_none()
                            && drags_level(dragged, |kind| self.pending_id(order, Some(kind)))
                        {
                            entry_anchor = Some((bounds.right_center(), ink));
                        }
                        pending_replacement |= replaced;
                        if replaced || dragging_preview {
                            marker_left = marker_left.min(bounds.right() + 8.0);
                        } else {
                            marker_left = marker_left.min(bounds.left());
                            rules.push(marker_rule(
                                plot,
                                price_y,
                                y,
                                bounds.left(),
                                bounds.right(),
                                ink,
                                kind.is_some(),
                            ));
                        }
                    }
                    continue;
                }
            };
            let pending_removal = self.replaces(LevelTarget::position(position), kind)
                && self
                    .proposed
                    .is_some_and(|proposal| proposal.price.is_none());
            let ink = if pending_removal || !self.fresh {
                theme::text_secondary()
            } else {
                tint(position.side, kind)
            };
            let tag = match kind {
                Some(kind) => level_tag(kind, true),
                None => super::chart_trading::side_tag(position.side),
            };
            let row = &prepared.positions[&(position.ticket, kind)];
            let text = if clustered {
                &row.with_ticket
            } else {
                &row.plain
            };
            let shown = row
                .pnl
                .as_ref()
                .filter(|_| self.fresh)
                .map(|(text, ordering)| {
                    let color = match ordering {
                        Ordering::Less => theme::down(),
                        Ordering::Equal => theme::text_secondary(),
                        Ordering::Greater => theme::up(),
                    };
                    (text.clone(), color)
                });
            let tooltip = self.tooltip(position, kind, shown.is_some());
            let mut label = pill(tag, text.clone(), ink);
            label.pnl = shown;
            label.close_label = kind
                .map_or_else(|| tr!("Close position"), remove_label)
                .to_owned();
            let (rect, close) = paint_marker_label(ui, room, y, &label);
            if kind.is_none() && drags_level(dragged, |kind| self.position_id(position, Some(kind)))
            {
                entry_anchor = Some((rect.right_center(), ink));
            }
            let mut body = rect;
            if let Some(close) = close {
                body.max.x = close.left();
                if can_act
                    && close_button(
                        ui,
                        plot,
                        close,
                        self.position_id(position, kind).with("close"),
                        &label.close_label,
                    )
                {
                    dropped = Some(BrokerOverlayAction::Protection(Action {
                        scope: self.scope,
                        position: position.clone(),
                        operation: kind.map_or(PositionAction::Close, |kind| {
                            PositionAction::Protection { kind, price: None }
                        }),
                    }));
                }
            }
            if kind.is_none() || !can_act {
                ui.interact(
                    body.intersect(plot),
                    self.scope.with((position.ticket, kind, "tooltip")),
                    Sense::hover(),
                )
                .on_hover_text(&tooltip);
            }
            let mut left = rect.left();
            if let Some(kind) = kind {
                if can_act {
                    dropped = dropped.or(self.drag(ui, chart, body, position, kind, &tooltip));
                }
            } else if self.show_handles {
                for kind in [Protection::TakeProfit, Protection::StopLoss] {
                    if position.level(kind).is_none()
                        && !self.replaces(LevelTarget::position(position), Some(kind))
                        && left > plot.left() + 8.0
                    {
                        let room = Rect::from_min_max(plot.min, Pos2::new(left, plot.bottom()));
                        let (rect, _) = paint_marker_label(
                            ui,
                            room,
                            y,
                            &pill(
                                level_tag(kind, false),
                                String::new(),
                                if self.fresh {
                                    tint(position.side, Some(kind))
                                } else {
                                    theme::text_secondary()
                                },
                            ),
                        );
                        if can_act {
                            let proposal =
                                self.drag(ui, chart, rect, position, kind, level_name(kind));
                            dropped = dropped.or(proposal);
                        }
                        left = rect.left();
                    }
                }
            }
            marker_left = marker_left.min(left);
            rules.push(marker_rule(
                plot,
                price_y,
                y,
                left,
                rect.right(),
                ink,
                false,
            ));
        }
        if let Some(proposed) = self.proposed
            && proposed.price.is_some()
            && let Some(label) = self.proposed_marker(proposed)
            && let Some(price) = self.proposed_price(proposed).and_then(price_as_number)
        {
            let y = scale.y(price);
            if (plot.top()..=plot.bottom()).contains(&y) {
                let room = if pending_replacement {
                    room
                } else {
                    Rect::from_min_max(
                        room.min,
                        Pos2::new(marker_left.max(room.left()), room.bottom()),
                    )
                };
                let (rect, _) = paint_marker_label(ui, room, y, &label);
                if interactive {
                    ui.interact(
                        rect.intersect(plot),
                        self.scope.with("proposed-level"),
                        Sense::hover(),
                    )
                    .on_hover_text(tr!("Unconfirmed"));
                }
                rules.push(marker_rule(
                    plot,
                    y,
                    y,
                    rect.left(),
                    rect.right(),
                    label.tint,
                    true,
                ));
            }
        }
        let preview = ui.ctx().data_mut(|data| {
            if data.get_temp::<bool>(seen_id) != Some(true) {
                data.remove::<egui::Id>(self.scope.with("drag-owner"));
            }
            data.get_temp::<DragPreview>(preview_id)
        });
        if let Some(preview) = preview {
            let ink = preview.label.tint;
            if let Some(entry) = preview.entry_y.filter(|entry| *entry != preview.y) {
                let band = Rect::from_min_max(
                    Pos2::new(plot.left(), entry.min(preview.y)),
                    Pos2::new(plot.right(), entry.max(preview.y)),
                )
                .intersect(plot);
                painter.set(
                    fill_layer,
                    egui::Shape::rect_filled(band, 0.0, theme::with_alpha(ink, 0.12)),
                );
                // The guide lives in the gutter outside the labels, independent of the pointer.
                let x = plot.right() - (gutter * 0.5).max(4.0);
                let from = Pos2::new(x, entry);
                let to = Pos2::new(x, preview.y);
                let guide_ink = entry_anchor.map_or(ink, |(_, color)| color);
                let stroke = Stroke::new(1.0, guide_ink);
                if let Some((edge, _)) = entry_anchor {
                    let elbow = Pos2::new(egui::lerp(edge.x..=x, 0.65), edge.y);
                    rules.push(egui::Shape::line(vec![edge, elbow, from], stroke));
                }
                rules.push(egui::Shape::line_segment([from, to], stroke));
                rules.push(egui::Shape::circle_filled(from, 2.5, guide_ink));
                rules.push(egui::Shape::circle_filled(to, 2.5, theme::chrome()));
                rules.push(egui::Shape::circle_stroke(to, 2.5, stroke));
            }
            // Keep the moving label away from the stack of confirmed tickets.
            let preview_room = Rect::from_min_max(
                room.min,
                Pos2::new(marker_left.max(room.left()), room.bottom()),
            );
            paint_marker_preview(ui, preview_room, preview.y, &preview.label);
            rules.push(trade_rule(
                &[
                    Pos2::new(plot.left(), preview.y),
                    Pos2::new(plot.right(), preview.y),
                ],
                ink,
                preview.dashed,
            ));
        }
        painter.set(rule_layer, egui::Shape::Vec(rules));
        dropped
    }

    fn tooltip(&self, position: &Position, kind: Option<Protection>, has_amount: bool) -> String {
        let identifier = position.ticket;
        let ticket = tr!("Position #{identifier}", identifier = identifier);
        let ticket = if kind.is_none() {
            format!("{ticket}\n{} · {}", tr!("Entry"), position.entry)
        } else {
            ticket
        };
        let detail = match (self.fresh, kind, has_amount) {
            (false, _, _) => tr!("Position data is out of date."),
            (true, None, true) => tr!("Floating P&L"),
            (true, None, false) => "",
            (true, Some(_), true) => {
                tr!("Estimated P&L at this price, excluding fees, swap and slippage.")
            }
            (true, Some(_), false) => tr!("P&L estimate unavailable."),
        };
        if detail.is_empty() {
            ticket
        } else {
            format!("{ticket}\n{detail}")
        }
    }

    fn position_id(&self, position: &Position, kind: Option<Protection>) -> egui::Id {
        self.scope
            .with(("position", position.ticket, position.identifier, kind))
    }

    fn drag(
        &self,
        ui: &egui::Ui,
        chart: ChartPrices<'_>,
        rect: Rect,
        position: &Position,
        kind: Protection,
        tooltip: &str,
    ) -> Option<BrokerOverlayAction> {
        let tag = level_tag(kind, true);
        let response = drag_widget(
            ui,
            rect.intersect(chart.plot),
            self.position_id(position, Some(kind)),
            Sense::click_and_drag(),
            level_name(kind),
            tooltip,
        );
        if let Some(price) = self.drag_price(
            ui,
            chart,
            &response,
            position,
            DragLabel {
                original: position.level(kind),
                tag,
                color: tint(position.side, Some(kind)),
                entry_y: entry_y(chart.scale, position.entry),
                dashed: false,
                show_on_release: false,
            },
            |price| self.protection_preview(position, kind, price),
        ) {
            return Some(BrokerOverlayAction::Protection(Action {
                scope: self.scope,
                position: position.clone(),
                operation: PositionAction::Protection {
                    kind,
                    price: Some(price),
                },
            }));
        }
        if response.clicked_by(egui::PointerButton::Primary) {
            let price = position.level(kind)?;
            return Some(self.level_info(
                level_name(kind),
                tr!("Position").to_owned(),
                position.entry,
                price,
                position.lots,
                position.reward_to_risk(kind, price),
            ));
        }
        None
    }

    fn protection_preview(&self, position: &Position, kind: Protection, price: Decimal) -> String {
        self.price_preview(position.entry, price, || {
            position.reward_to_risk(kind, price)
        })
    }

    fn level_info(
        &self,
        title: &'static str,
        message: String,
        entry: Decimal,
        price: Decimal,
        lots: Decimal,
        ratio: Option<Decimal>,
    ) -> BrokerOverlayAction {
        BrokerOverlayAction::MetaTraderLevelInfo {
            title: title.to_owned(),
            message,
            rows: vec![
                (tr!("Entry").to_owned(), self.prices.format(entry)),
                (title.to_owned(), self.price_preview(entry, price, || ratio)),
                (tr!("Volume in lots").to_owned(), lots.to_string()),
            ],
        }
    }

    fn price_preview(
        &self,
        entry: Decimal,
        price: Decimal,
        reward_to_risk: impl FnOnce() -> Option<Decimal>,
    ) -> String {
        let formatted = self.prices.format(price);
        let Some(points) = self
            .prices
            .point
            .and_then(|point| price.checked_sub(entry)?.abs().checked_div(point))
        else {
            return formatted;
        };
        let points = crate::format::group_thousands(&points.round_dp(2).normalize().to_string());
        if let Some(ratio) = reward_to_risk() {
            let ratio = format!("{:.2}", ratio.round_dp(2));
            tr!(
                "{price} · {points} pt · R:R 1:{ratio}",
                price = formatted,
                points = points,
                ratio = ratio
            )
        } else {
            tr!("{price} · {points} pt", price = formatted, points = points)
        }
    }

    fn draw_pending(
        &self,
        ui: &mut egui::Ui,
        chart: ChartPrices<'_>,
        room: Rect,
        y: f32,
        row: PendingRow<'_>,
        can_act: bool,
    ) -> (Option<Rect>, Color32, Option<BrokerOverlayAction>) {
        let PendingRow {
            order,
            kind,
            text,
            clustered,
        } = row;
        let plot = chart.plot;
        let tag = kind.map_or_else(|| order.draft.kind.label(), limit_tag);
        let pending_removal = self.proposed.is_some_and(|proposal| {
            proposal.scope == self.scope
                && proposal.target == LevelTarget::Limit(order.ticket)
                && proposal.kind == kind
                && proposal.price.is_none()
        });
        let ink = if pending_removal || !self.fresh {
            theme::text_secondary()
        } else {
            tint(order.draft.kind.side(), kind)
        };
        let id = self.pending_id(order, kind);
        let can_act = can_act && order.editable();
        let text = if clustered {
            format!("{text} · #{:04}", order.ticket % 10_000)
        } else {
            text.to_owned()
        };
        let mut label = pill(tag, text, ink);
        label.close_label = kind
            .map_or_else(|| tr!("Cancel order"), remove_label)
            .to_owned();
        let marker = marker_label(ui, room, y, &label);
        let (rect, close) = marker.bounds(&label);
        let mut body = rect;
        if let Some(close) = close {
            body.max.x = close.left();
            if can_act && close_button(ui, plot, close, id.with("close"), &label.close_label) {
                marker.paint(ui, &label);
                let action = kind.map_or_else(
                    || BrokerOverlayAction::MetaTraderPending {
                        scope: self.scope,
                        action: PendingAction::Cancel(order.clone()),
                    },
                    |kind| self.amend(order, PendingAmendment::Level(kind, None)),
                );
                return (Some(rect), ink, Some(action));
            }
        }
        let tooltip = if self.fresh {
            format!("{tag} · #{}", order.ticket)
        } else {
            tr!("Pending order data is unavailable or out of date.").to_owned()
        };
        let mut proposal = if !can_act {
            ui.interact(body.intersect(plot), id, Sense::hover())
                .on_hover_text(&tooltip);
            None
        } else if let Some(kind) = kind {
            self.drag_pending_level(ui, chart, body, order, kind, &tooltip)
        } else {
            let opens_editor = order.draft.kind.is_limit();
            let sense = if opens_editor {
                Sense::click_and_drag()
            } else {
                Sense::drag()
            };
            let response = drag_widget(
                ui,
                body.intersect(plot),
                id,
                sense,
                if opens_editor { tr!("Edit order") } else { tag },
                &tooltip,
            );
            self.drag_price(
                ui,
                chart,
                &response,
                order,
                DragLabel {
                    original: Some(order.draft.price),
                    tag,
                    color: ink,
                    entry_y: None,
                    dashed: false,
                    show_on_release: true,
                },
                |price| format!("{} · {}", order.draft.lots, self.prices.format(price)),
            )
            .map(|price| self.amend(order, PendingAmendment::Entry(price)))
            .or_else(|| {
                (opens_editor && response.clicked_by(egui::PointerButton::Primary)).then(|| {
                    BrokerOverlayAction::MetaTraderPendingEdit {
                        scope: self.scope,
                        order: order.clone(),
                    }
                })
            })
        };
        // Keep the hit target in its original slot so it owns the drag until release.
        // The preview replaces its label and rule as long as it has a price on the plot.
        let replaced = self.replaces(LevelTarget::Limit(order.ticket), kind)
            && self
                .proposed
                .is_some_and(|proposal| proposal.price.is_some());
        let dragging_preview = ui.ctx().data(|data| {
            data.get_temp::<DragPreview>(self.scope.with("drag-preview"))
                .is_some_and(|preview| preview.source == id)
        });
        if order.draft.kind.is_limit() && (replaced || dragging_preview) {
            return (Some(rect), ink, proposal);
        }
        marker.paint(ui, &label);
        let mut left = rect.left();
        if kind.is_none() && order.editable() && order.draft.kind.is_limit() && self.show_handles {
            for kind in [Protection::TakeProfit, Protection::StopLoss] {
                let proposed_addition = self.replaces(LevelTarget::Limit(order.ticket), Some(kind))
                    && self
                        .proposed
                        .is_some_and(|proposal| proposal.price.is_some());
                if order.draft.level(kind).is_none()
                    && (!self.replaces(LevelTarget::Limit(order.ticket), Some(kind))
                        || proposed_addition)
                    && left > plot.left() + 8.0
                {
                    let room = Rect::from_min_max(plot.min, Pos2::new(left, plot.bottom()));
                    let color = if self.fresh {
                        tint(order.draft.kind.side(), Some(kind))
                    } else {
                        ink
                    };
                    let handle = pill(level_tag(kind, false), String::new(), color);
                    let marker = marker_label(ui, room, y, &handle);
                    let (rect, _) = marker.bounds(&handle);
                    if !proposed_addition {
                        marker.paint(ui, &handle);
                    }
                    if can_act && !proposed_addition {
                        let dropped =
                            self.drag_pending_level(ui, chart, rect, order, kind, limit_tag(kind));
                        proposal = proposal.or(dropped);
                    }
                    left = rect.left();
                }
            }
        }
        (Some(rect.with_min_x(left)), ink, proposal)
    }

    fn pending_id(&self, order: &WorkingOrder, kind: Option<Protection>) -> egui::Id {
        self.scope.with(("pending", order.ticket, kind))
    }

    fn amend(&self, order: &WorkingOrder, edit: PendingAmendment) -> BrokerOverlayAction {
        BrokerOverlayAction::MetaTraderPending {
            scope: self.scope,
            action: PendingAction::Amend {
                order: order.clone(),
                edit,
            },
        }
    }

    fn drag_pending_level(
        &self,
        ui: &egui::Ui,
        chart: ChartPrices<'_>,
        rect: Rect,
        order: &WorkingOrder,
        kind: Protection,
        tooltip: &str,
    ) -> Option<BrokerOverlayAction> {
        let tag = limit_tag(kind);
        let response = drag_widget(
            ui,
            rect.intersect(chart.plot),
            self.pending_id(order, Some(kind)),
            Sense::click_and_drag(),
            tag,
            tooltip,
        );
        let draft = &order.draft;
        if let Some(price) = self.drag_price(
            ui,
            chart,
            &response,
            order,
            DragLabel {
                original: draft.level(kind),
                tag,
                color: tint(draft.kind.side(), Some(kind)),
                entry_y: entry_y(chart.scale, draft.price),
                dashed: true,
                show_on_release: true,
            },
            |price| self.price_preview(draft.price, price, || draft.reward_to_risk(kind, price)),
        ) {
            return Some(self.amend(order, PendingAmendment::Level(kind, Some(price))));
        }
        if response.clicked_by(egui::PointerButton::Primary) {
            let price = draft.level(kind)?;
            return Some(self.level_info(
                level_name(kind),
                tr!("Pending order").to_owned(),
                draft.price,
                price,
                draft.lots,
                draft.reward_to_risk(kind, price),
            ));
        }
        None
    }

    fn drag_price<T: Clone + PartialEq + Send + Sync + 'static>(
        &self,
        ui: &egui::Ui,
        chart: ChartPrices<'_>,
        response: &egui::Response,
        target: &T,
        label: DragLabel<'_>,
        preview_text: impl FnOnce(Decimal) -> String,
    ) -> Option<Decimal> {
        let ChartPrices { plot, scale } = chart;
        let step = self.prices.step?;
        let id = response.id;
        let primary = egui::PointerButton::Primary;
        let capture_id = self.scope.with("drag-target");
        let owner_id = self.scope.with("drag-owner");
        if response.drag_started_by(primary) {
            ui.ctx().data_mut(|data| {
                data.insert_temp(owner_id, id);
                data.insert_temp(capture_id, target.clone());
            });
        }
        if (response.dragged_by(primary) || response.drag_stopped_by(primary))
            && ui.input(|input| input.key_pressed(egui::Key::Escape))
        {
            kit::focus::take_escape(ui.ctx());
            ui.ctx().data_mut(|data| data.remove::<T>(capture_id));
        }
        let stopped = response.drag_stopped_by(primary);
        if !response.dragged_by(primary) && !stopped {
            return None;
        }
        if !ui.ctx().data_mut(|data| {
            let same = data.get_temp::<egui::Id>(owner_id) == Some(id)
                && data.get_temp::<T>(capture_id).as_ref() == Some(target);
            if stopped || !same {
                data.remove::<T>(capture_id);
                if data.get_temp::<egui::Id>(owner_id) == Some(id) {
                    data.remove::<egui::Id>(owner_id);
                }
            } else {
                data.insert_temp(self.scope.with("drag-seen"), true);
            }
            same
        }) {
            return None;
        }
        // A stopped widget can still report its last interaction point inside the plot.
        // Use the release event, and ignore drag stops caused by cancelled pointer input.
        let pointer = ui
            .input(|input| {
                if stopped {
                    input.events.iter().rev().find_map(|event| match event {
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            ..
                        } => Some(*pos),
                        _ => None,
                    })
                } else {
                    input.pointer.latest_pos()
                }
            })
            .filter(|at| plot.contains(*at))?;
        let price = validate::snap_to_increment(scale.price(pointer.y), step)?;
        if price <= Decimal::ZERO {
            return None;
        }
        if stopped && label.original == Some(price) {
            return None;
        }
        // Pending orders keep their label on release until the review preview takes over.
        if stopped && !label.show_on_release {
            return Some(price);
        }
        let y = price_as_number(price).map_or(pointer.y, |price| scale.y(price));
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                self.scope.with("drag-preview"),
                DragPreview {
                    source: id,
                    y,
                    entry_y: label.entry_y,
                    label: pill(label.tag, preview_text(price), label.color),
                    dashed: label.dashed,
                },
            )
        });
        stopped.then_some(price)
    }
}

fn drags_level(dragged: Option<egui::Id>, id: impl Fn(Protection) -> egui::Id) -> bool {
    dragged.is_some_and(|dragged| {
        dragged == id(Protection::StopLoss) || dragged == id(Protection::TakeProfit)
    })
}

fn price_as_number(price: Decimal) -> Option<f64> {
    f64::try_from(price).ok()
}

fn entry_y(scale: &PriceScale, entry: Decimal) -> Option<f32> {
    price_as_number(entry)
        .map(|price| scale.y(price))
        .filter(|y| y.is_finite())
}

fn drag_widget(
    ui: &egui::Ui,
    rect: Rect,
    id: egui::Id,
    sense: Sense,
    name: &str,
    tooltip: &str,
) -> egui::Response {
    crate::ui::accessibility::label(ui.interact(rect, id, sense), name)
        .on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::Grab)
}

fn trade_rule(points: &[Pos2], ink: Color32, dashed: bool) -> egui::Shape {
    let stroke = Stroke::new(1.0, ink);
    if dashed {
        egui::Shape::Vec(egui::Shape::dashed_line(points, stroke, 5.0, 4.0))
    } else {
        egui::Shape::line(points.to_vec(), stroke)
    }
}

fn marker_rule(
    plot: Rect,
    price_y: f32,
    y: f32,
    left: f32,
    right: f32,
    ink: Color32,
    dashed: bool,
) -> egui::Shape {
    trade_rule(
        &[
            Pos2::new(plot.left(), price_y),
            Pos2::new((left - 6.0).max(plot.left()), price_y),
            Pos2::new(left, y),
            Pos2::new(right, y),
            Pos2::new(plot.right(), y),
        ],
        ink.gamma_multiply(0.55),
        dashed,
    )
}

fn close_button(ui: &egui::Ui, plot: Rect, rect: Rect, id: egui::Id, label: &str) -> bool {
    crate::ui::accessibility::label(ui.interact(rect.intersect(plot), id, Sense::click()), label)
        .on_hover_text(label)
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;

    fn position() -> Position {
        Position {
            ticket: 101,
            identifier: 10,
            symbol: "XAUUSD.a".into(),
            side: Side::Buy,
            lots: Decimal::new(1, 2),
            entry: Decimal::from(120),
            sl: None,
            tp: Some(Decimal::from(140)),
        }
    }

    fn overlay(positions: Vec<Position>) -> Overlay {
        Overlay {
            proposed: None,
            snapshot: Weak::new(),
            scope: egui::Id::unique("mt5-protection-test"),
            positions,
            orders: Vec::new(),
            orders_available: true,
            currency: AccountCurrency {
                code: "IDC".into(),
                digits: 2,
            },
            profits: HashMap::new(),
            labels: OnceLock::new(),
            market: None,
            prices: PriceSpec::from(&TerminalMarket {
                tick_size: Some(1.0),
                point: Some(1.0),
                ..TerminalMarket::default()
            }),
            fresh: true,
            show_handles: true,
            editable: true,
        }
    }

    fn working_order() -> WorkingOrder {
        WorkingOrder {
            ticket: 200,
            draft: crate::model::metatrader::PendingDraft {
                symbol: "XAUUSD.a".into(),
                kind: crate::model::metatrader::PendingKind::BuyLimit,
                lots: Decimal::new(1, 2),
                price: Decimal::from(110),
                sl: None,
                tp: None,
            },
            time: 0,
            expiration: 0,
            state: 1,
        }
    }

    #[test]
    fn metatrader_proposal_replaces_only_its_level_until_cleared() {
        let target = position();
        let mut other = target.clone();
        other.ticket += 1;
        other.entry = Decimal::from(100);
        other.tp = Some(Decimal::from(160));
        let mut overlay = overlay(vec![target.clone(), other]);
        let plot = Rect::from_min_max(egui::pos2(25.0, 35.0), egui::pos2(560.0, 380.0));
        let scale = PriceScale::linear(70.0, 175.0, plot.top(), plot.height());
        let mut screen = Screen::new(egui::vec2(620.0, 420.0));
        let proposed = ProposedLevel {
            scope: overlay.scope,
            target: LevelTarget::position(&target),
            kind: Some(Protection::TakeProfit),
            price: Some(Decimal::from(150)),
        };
        let text = overlay.proposed_marker(proposed).unwrap().text;
        let labels = Labels::prepare(&overlay);
        let old = &labels.positions[&(target.ticket, proposed.kind)].plain;
        let other = &labels.positions[&(target.ticket + 1, proposed.kind)].plain;
        for pending in [false, true, true, false] {
            overlay.proposed = pending.then_some(proposed);
            let output = screen.run(Vec::new(), |ui| {
                assert!(overlay.draw(ui, plot, &scale, true, 26.0).is_none());
            });
            assert_eq!(Screen::rect_of(&output, &text).is_some(), pending);
            assert_eq!(Screen::rect_of(&output, old).is_some(), !pending);
            assert!(Screen::rect_of(&output, other).is_some());
        }
    }

    #[test]
    fn removing_position_protection_keeps_a_gray_preview_until_refresh() {
        let position = position();
        let mut overlay = overlay(vec![position.clone()]);
        let proposed = ProposedLevel {
            scope: overlay.scope,
            target: LevelTarget::position(&position),
            kind: Some(Protection::TakeProfit),
            price: None,
        };
        overlay.proposed = Some(proposed);
        let label = Labels::prepare(&overlay).positions[&(position.ticket, proposed.kind)]
            .plain
            .clone();
        let plot = Rect::from_min_max(egui::pos2(25.0, 35.0), egui::pos2(560.0, 380.0));
        let scale = PriceScale::linear(70.0, 175.0, plot.top(), plot.height());
        let mut screen = Screen::new(egui::vec2(620.0, 420.0));
        let frame = screen.run(Vec::new(), |ui| {
            assert!(overlay.draw(ui, plot, &scale, true, 26.0).is_none());
        });
        assert!(Screen::rect_of(&frame, &label).is_some());
    }

    #[test]
    fn metatrader_pending_entry_preview_replaces_the_old_label_in_gray() {
        let mut overlay = overlay(Vec::new());
        let order = working_order();
        overlay.orders.push(order.clone());
        let proposed = ProposedLevel {
            scope: overlay.scope,
            target: LevelTarget::Limit(order.ticket),
            kind: None,
            price: Some(Decimal::from(105)),
        };
        overlay.proposed = Some(proposed);
        let marker = overlay.proposed_marker(proposed).unwrap();
        assert_eq!(marker.tag, "Buy Limit");
        assert_eq!(marker.text, "0.01 · 105");
        assert_eq!(marker.tint, theme::text_secondary());

        let plot = Rect::from_min_max(egui::pos2(25.0, 35.0), egui::pos2(560.0, 380.0));
        let scale = PriceScale::linear(70.0, 175.0, plot.top(), plot.height());
        let mut screen = Screen::new(egui::vec2(620.0, 420.0));
        let frame = screen.run(Vec::new(), |ui| {
            assert!(overlay.draw(ui, plot, &scale, true, 26.0).is_none());
        });
        assert!(Screen::rect_of(&frame, &marker.text).is_some());
        assert!(Screen::rect_of(&frame, "0.01 · 110").is_none());
    }

    #[test]
    fn metatrader_pending_price_preview_replaces_the_confirmed_price() {
        let mut overlay = overlay(Vec::new());
        let mut order = working_order();
        order.draft.sl = Some(Decimal::from(95));
        overlay.orders.push(order.clone());
        let proposed = ProposedLevel {
            scope: overlay.scope,
            target: LevelTarget::Limit(order.ticket),
            kind: Some(Protection::StopLoss),
            price: Some(Decimal::from(90)),
        };
        let plot = Rect::from_min_max(egui::pos2(25.0, 35.0), egui::pos2(560.0, 380.0));
        let scale = PriceScale::linear(70.0, 175.0, plot.top(), plot.height());
        let mut screen = Screen::new(egui::vec2(620.0, 420.0));
        let before = screen.run(Vec::new(), |ui| {
            assert!(overlay.draw(ui, plot, &scale, true, 26.0).is_none());
        });
        assert!(Screen::rect_of(&before, "95").is_some());
        overlay.proposed = Some(proposed);
        let text = overlay.proposed_marker(proposed).unwrap().text;
        let pending = screen.run(Vec::new(), |ui| {
            assert!(overlay.draw(ui, plot, &scale, true, 26.0).is_none());
        });
        assert!(Screen::rect_of(&pending, &text).is_some());
        assert!(Screen::rect_of(&pending, "95").is_none());
    }

    #[test]
    fn metatrader_pending_removal_previews_stay_gray_until_the_order_refreshes() {
        for (kind, stop_loss) in [
            (None, None),
            (Some(Protection::StopLoss), Some(Decimal::from(95))),
        ] {
            let mut overlay = overlay(Vec::new());
            let mut order = working_order();
            order.draft.sl = stop_loss;
            overlay.orders.push(order.clone());
            let proposed = ProposedLevel {
                scope: overlay.scope,
                target: LevelTarget::Limit(order.ticket),
                kind,
                price: None,
            };
            let marker = overlay.proposed_marker(proposed).unwrap();
            assert_eq!(marker.tint, theme::text_secondary());
            let labels = Labels::prepare(&overlay);
            let text = &labels.orders[&(order.ticket, kind)];

            let plot = Rect::from_min_max(egui::pos2(25.0, 35.0), egui::pos2(560.0, 380.0));
            let scale = PriceScale::linear(70.0, 175.0, plot.top(), plot.height());
            let mut screen = Screen::new(egui::vec2(620.0, 420.0));
            let before = screen.run(Vec::new(), |ui| {
                assert!(overlay.draw(ui, plot, &scale, true, 26.0).is_none());
            });
            assert!(Screen::rect_of(&before, text).is_some());
            overlay.proposed = Some(proposed);
            let pending = screen.run(Vec::new(), |ui| {
                assert!(overlay.draw(ui, plot, &scale, true, 26.0).is_none());
            });
            assert!(Screen::rect_of(&pending, text).is_some());
        }
    }

    #[test]
    fn metatrader_marker_index_keeps_visible_tickets_in_price_order() {
        let mut active = position();
        active.entry = Decimal::from(110);
        active.sl = Some(Decimal::from(95));
        let mut overlay = overlay(vec![active]);
        overlay.orders.push(working_order());
        let mut offscreen = working_order();
        offscreen.ticket += 1;
        offscreen.draft.price = Decimal::from(150);
        overlay.orders.push(offscreen);

        let labels = Labels::prepare(&overlay);
        let plot = Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(500.0, 320.0));
        let mut scale = PriceScale::linear(95.0, 130.0, plot.top(), plot.height());
        let tickets = |scale: &PriceScale| {
            labels
                .visible_rows(plot, scale)
                .iter()
                .map(|row| row.ticket)
                .collect::<Vec<_>>()
        };
        assert_eq!(tickets(&scale), [101, 200, 101]);
        scale.inverted = true;
        assert_eq!(tickets(&scale), [101, 101, 200]);
    }

    #[test]
    fn metatrader_pending_drag_replaces_only_the_selected_label_and_keeps_its_ticket() {
        let mut overlay = overlay(Vec::new());
        let order = working_order();
        overlay.orders.push(order.clone());
        let mut other = order.clone();
        other.ticket += 1;
        other.draft.price = Decimal::from(130);
        overlay.orders.push(other);
        let plot = Rect::from_min_max(egui::pos2(25.0, 35.0), egui::pos2(560.0, 380.0));
        let scale = PriceScale::linear(70.0, 175.0, plot.top(), plot.height());
        let gutter = 26.0;
        let room = Rect::from_min_max(plot.min, egui::pos2(plot.right() - gutter, plot.bottom()));
        for (cancel, move_entry) in [(true, false), (false, true), (false, false)] {
            let mut screen = Screen::new(egui::vec2(620.0, 420.0));
            let mut hit = Pos2::ZERO;
            screen.run(Vec::new(), |ui| {
                let mut label = pill(order.draft.kind.label(), "0.01 · 110".into(), theme::up());
                label.close_label = tr!("Cancel order").to_owned();
                let (rect, close) = paint_marker_label(ui, room, scale.y(110.0), &label);
                hit = if cancel {
                    close.unwrap().center()
                } else {
                    rect.left_center() + egui::vec2(10.0, 0.0)
                };
                overlay.draw(ui, plot, &scale, true, gutter);
            });
            let end = if move_entry {
                egui::pos2(hit.x, scale.y(101.0))
            } else {
                hit
            };
            let click = |pos, pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            let mut changes = Vec::new();
            for (frame, events) in [
                vec![egui::Event::PointerMoved(hit), click(hit, true)],
                vec![egui::Event::PointerMoved(end)],
                vec![click(end, false)],
            ]
            .into_iter()
            .enumerate()
            {
                let output = screen.run(events, |ui| {
                    changes.extend(overlay.draw(ui, plot, &scale, true, gutter))
                });
                let preview_visible = move_entry && frame > 0;
                assert_eq!(
                    Screen::rect_of(&output, "0.01 · 101").is_some(),
                    preview_visible
                );
                assert_eq!(
                    Screen::rect_of(&output, "0.01 · 110").is_some(),
                    !preview_visible
                );
                assert!(Screen::rect_of(&output, "0.01 · 130").is_some());
            }
            let expected = if cancel {
                BrokerOverlayAction::MetaTraderPending {
                    scope: overlay.scope,
                    action: PendingAction::Cancel(order.clone()),
                }
            } else if move_entry {
                overlay.amend(&order, PendingAmendment::Entry(Decimal::from(101)))
            } else {
                BrokerOverlayAction::MetaTraderPendingEdit {
                    scope: overlay.scope,
                    order: order.clone(),
                }
            };
            assert_eq!(changes, [expected]);
        }
    }

    #[test]
    fn metatrader_limit_protections_drag_from_the_handle_or_installed_level() {
        use crate::model::metatrader::PendingKind;

        let plot = Rect::from_min_max(egui::pos2(25.0, 35.0), egui::pos2(560.0, 380.0));
        let scale = PriceScale::linear(70.0, 175.0, plot.top(), plot.height());
        for pending_kind in [PendingKind::BuyLimit, PendingKind::SellLimit] {
            for kind in [Protection::StopLoss, Protection::TakeProfit] {
                let below =
                    (pending_kind == PendingKind::BuyLimit) == (kind == Protection::StopLoss);
                let (original, requested) = if below { (95, 90) } else { (125, 130) };
                for (installed, outside) in [(false, false), (true, false), (true, true)] {
                    let mut order = working_order();
                    order.draft.kind = pending_kind;
                    if installed {
                        match kind {
                            Protection::StopLoss => order.draft.sl = Some(Decimal::from(original)),
                            Protection::TakeProfit => {
                                order.draft.tp = Some(Decimal::from(original))
                            }
                        }
                    }
                    let mut active = position();
                    active.sl = Some(Decimal::from(80));
                    let mut overlay = overlay(vec![active]);
                    overlay.orders.push(order.clone());
                    let mut screen = Screen::new(egui::vec2(620.0, 420.0));
                    let frame = screen.run(Vec::new(), |ui| {
                        assert_eq!(overlay.draw(ui, plot, &scale, true, 26.0), None);
                    });
                    let tag = if installed {
                        limit_tag(kind)
                    } else {
                        level_tag(kind, false)
                    };
                    let preview_tag = limit_tag(kind);
                    let start = Screen::rect_of(&frame, tag).unwrap().center();
                    let end = egui::pos2(start.x, scale.y(f64::from(requested)));
                    let release = if outside {
                        egui::pos2(plot.right() + 10.0, end.y)
                    } else {
                        end
                    };
                    let click = |pos, pressed| egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    };
                    screen.run(
                        vec![egui::Event::PointerMoved(start), click(start, true)],
                        |ui| {
                            assert_eq!(overlay.draw(ui, plot, &scale, true, 26.0), None);
                        },
                    );
                    screen.run(vec![egui::Event::PointerMoved(end)], |ui| {
                        assert_eq!(overlay.draw(ui, plot, &scale, true, 26.0), None);
                        let preview = ui
                            .ctx()
                            .data(|data| {
                                data.get_temp::<DragPreview>(overlay.scope.with("drag-preview"))
                            })
                            .unwrap();
                        assert_eq!(preview.label.text, format!("{requested} · 20 pt"));
                    });
                    let released = screen.run(
                        vec![egui::Event::PointerMoved(release), click(release, false)],
                        |ui| {
                            assert_eq!(
                                overlay.draw(ui, plot, &scale, true, 26.0),
                                (!outside).then(|| overlay.amend(
                                    &order,
                                    PendingAmendment::Level(kind, Some(Decimal::from(requested)))
                                ))
                            );
                        },
                    );
                    if !outside {
                        assert!(Screen::rect_of(&released, preview_tag).is_some());
                        assert!(
                            Screen::rect_of(&released, &format!("{requested} · 20 pt")).is_some()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn metatrader_cross_uses_the_selected_label_and_respects_stale_positions() {
        let mut position = position();
        position.sl = Some(Decimal::from(96));
        let plot = Rect::from_min_max(egui::pos2(25.0, 35.0), egui::pos2(560.0, 380.0));
        let scale = PriceScale::linear(70.0, 175.0, plot.top(), plot.height());
        for kind in [
            None,
            Some(Protection::StopLoss),
            Some(Protection::TakeProfit),
        ] {
            for fresh in [true, false] {
                let mut screen = Screen::new(egui::vec2(620.0, 420.0));
                let mut overlay = overlay(vec![position.clone()]);
                overlay.fresh = fresh;
                let y = scale.y(match kind {
                    None => 120.0,
                    Some(Protection::StopLoss) => 96.0,
                    Some(Protection::TakeProfit) => 140.0,
                });
                let mut hit = egui::Pos2::ZERO;
                screen.run(Vec::new(), |ui| {
                    let mut label = pill("LIVE", String::new(), theme::up());
                    label.close_label = tr!("Close position").to_owned();
                    hit = paint_marker_label(ui, plot, y, &label).1.unwrap().center();
                    overlay.draw(ui, plot, &scale, true, 0.0);
                });
                let mut events = Vec::new();
                for pressed in [true, false] {
                    screen.run(
                        vec![
                            egui::Event::PointerMoved(hit),
                            egui::Event::PointerButton {
                                pos: hit,
                                pressed,
                                button: egui::PointerButton::Primary,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        |ui| events.extend(overlay.draw(ui, plot, &scale, true, 0.0)),
                    );
                }
                if fresh {
                    assert_eq!(events.len(), 1);
                    assert_eq!(
                        events[0],
                        BrokerOverlayAction::Protection(Action {
                            scope: overlay.scope,
                            position: position.clone(),
                            operation: kind.map_or(PositionAction::Close, |kind| {
                                PositionAction::Protection { kind, price: None }
                            }),
                        })
                    );
                } else {
                    assert!(events.is_empty());
                }
            }
        }
    }

    #[test]
    fn metatrader_drag_shows_points_and_reward_to_risk_for_the_ticket() {
        let mut overlay = overlay(vec![]);
        overlay.prices = PriceSpec::from(&TerminalMarket {
            digits: 4,
            tick_size: Some(0.0005),
            point: Some(0.0001),
            ..TerminalMarket::default()
        });
        let mut position = position();
        position.entry = Decimal::new(10030, 2);
        let sl = Protection::StopLoss;
        let tp = Protection::TakeProfit;
        let low = Decimal::new(10020, 2);
        let high = Decimal::new(10045, 2);
        for (side, stop, target, stop_text, target_text, ratio) in [
            (
                Side::Buy,
                low,
                high,
                "100.2000 · 1,000 pt",
                "100.4500 · 1,500 pt",
                "1.50",
            ),
            (
                Side::Sell,
                high,
                low,
                "100.4500 · 1,500 pt",
                "100.2000 · 1,000 pt",
                "0.67",
            ),
        ] {
            position.side = side;
            position.sl = None;
            position.tp = None;
            assert_eq!(overlay.protection_preview(&position, sl, stop), stop_text);
            assert_eq!(
                overlay.protection_preview(&position, tp, target),
                target_text
            );

            position.sl = Some(stop);
            position.tp = Some(target);
            assert_eq!(
                overlay.protection_preview(&position, tp, target),
                format!("{target_text} · R:R 1:{ratio}")
            );
            assert_eq!(
                overlay.protection_preview(&position, sl, stop),
                format!("{stop_text} · R:R 1:{ratio}")
            );
            assert_eq!(
                overlay.protection_preview(&position, sl, position.entry),
                "100.3000 · 0 pt"
            );
            assert_eq!(
                overlay.protection_preview(&position, sl, target),
                target_text
            );
            assert_eq!(overlay.protection_preview(&position, tp, stop), stop_text);
        }
        overlay.prices.point = None;
        assert_eq!(
            overlay.protection_preview(&position, sl, Decimal::new(1003005, 4)),
            "100.3005"
        );
        assert_eq!(overlay.prices.format(Decimal::new(10035, 2)), "100.3500");
    }

    #[test]
    fn metatrader_protection_drag_requires_an_in_plot_drop_and_escape_cancels() {
        let position = position();
        let overlay = overlay(vec![]);
        let plot = Rect::from_min_max(egui::pos2(20.0, 30.0), egui::pos2(500.0, 350.0));
        let scale = PriceScale::linear(0.0, 200.0, plot.top(), plot.height());
        let handle = Rect::from_center_size(egui::pos2(400.0, 100.0), egui::vec2(40.0, 20.0));
        let start = handle.center();
        let inside = egui::pos2(start.x, scale.y(110.0));
        let mut changed = position.clone();
        changed.sl = Some(Decimal::from(105));
        for (end, escape, on_release) in [
            (inside, false, &position),
            (inside, false, &changed),
            (inside, true, &position),
            (egui::pos2(530.0, inside.y), false, &position),
        ] {
            let mut screen = Screen::new(egui::vec2(620.0, 420.0));
            let mut drops = Vec::new();
            let mut frame = |events, position: &Position| {
                let mut preview = None;
                let preview_id = overlay.scope.with("drag-preview");
                screen.run(events, |ui| {
                    ui.ctx()
                        .data_mut(|data| data.remove::<DragPreview>(preview_id));
                    drops.extend(overlay.drag(
                        ui,
                        ChartPrices {
                            plot,
                            scale: &scale,
                        },
                        handle,
                        position,
                        Protection::StopLoss,
                        "Stop loss",
                    ));
                    preview = ui.ctx().data(|data| {
                        data.get_temp::<DragPreview>(preview_id)
                            .map(|preview| preview.label.text)
                    });
                });
                preview
            };
            let click = |pos, pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            frame(Vec::new(), &position);
            frame(
                vec![egui::Event::PointerMoved(start), click(start, true)],
                &position,
            );
            assert_eq!(
                frame(vec![egui::Event::PointerMoved(inside)], &position).as_deref(),
                Some("110 · 10 pt · R:R 1:2.00")
            );
            let updated = egui::pos2(start.x, scale.y(115.0));
            assert_eq!(
                frame(vec![egui::Event::PointerMoved(updated)], &position).as_deref(),
                Some("115 · 5 pt · R:R 1:4.00")
            );
            if escape {
                let preview = frame(
                    vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    &position,
                );
                assert_eq!(preview, None);
            }
            let preview = frame(
                vec![egui::Event::PointerMoved(end), click(end, false)],
                on_release,
            );
            assert_eq!(preview, None);
            if end == inside && !escape && on_release == &position {
                let [BrokerOverlayAction::Protection(proposal)] = drops.as_slice() else {
                    panic!("expected one protection proposal, got {drops:?}");
                };
                assert_eq!(
                    proposal.operation,
                    PositionAction::Protection {
                        kind: Protection::StopLoss,
                        price: Some(Decimal::from(110)),
                    }
                );
                assert_eq!(proposal.position.ticket, position.ticket);
            } else {
                assert!(
                    drops.is_empty(),
                    "release at {end:?}, Escape {escape}: {drops:?}"
                );
            }
        }
    }

    #[test]
    #[ignore = "writes a picture for manual review"]
    fn gallery_of_metatrader_position_protection() {
        let _restore = theme::RestoreDefaultTheme;
        let first = Position {
            sl: Some(Decimal::from(100)),
            ..position()
        };
        let other = Position {
            ticket: 102,
            identifier: 11,
            sl: Some(Decimal::from(95)),
            tp: None,
            ..first.clone()
        };
        let mut overlay = overlay(vec![first, other]);
        overlay.prices = PriceSpec::from(&TerminalMarket {
            digits: 4,
            tick_size: Some(1.0),
            point: Some(0.1),
            ..TerminalMarket::default()
        });
        let mut order = working_order();
        order.draft.sl = Some(Decimal::from(84));
        order.draft.tp = Some(Decimal::from(162));
        overlay.orders.push(order);
        overlay.profits.insert(
            101,
            PositionProfit {
                floating: Some(Decimal::new(-123456, 2)),
                tp: Some(Decimal::new(876543, 2)),
                sl: None,
            },
        );
        overlay.profits.insert(
            102,
            PositionProfit {
                floating: Some(Decimal::ZERO),
                tp: None,
                sl: Some(Decimal::new(-345678, 2)),
            },
        );
        let mut screen = Screen::new(egui::vec2(620.0, 420.0));
        let plot = Rect::from_min_max(egui::pos2(24.0, 45.0), egui::pos2(565.0, 390.0));
        let scale = PriceScale::linear(70.0, 175.0, plot.top(), plot.height());
        let output = screen.run(Vec::new(), |ui| {
            assert_eq!(overlay.draw(ui, plot, &scale, true, 26.0), None);
        });
        screen.save("metatrader-position-protection", output);
        let start = egui::pos2(plot.right() - 65.0, scale.y(140.0));
        let end = egui::pos2(start.x, scale.y(152.0));
        let click = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        screen.run(
            vec![egui::Event::PointerMoved(start), click(start, true)],
            |ui| {
                overlay.draw(ui, plot, &scale, true, 26.0);
            },
        );
        let output = screen.run(vec![egui::Event::PointerMoved(end)], |ui| {
            assert_eq!(overlay.draw(ui, plot, &scale, true, 26.0), None);
            assert!(
                ui.ctx()
                    .data(|data| data.get_temp::<DragPreview>(overlay.scope.with("drag-preview")))
                    .is_some_and(|preview| preview.entry_y == Some(scale.y(120.0))
                        && preview.label.text == "152.0000 · 320 pt · R:R 1:1.60")
            );
        });
        screen.save("metatrader-position-drag", output);
        theme::apply(&screen.ctx, theme::AppTheme::Light);
        let output = screen.run(Vec::new(), |ui| {
            overlay.draw(ui, plot, &scale, true, 26.0);
        });
        screen.save("metatrader-position-drag-light", output);
        screen.run(vec![click(end, false)], |ui| {
            assert!(overlay.draw(ui, plot, &scale, true, 26.0).is_some());
            assert!(
                ui.ctx()
                    .data(|data| data.get_temp::<DragPreview>(overlay.scope.with("drag-preview")))
                    .is_none()
            );
        });
    }
}
