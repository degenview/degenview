//! Take profit and stop loss as lines on a chart: of the order being typed, of an order waiting to
//! fill and of a position that has none yet. An exit that is not set is a small TP or SL handle at
//! the order's pill; dragging it away sets it. While an exit is set or dragged, the way from the
//! entry to it is shaded and its pill says what it would make or lose.

use super::chart_trading::{
    Drag, MarkerResult, PaperOverlayAction, PaperOverlayInput, Pill, marker, paint_resting_marker,
};
use super::tables::pnl_color;
use crate::i18n::tr;
use crate::model::paper::exits::unprotected;
use crate::model::paper::format::{self as fmt, pnl_tone};
use crate::model::paper::ticket::rounded_to_tick;
use crate::model::paper::{
    PaperCurrency, PaperInstrument, PaperOrder, PaperOrderRole, PaperOrderSide, PaperPosition,
};
use crate::ui::accessibility;
use crate::ui::chart::card::PriceScale;
use crate::ui::theme;
use eframe::egui::{self, Color32, FontId, Id, Rect, Sense, Ui, Vec2, pos2, vec2};

const ROLES: [PaperOrderRole; 2] = [PaperOrderRole::TakeProfit, PaperOrderRole::StopLoss];
const HANDLE_HEIGHT: f32 = 16.0;
const HANDLE_GAP: f32 = 4.0;

// MARK: The order being typed

/// The order on the order sheet, as the chart draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftOverlay {
    pub is_buy: bool,
    pub entry: f64,
    /// The entry is a price the order names (a limit, a stop), not the market's.
    pub movable: bool,
    /// `0.088 @ Market`.
    pub text: String,
    pub levels: Vec<DraftLevel>,
    /// The level whose missing exits have handles: the one open on the sheet.
    pub open_level: usize,
    pub tick: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DraftLevel {
    pub take_profit: Option<DraftExit>,
    pub stop_loss: Option<DraftExit>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DraftExit {
    pub price: f64,
    /// How much it closes.
    pub size: String,
    /// `+$89.26`, once the order has a size.
    pub amount: Option<String>,
}

/// What was done to the order being typed.
#[derive(Clone, Debug, PartialEq)]
pub enum DraftAction {
    /// The order's own price was dragged here.
    Entry(f64),
    /// An exit was dragged here, or, with no price, taken off.
    Exit {
        level: usize,
        role: PaperOrderRole,
        price: Option<f64>,
    },
    /// A handle was clicked: the exit starts where the sheet puts it.
    AddExit { level: usize, role: PaperOrderRole },
}

impl DraftLevel {
    fn exit(&self, role: PaperOrderRole) -> Option<&DraftExit> {
        match role {
            PaperOrderRole::Entry => None,
            PaperOrderRole::TakeProfit => self.take_profit.as_ref(),
            PaperOrderRole::StopLoss => self.stop_loss.as_ref(),
        }
    }
}

/// Whether an exit of an order bought (or sold) lies at higher prices than its entry.
fn is_higher(is_buy: bool, role: PaperOrderRole) -> bool {
    is_buy == (role == PaperOrderRole::TakeProfit)
}

/// `price`, kept on the exit's own side of `entry` and a visible step away from it.
fn kept_beyond(entry: f64, price: f64, higher: bool, tick: f64) -> f64 {
    let least = tick.max(entry.abs() * 1e-4);
    if higher {
        price.max(entry + least)
    } else {
        price.min(entry - least)
    }
}

fn role_tint(role: PaperOrderRole) -> Color32 {
    if role == PaperOrderRole::TakeProfit {
        theme::up()
    } else {
        theme::down()
    }
}

/// Shades the way from the entry to an exit.
pub(super) fn paint_zone(
    painter: &egui::Painter,
    plot: Rect,
    from: f32,
    to: f32,
    role: PaperOrderRole,
) {
    let zone = Rect::from_x_y_ranges(plot.x_range(), from.min(to)..=from.max(to)).intersect(plot);
    if zone.is_positive() {
        painter.rect_filled(zone, 0.0, role_tint(role).gamma_multiply(0.09));
    }
}

/// The TP or SL tag at a pill: above it where the exit lies higher on the chart, below it where it
/// lies lower. It shares its id with the line it becomes, so a drag that begins on it goes on.
fn handle(
    ui: &mut Ui,
    plot: Rect,
    pill: Rect,
    above: bool,
    role: PaperOrderRole,
    id: Id,
) -> egui::Response {
    let painter = ui.painter().with_clip_rect(plot);
    let tint = role_tint(role);
    let galley = painter.layout_no_wrap(
        role.badge_text().to_owned(),
        FontId::proportional(10.0),
        tint,
    );
    let rect = handle_rect(pill, above, galley.size().x);
    let hint = if role == PaperOrderRole::TakeProfit {
        tr!("Drag to set a take profit")
    } else {
        tr!("Drag to set a stop loss")
    };
    let response = ui.interact(rect, id.with("body"), Sense::click_and_drag());
    let response = accessibility::label(response, hint);
    painter.rect_filled(rect, 5.0, theme::chrome().gamma_multiply(0.94));
    let alpha = if response.hovered() { 0.34 } else { 0.18 };
    painter.rect_filled(rect, 5.0, tint.gamma_multiply(alpha));
    painter.rect_stroke(
        rect,
        5.0,
        egui::Stroke::new(1.0, tint.gamma_multiply(0.8)),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.center() - galley.size() / 2.0, galley, tint);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    response.on_hover_text(hint)
}

fn handle_rect(pill: Rect, above: bool, text_width: f32) -> Rect {
    let size = vec2(text_width + 12.0, HANDLE_HEIGHT);
    let y = if above {
        pill.top() - HANDLE_GAP - HANDLE_HEIGHT
    } else {
        pill.bottom() + HANDLE_GAP
    };
    Rect::from_min_size(pos2(pill.left(), y), size)
}

/// Where a press on `response` is being dragged to, or was let go.
fn drag_of(response: &egui::Response, plot: Rect) -> Drag {
    let y = response
        .interact_pointer_pos()
        .map(|at| at.y.clamp(plot.top(), plot.bottom().max(plot.top())));
    match y {
        Some(y) if response.dragged() => Drag::Moving(y),
        Some(y) if response.drag_stopped() => Drag::Dropped(y),
        _ => Drag::None,
    }
}

// MARK: Drags

/// Where the line under `id` is being dragged to. Escape lets go of it: it goes back and nothing is
/// sent.
pub(super) fn held_y(ui: &Ui, id: Id) -> Option<f32> {
    let key = id.with("y");
    let y = ui.ctx().data(|data| data.get_temp::<f32>(key))?;
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        crate::ui::kit::focus::take_escape(ui.ctx());
        ui.ctx().data_mut(|data| {
            data.remove::<f32>(key);
            data.insert_temp(id.with("let-go"), true);
        });
        return None;
    }
    Some(y)
}

/// Keeps a drag of the line under `id` going, and says where it was dropped. egui ends a drag on
/// Escape without a drop, so what is kept of one goes as soon as none is running.
pub(super) fn keep_drag(ui: &Ui, id: Id, drag: &Drag) -> Option<f32> {
    let (key, let_go) = (id.with("y"), id.with("let-go"));
    ui.ctx().data_mut(|data| match drag {
        Drag::None => {
            data.remove::<f32>(key);
            data.remove::<bool>(let_go);
            None
        }
        Drag::Moving(y) => {
            if !data.get_temp::<bool>(let_go).unwrap_or(false) {
                data.insert_temp(key, *y);
            }
            None
        }
        Drag::Dropped(y) => {
            data.remove::<f32>(key);
            let was_let_go = data.get_temp::<bool>(let_go).unwrap_or(false);
            data.remove::<bool>(let_go);
            (!was_let_go).then_some(*y)
        }
    })
}

/// Follows a drag that changes the draft as it moves. `price` is what stands now: where Escape puts
/// it back is what stood when the drag began.
fn draft_drag(ui: &Ui, id: Id, drag: &Drag, price: Option<f64>) -> Option<Moved> {
    let (start, let_go) = (id.with("start"), id.with("let-go"));
    let began = ui.ctx().data(|data| data.get_temp::<Option<f64>>(start));
    if let Some(before) = began
        && ui.input(|input| input.key_pressed(egui::Key::Escape))
    {
        crate::ui::kit::focus::take_escape(ui.ctx());
        ui.ctx().data_mut(|data| {
            data.remove::<Option<f64>>(start);
            data.insert_temp(let_go, true);
        });
        return Some(Moved::Back(before));
    }
    ui.ctx().data_mut(|data| {
        let was_let_go = data.get_temp::<bool>(let_go).unwrap_or(false);
        let y = match drag {
            Drag::None => {
                data.remove::<Option<f64>>(start);
                data.remove::<bool>(let_go);
                return None;
            }
            Drag::Moving(y) => {
                if began.is_none() && !was_let_go {
                    data.insert_temp(start, price);
                }
                y
            }
            Drag::Dropped(y) => {
                data.remove::<Option<f64>>(start);
                data.remove::<bool>(let_go);
                y
            }
        };
        (!was_let_go).then_some(Moved::To(*y))
    })
}

enum Moved {
    To(f32),
    Back(Option<f64>),
}

/// The ways from the draft's entry to its exits, shaded: under every marker.
pub(super) fn paint_draft_zones(
    painter: &egui::Painter,
    plot: Rect,
    scale: &PriceScale,
    draft: &DraftOverlay,
) {
    let painter = painter.with_clip_rect(plot);
    let entry_y = scale.y(draft.entry);
    for role in ROLES {
        // Levels overlap: the way to the farthest is shaded once.
        let farthest = draft
            .levels
            .iter()
            .filter_map(|level| level.exit(role))
            .map(|exit| scale.y(exit.price))
            .max_by(|a, b| (a - entry_y).abs().total_cmp(&(b - entry_y).abs()));
        if let Some(y) = farthest {
            paint_zone(&painter, plot, entry_y, y, role);
        }
    }
}

/// Draws the order being typed and its exits, and returns what the user did to them and where the
/// order's pill is.
pub(super) fn show_draft(
    ui: &mut Ui,
    plot: Rect,
    scale: &PriceScale,
    draft: &DraftOverlay,
) -> (Vec<DraftAction>, Rect) {
    let mut actions = Vec::new();
    let entry_y = scale.y(draft.entry);

    let id = Id::unique("paper-draft");
    let (side, tint) = if draft.is_buy {
        (PaperOrderSide::Buy, theme::up())
    } else {
        (PaperOrderSide::Sell, theme::down())
    };
    let pill = Pill {
        tag: side.badge_text().to_owned(),
        tint,
        text: draft.text.clone(),
        pnl: None,
        close_label: String::new(),
    };
    let result = marker(ui, plot, entry_y, &pill, id, draft.movable);
    match draft_drag(ui, id, &result.drag, Some(draft.entry)) {
        Some(Moved::To(y)) if scale.price(y) > 0.0 => {
            actions.push(DraftAction::Entry(scale.price(y)));
        }
        Some(Moved::Back(Some(price))) => actions.push(DraftAction::Entry(price)),
        _ => {}
    }

    for (level, exits) in draft.levels.iter().enumerate() {
        for role in ROLES {
            let id = Id::unique(("paper-draft-exit", level, role));
            let Some(exit) = exits.exit(role) else {
                continue;
            };
            let pill = Pill {
                tag: role.badge_text().to_owned(),
                tint: role_tint(role),
                text: exit.size.clone(),
                pnl: exit.amount.clone().map(|text| (text, role_tint(role))),
                close_label: remove_label(role).to_owned(),
            };
            let line = marker(ui, plot, scale.y(exit.price), &pill, id, true);
            if line.closed {
                actions.push(DraftAction::Exit {
                    level,
                    role,
                    price: None,
                });
            } else {
                let set = (level, role, Some(exit.price));
                actions.extend(drag_draft_exit(ui, scale, draft, set, id, &line.drag));
            }
        }
    }
    (actions, result.rect)
}

/// The handles for the exits the open level of the draft does not have.
pub(super) fn show_draft_handles(
    ui: &mut Ui,
    plot: Rect,
    scale: &PriceScale,
    draft: &DraftOverlay,
    pill: Rect,
) -> Vec<DraftAction> {
    let mut actions = Vec::new();
    let level = draft.open_level;
    let Some(exits) = draft.levels.get(level) else {
        return actions;
    };
    for role in ROLES {
        if exits.exit(role).is_some() {
            continue;
        }
        let id = Id::unique(("paper-draft-exit", level, role));
        let above = is_higher(draft.is_buy, role) != scale.inverted;
        let response = handle(ui, plot, pill, above, role, id);
        if response.clicked() {
            actions.push(DraftAction::AddExit { level, role });
        } else {
            let drag = drag_of(&response, plot);
            let set = (level, role, None);
            actions.extend(drag_draft_exit(ui, scale, draft, set, id, &drag));
        }
    }
    actions
}

/// What a drag of the draft's exit under `id` sets it to; `price` is where it stands.
fn drag_draft_exit(
    ui: &Ui,
    scale: &PriceScale,
    draft: &DraftOverlay,
    (level, role, price): (usize, PaperOrderRole, Option<f64>),
    id: Id,
    drag: &Drag,
) -> Option<DraftAction> {
    let higher = is_higher(draft.is_buy, role);
    let price = match draft_drag(ui, id, drag, price)? {
        Moved::To(y) => Some(kept_beyond(draft.entry, scale.price(y), higher, draft.tick))
            .filter(|price| *price > 0.0),
        Moved::Back(price) => price,
    };
    Some(DraftAction::Exit { level, role, price })
}

fn remove_label(role: PaperOrderRole) -> &'static str {
    if role == PaperOrderRole::TakeProfit {
        tr!("Remove the take profit")
    } else {
        tr!("Remove the stop loss")
    }
}

// MARK: Placed orders and positions

/// An entry and how much of it: what an exit's profit or loss is worked out from.
struct Entry<'a> {
    price: f64,
    is_buy: bool,
    instrument: &'a PaperInstrument,
    currency: PaperCurrency,
}

impl Entry<'_> {
    fn amount(&self, price: f64, quantity: f64) -> (String, Color32) {
        let way = if self.is_buy { 1.0 } else { -1.0 };
        let made = (price - self.price) * way * quantity * self.instrument.contract_multiplier;
        (
            fmt::signed_money(made, self.currency),
            pnl_color(pnl_tone(made), theme::text_secondary()),
        )
    }

    fn pill(&self, role: PaperOrderRole, price: f64, quantity: f64, close_label: &str) -> Pill {
        Pill {
            tag: role.badge_text().to_owned(),
            tint: role_tint(role),
            text: format!(
                "{} @ {}",
                fmt::quantity(quantity, self.instrument),
                fmt::price(price, self.instrument)
            ),
            pnl: Some(self.amount(price, quantity)),
            close_label: close_label.to_owned(),
        }
    }

    /// The price an exit dropped at `y` is set to.
    fn landing(&self, scale: &PriceScale, y: f32, role: PaperOrderRole) -> Option<f64> {
        let tick = self.instrument.tick_size;
        let higher = is_higher(self.is_buy, role);
        let price = kept_beyond(self.price, scale.price(y), higher, tick);
        let price = rounded_to_tick(price, self.instrument);
        (price > 0.0 && price.is_finite()).then_some(price)
    }
}

/// What a working exit of an open position would make or lose, for its pill.
pub(super) fn exit_outcome(
    order: &PaperOrder,
    price: f64,
    positions: &[super::chart_trading::OverlayPosition],
    currency: PaperCurrency,
) -> Option<(f64, (String, Color32))> {
    if order.role == PaperOrderRole::Entry {
        return None;
    }
    let position = positions
        .iter()
        .map(|entry| entry.position)
        .find(|position| position.instrument.key == order.instrument.key)?;
    let entry = position_entry(position, currency);
    Some((entry.price, entry.amount(price, order.remaining_quantity())))
}

fn order_entry(order: &PaperOrder, currency: PaperCurrency) -> Option<Entry<'_>> {
    let price = order.expected_price()?;
    (order.role == PaperOrderRole::Entry).then_some(Entry {
        price,
        is_buy: order.side == PaperOrderSide::Buy,
        instrument: &order.instrument,
        currency,
    })
}

fn position_entry(position: &PaperPosition, currency: PaperCurrency) -> Entry<'_> {
    Entry {
        price: position.average_entry_price,
        is_buy: position.signed_quantity > 0.0,
        instrument: &position.instrument,
        currency,
    }
}

/// The exits an order that has not filled carries. They are drawn as its lines.
pub(super) fn show_order_exits(
    ui: &mut Ui,
    plot: Rect,
    scale: &PriceScale,
    order: &PaperOrder,
    input: &PaperOverlayInput,
) -> Vec<PaperOverlayAction> {
    let mut actions = Vec::new();
    let Some(entry) = order_entry(order, input.currency) else {
        return actions;
    };
    let set = |level, role, price| PaperOverlayAction::SetOrderExit {
        order_id: order.id,
        level,
        role,
        price,
    };
    for (index, level) in order.exits.iter().enumerate() {
        for role in ROLES {
            let Some(price) = level.price(role) else {
                continue;
            };
            let id = Id::unique(("paper-order-exit", order.id, index, role));
            let (result, dropped) = exit_line(
                ui,
                plot,
                scale,
                &entry,
                (role, price, level.quantity),
                remove_label(role),
                id,
            );
            if result.closed {
                actions.push(set(Some(index), role, None));
            } else if let Some(price) = dropped {
                actions.push(set(Some(index), role, Some(price)));
            }
        }
    }
    actions
}

/// The handles of an order that waits, for the exits it does not have.
pub(super) fn show_order_handles(
    ui: &mut Ui,
    plot: Rect,
    scale: &PriceScale,
    order: &PaperOrder,
    pill: Rect,
    input: &PaperOverlayInput,
) -> Vec<PaperOverlayAction> {
    let mut actions = Vec::new();
    let Some(entry) = order_entry(order, input.currency) else {
        return actions;
    };
    for role in ROLES {
        let without: f64 = if order.exits.is_empty() {
            order.original_quantity
        } else {
            let open = order
                .exits
                .iter()
                .filter(|level| level.price(role).is_none());
            open.map(|level| level.quantity).sum()
        };
        let id = Id::unique(("paper-order-exit", order.id, usize::MAX, role));
        if without > 0.0
            && let Some(price) = missing_exit(ui, plot, scale, &entry, (role, without), pill, id)
        {
            actions.push(PaperOverlayAction::SetOrderExit {
                order_id: order.id,
                level: None,
                role,
                price: Some(price),
            });
        }
    }
    actions
}

/// The handles of a position that is not (or not wholly) covered by an exit.
pub(super) fn show_position_handles(
    ui: &mut Ui,
    plot: Rect,
    scale: &PriceScale,
    position: &PaperPosition,
    pill: Rect,
    input: &PaperOverlayInput,
) -> Vec<PaperOverlayAction> {
    let entry = position_entry(position, input.currency);
    let increment = position.instrument.quantity_increment;
    let mut actions = Vec::new();
    for role in ROLES {
        let open = unprotected(position.quantity(), role, increment, input.orders.iter());
        let id = Id::unique((
            "paper-position-exit",
            position.account_id,
            &position.instrument.key,
            role,
        ));
        if open > 0.0
            && let Some(price) = missing_exit(ui, plot, scale, &entry, (role, open), pill, id)
        {
            actions.push(PaperOverlayAction::ProtectPosition {
                account_id: position.account_id,
                instrument_key: position.instrument.key.clone(),
                role,
                price,
            });
        }
    }
    actions
}

/// An exit's line, following a drag; says where it was dropped.
fn exit_line(
    ui: &mut Ui,
    plot: Rect,
    scale: &PriceScale,
    entry: &Entry,
    (role, price, quantity): (PaperOrderRole, f64, f64),
    close_label: &str,
    id: Id,
) -> (MarkerResult, Option<f64>) {
    let held = held_y(ui, id).and_then(|y| entry.landing(scale, y, role));
    let shown = held.unwrap_or(price);
    if held.is_some() {
        let painter = ui.painter().with_clip_rect(plot);
        paint_zone(&painter, plot, scale.y(entry.price), scale.y(shown), role);
    }
    let pill = entry.pill(role, shown, quantity, close_label);
    let result = marker(ui, plot, scale.y(shown), &pill, id, true);
    let dropped = keep_drag(ui, id, &result.drag).and_then(|y| entry.landing(scale, y, role));
    (result, dropped)
}

/// An exit that is not set: its handle while the pointer is at the pill, its line while it is
/// dragged. Says where it was dropped.
fn missing_exit(
    ui: &mut Ui,
    plot: Rect,
    scale: &PriceScale,
    entry: &Entry,
    (role, quantity): (PaperOrderRole, f64),
    pill: Rect,
    id: Id,
) -> Option<f64> {
    if let Some(price) = held_y(ui, id).and_then(|y| entry.landing(scale, y, role)) {
        return exit_line(ui, plot, scale, entry, (role, price, quantity), "", id).1;
    }
    let near = pill.expand2(Vec2::new(4.0, HANDLE_GAP + HANDLE_HEIGHT + 2.0));
    let drag = if ui.rect_contains_pointer(near.intersect(plot))
        || ui.ctx().is_being_dragged(id.with("body"))
    {
        let above = is_higher(entry.is_buy, role) != scale.inverted;
        drag_of(&handle(ui, plot, pill, above, role, id), plot)
    } else {
        Drag::None
    };
    keep_drag(ui, id, &drag).and_then(|y| entry.landing(scale, y, role))
}

/// The exits of an order that waits, at rest: what a snapshot shows.
pub(super) fn paint_order_exits(
    painter: &egui::Painter,
    plot: Rect,
    scale: &PriceScale,
    order: &PaperOrder,
    currency: PaperCurrency,
    text_color: Color32,
) {
    let Some(price) = order.expected_price() else {
        return;
    };
    let entry = Entry {
        price,
        is_buy: order.side == PaperOrderSide::Buy,
        instrument: &order.instrument,
        currency,
    };
    for level in &order.exits {
        for role in ROLES {
            if let Some(price) = level.price(role) {
                let pill = entry.pill(role, price, level.quantity, "");
                paint_resting_marker(painter, plot, scale.y(price), &pill, text_color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::chart_trading::{PaperCardState, PaperTouches};
    use super::*;
    use crate::model::paper::{PaperExitLevel, PaperOrderType};
    use crate::ui::render_tests::Screen;
    use degenview_market_core::DataSource;
    use egui::{Event, Modifiers, PointerButton};

    const SIZE: Vec2 = Vec2::new(800.0, 400.0);

    /// Price 0 to 200 over 400 points: 100 is at y = 200, and a point is half a price.
    fn scale() -> PriceScale {
        PriceScale::linear(0.0, 200.0, 0.0, 400.0)
    }

    fn draw(screen: &mut Screen, state: &PaperCardState, events: Vec<Event>) -> PaperTouches {
        let mut touches = PaperTouches::default();
        let _ = screen.run(events, |ui| {
            let plot = Rect::from_min_size(egui::Pos2::ZERO, SIZE);
            touches = state.show_markers(ui, plot, &scale());
        });
        touches
    }

    fn button(at: egui::Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn escape() -> Event {
        Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    /// Where the handle of `role` is: the id it shares with its line names it.
    fn handle_at(screen: &Screen, id: Id) -> egui::Pos2 {
        screen
            .ctx
            .read_response(id.with("body"))
            .expect("a handle at the pill")
            .rect
            .center()
    }

    fn instrument() -> PaperInstrument {
        let mut instrument = PaperInstrument::chart("BTCUSDT", "BTC/USDT", DataSource::Binance);
        instrument.tick_size = 0.5;
        instrument.quantity_increment = 0.1;
        instrument
    }

    fn position(signed_quantity: f64) -> PaperPosition {
        PaperPosition {
            account_id: 1,
            instrument: instrument(),
            signed_quantity,
            average_entry_price: 100.0,
            realized_gross_pnl: 0.0,
            commissions: 0.0,
            opened_at: 0,
            updated_at: 0,
        }
    }

    fn order(role: PaperOrderRole, exits: Vec<PaperExitLevel>) -> PaperOrder {
        PaperOrder {
            id: 9,
            account_id: 1,
            instrument: instrument(),
            side: PaperOrderSide::Buy,
            kind: PaperOrderType::Limit,
            original_quantity: 2.0,
            filled_quantity: 0.0,
            average_fill_price: None,
            limit_price: Some(100.0),
            stop_price: None,
            time_in_force: Default::default(),
            status: crate::model::paper::PaperOrderStatus::Working,
            role,
            parent_order_id: None,
            oco_group_id: None,
            exits,
            stop_triggered: false,
            reserved_margin: 0.0,
            rejection_reason: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn card() -> PaperCardState {
        PaperCardState {
            show_markers: true,
            shows_orders: true,
            ..PaperCardState::default()
        }
    }

    fn draft(is_buy: bool) -> DraftOverlay {
        DraftOverlay {
            is_buy,
            entry: 100.0,
            movable: true,
            text: "2 @ 100".to_owned(),
            levels: vec![DraftLevel::default()],
            open_level: 0,
            tick: 0.5,
        }
    }

    /// What the order sheet does with what the chart asks for.
    fn apply(draft: &mut DraftOverlay, actions: &[DraftAction]) {
        for action in actions {
            match action {
                DraftAction::Entry(price) => draft.entry = *price,
                DraftAction::Exit { level, role, price } => {
                    // The sheet puts it on the tick.
                    let exit = price.map(|price| DraftExit {
                        price: (price / draft.tick).round() * draft.tick,
                        size: "2".to_owned(),
                        amount: Some("+$1.00".to_owned()),
                    });
                    let level = &mut draft.levels[*level];
                    match role {
                        PaperOrderRole::TakeProfit => level.take_profit = exit,
                        _ => level.stop_loss = exit,
                    }
                }
                DraftAction::AddExit { .. } => {}
            }
        }
    }

    /// Drags from `from` through `through` with the sheet answering every frame, and lets go.
    fn drag_draft(
        screen: &mut Screen,
        state: &mut PaperCardState,
        from: egui::Pos2,
        through: &[f32],
        let_go_with_escape: bool,
    ) {
        let mut frames = vec![vec![Event::PointerMoved(from)], vec![button(from, true)]];
        let mut last = from;
        for y in through {
            last = pos2(from.x, *y);
            frames.push(vec![Event::PointerMoved(last)]);
        }
        if let_go_with_escape {
            frames.push(vec![escape()]);
            last.y += 7.0;
            frames.push(vec![Event::PointerMoved(last)]);
        }
        frames.push(vec![button(last, false)]);
        frames.push(vec![]);
        for events in frames {
            let touches = draw(screen, state, events);
            apply(state.draft.as_mut().unwrap(), &touches.draft);
        }
    }

    fn price_of(state: &PaperCardState, role: PaperOrderRole) -> Option<f64> {
        let draft = state.draft.as_ref().unwrap();
        draft.levels[0].exit(role).map(|exit| exit.price)
    }

    #[test]
    fn a_handle_dragged_off_the_draft_goes_on_as_its_line_and_stays_on_its_side() {
        let (take_profit, stop_loss) = (PaperOrderRole::TakeProfit, PaperOrderRole::StopLoss);
        for is_buy in [true, false] {
            let mut screen = Screen::new(SIZE);
            let mut state = card();
            state.draft = Some(draft(is_buy));
            draw(&mut screen, &state, vec![]);
            let id = Id::unique(("paper-draft-exit", 0_usize, take_profit));
            let from = handle_at(&screen, id);
            assert_eq!(from.y < 200.0, is_buy, "above a buy, below a sell");
            let to = if is_buy { 120.0 } else { 280.0 };
            drag_draft(
                &mut screen,
                &mut state,
                from,
                &[(from.y + to) / 2.0, to],
                false,
            );
            let expected = if is_buy { 140.0 } else { 60.0 };
            assert_eq!(price_of(&state, take_profit), Some(expected));

            // The stop, dragged across the entry, stops short of it.
            let id = Id::unique(("paper-draft-exit", 0_usize, stop_loss));
            let from = handle_at(&screen, id);
            drag_draft(
                &mut screen,
                &mut state,
                from,
                &[from.y + 20.0, 400.0 - from.y],
                false,
            );
            let stop = price_of(&state, stop_loss).expect("a stop");
            assert_eq!(stop < 100.0, is_buy, "{stop}");
        }
    }

    #[test]
    fn escape_puts_a_dragged_draft_exit_back() {
        let role = PaperOrderRole::TakeProfit;
        let id = Id::unique(("paper-draft-exit", 0_usize, role));
        let mut screen = Screen::new(SIZE);
        let mut state = card();
        state.draft = Some(draft(true));
        draw(&mut screen, &state, vec![]);
        let from = handle_at(&screen, id);
        drag_draft(&mut screen, &mut state, from, &[150.0, 120.0], true);
        assert_eq!(price_of(&state, role), None, "it was not set before");

        let from = handle_at(&screen, id);
        drag_draft(&mut screen, &mut state, from, &[150.0, 120.0], false);
        let from = handle_at(&screen, id);
        drag_draft(&mut screen, &mut state, from, &[90.0, 60.0], true);
        assert_eq!(price_of(&state, role), Some(140.0));
    }

    /// The actions of a drag on a card nothing answers, as placed orders are.
    fn drag_placed(state: &PaperCardState, id: Id, to: f32) -> Vec<PaperOverlayAction> {
        drag_on(&mut Screen::new(SIZE), state, id, to, false)
    }

    fn drag_on(
        screen: &mut Screen,
        state: &PaperCardState,
        id: Id,
        to: f32,
        escapes: bool,
    ) -> Vec<PaperOverlayAction> {
        // The handles show while the pointer is at the pill.
        let near = pos2(760.0, 200.0);
        for _ in 0..2 {
            draw(screen, state, vec![Event::PointerMoved(near)]);
        }
        let from = handle_at(screen, id);
        let at = pos2(from.x, to);
        let mut asked = Vec::new();
        for events in [
            vec![Event::PointerMoved(from)],
            vec![button(from, true)],
            vec![Event::PointerMoved(pos2(from.x, (from.y + to) / 2.0))],
            vec![Event::PointerMoved(at)],
            if escapes { vec![escape()] } else { vec![] },
            vec![button(at, false)],
            vec![],
        ] {
            asked.extend(draw(screen, state, events).actions);
        }
        asked
    }

    #[test]
    fn a_position_gets_the_exit_dragged_out_of_it_once_and_none_where_it_has_one() {
        let mut state = card();
        state.positions = vec![(position(-2.0), 0.0)];
        let role = PaperOrderRole::StopLoss;
        let key = state.positions[0].0.instrument.key.clone();
        let id = Id::unique(("paper-position-exit", 1_u64, &key, role));
        assert_eq!(
            drag_placed(&state, id, 120.0),
            [PaperOverlayAction::ProtectPosition {
                account_id: 1,
                instrument_key: key,
                role,
                price: 140.0
            }]
        );

        // Another order's pill right below the position's does not cover the handle.
        let mut other = order(PaperOrderRole::Entry, Vec::new());
        other.side = PaperOrderSide::Sell;
        other.limit_price = Some(112.0);
        state.orders = vec![other];
        assert_eq!(drag_placed(&state, id, 120.0).len(), 1);

        let mut stop = order(role, Vec::new());
        stop.kind = PaperOrderType::Stop;
        stop.stop_price = Some(140.0);
        state.orders = vec![stop];
        let mut screen = Screen::new(SIZE);
        for _ in 0..2 {
            draw(
                &mut screen,
                &state,
                vec![Event::PointerMoved(pos2(760.0, 200.0))],
            );
        }
        assert!(screen.ctx.read_response(id.with("body")).is_none());
    }

    #[test]
    fn a_waiting_orders_exits_move_and_a_missing_one_is_dragged_out() {
        let mut state = card();
        let exits = PaperExitLevel::whole(2.0, Some(140.0), None);
        state.orders = vec![order(PaperOrderRole::Entry, exits)];
        let set = |level, role, price| PaperOverlayAction::SetOrderExit {
            order_id: 9,
            level,
            role,
            price: Some(price),
        };
        let (take_profit, stop_loss) = (PaperOrderRole::TakeProfit, PaperOrderRole::StopLoss);
        let id = Id::unique(("paper-order-exit", 9_u64, 0_usize, take_profit));
        assert_eq!(
            drag_placed(&state, id, 80.0),
            [set(Some(0), take_profit, 160.0)]
        );
        // Escape sends nothing, and the next drag counts.
        let mut screen = Screen::new(SIZE);
        assert_eq!(drag_on(&mut screen, &state, id, 80.0, true), []);
        assert_eq!(drag_on(&mut screen, &state, id, 80.0, false).len(), 1);
        let id = Id::unique(("paper-order-exit", 9_u64, usize::MAX, stop_loss));
        assert_eq!(drag_placed(&state, id, 300.0), [set(None, stop_loss, 50.0)]);
    }

    #[test]
    #[ignore = "writes pictures"]
    fn gallery_of_chart_exits() {
        let _restore = theme::RestoreDefaultTheme;
        for light in [false, true] {
            let tag = if light { "light" } else { "dark" };
            for name in ["draft", "draft-set", "waiting", "position"] {
                let mut screen = Screen::new(SIZE);
                screen.ctx.set_theme(if light {
                    egui::ThemePreference::Light
                } else {
                    egui::ThemePreference::Dark
                });
                let mut state = card();
                match name {
                    "draft" => state.draft = Some(draft(true)),
                    "draft-set" => {
                        let mut draft = draft(true);
                        let exit = |price, amount: &str| {
                            Some(DraftExit {
                                price,
                                size: "2".to_owned(),
                                amount: Some(amount.to_owned()),
                            })
                        };
                        draft.levels[0] = DraftLevel {
                            take_profit: exit(140.0, "+$80.00"),
                            stop_loss: exit(70.0, "-$60.00"),
                        };
                        state.draft = Some(draft);
                    }
                    "waiting" => {
                        let level = |take_profit, stop_loss| PaperExitLevel {
                            quantity: 1.0,
                            take_profit: Some(take_profit),
                            stop_loss,
                        };
                        let exits = vec![level(140.0, Some(70.0)), level(165.0, None)];
                        state.orders = vec![order(PaperOrderRole::Entry, exits)];
                    }
                    _ => state.positions = vec![(position(2.0), 12.0)],
                }
                let plot = Rect::from_min_size(egui::Pos2::ZERO, SIZE);
                let mut output = None;
                for _ in 0..3 {
                    let pointer = vec![Event::PointerMoved(pos2(760.0, 205.0))];
                    output = Some(screen.run(pointer, |ui| {
                        theme::sync(ui.ctx());
                        ui.painter()
                            .rect_filled(plot, 0.0, crate::ui::kit::window());
                        let _ = state.show_markers(ui, plot, &scale());
                    }));
                }
                screen.save(&format!("chart-exits-{name}-{tag}"), output.unwrap());
            }
        }
    }
}
