//! The live trading panel: the account, its working orders, its history, its fills and balances,
//! and the actions on them (a new order, cancel, edit).
//!
//! It draws what the venue last said and nothing else: no order is added or removed because a
//! button was pressed. Asking to cancel marks an order "Cancel requested" until the broker
//! confirms; sending an order shows it as "Unconfirmed" until the broker lists it. It knows the
//! broker only through [`TradingBackend`] (what to read) and [`BrokerCommands`] (what to ask); every
//! request is a task polled on later frames, so the panel never waits on the network.
//!
//! The panel is shared by every window by construction: the venue's reads are the same in all of them.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use degenview_brokers::{Decimal, LookedUp, OrderId, Side};
use eframe::egui::{self, Color32, Id};

use crate::i18n::{tr, tr_c, tr_n};
use crate::model::broker::ticket::{self as rules};
use crate::trading::backend::TradingBackend;
use crate::trading::broker::commands::{
    Answer, BrokerCommands, CancelReport, HistoryChoice, look_up_report,
};
use crate::trading::draft::Submitted;
use crate::trading::edit::{
    EditEvent, EditForm, EditFrame, EditSession, EditVenue, EditView, ReviewLine, Step,
};
use crate::trading::model::{AccountStats, BackendState, FillRow, OrderRow, Page};
use crate::ui::broker::chart_trading::side_tag;
use crate::ui::icons::Icon;
use crate::ui::kit::table::{self as grid, Col, col};
use crate::ui::paper::tables::empty;
use crate::ui::trade::panel_header::{self, Chip, Header, HeaderEvent, PanelEvent, VenueBar};
use crate::ui::trade::tables::{self, OrderAction, badge_tone};
use crate::ui::trade::{notice, stats_strip};
use crate::ui::{
    broker::{
        badge,
        leverage_sheet::{self, LeverageSheet},
        position_sheet::{self, PositionSheet},
        positions::{self, PositionPress},
    },
    kit::{self, dialog, on_screen::TimeOnScreen, sheet, time_text::clock_time_seconds},
    theme,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrokerTab {
    /// Only at a venue that holds positions.
    Positions,
    Orders,
    History,
    Fills,
    Balances,
}

impl BrokerTab {
    fn title(self) -> &'static str {
        match self {
            Self::Positions => tr!("Positions"),
            Self::Orders => tr!("Orders"),
            Self::History => tr!("History"),
            Self::Fills => tr!("Fills"),
            Self::Balances => tr!("Balances"),
        }
    }

    fn icon(self) -> crate::ui::icons::Icon {
        use crate::ui::icons::Icon;
        match self {
            Self::Positions => Icon::ChartUptrend,
            Self::Orders => Icon::List,
            Self::History => Icon::Clock,
            Self::Fills => Icon::Exchange,
            Self::Balances => Icon::Banknote,
        }
    }
}

/// One list that is read from the broker a page at a time.
struct Paged<T> {
    items: Vec<T>,
    cursor: Option<String>,
    pending: Option<Answer<Page<T>>>,
    loaded: bool,
    error: Option<String>,
    /// What was read may no longer be what the broker has: the first page is read again.
    stale: bool,
    /// The page in flight is a re-read of the first one, and replaces the list when it arrives.
    refreshing: bool,
}

impl<T> Default for Paged<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            cursor: None,
            pending: None,
            loaded: false,
            error: None,
            stale: false,
            refreshing: false,
        }
    }
}

impl<T: Clone> Paged<T> {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Says what was read, or is being read, may be out of date. Nothing happens before the first
    /// read has been asked for: it will be current by itself.
    fn mark_stale(&mut self) {
        if self.loaded || self.pending.is_some() {
            self.stale = true;
        }
    }

    /// Whether the first page should be read again now: it is stale and no read is in flight. The
    /// list stays on screen until the new page replaces it, so a refresh never blanks the table.
    fn begin_refresh(&mut self) -> bool {
        if self.loaded && self.stale && self.pending.is_none() {
            self.stale = false;
            self.refreshing = true;
            true
        } else {
            false
        }
    }

    /// Takes a page that arrived.
    fn poll(&mut self) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        let Some(answer) = pending.poll().cloned() else {
            return;
        };
        self.pending = None;
        self.loaded = true;
        let refreshing = std::mem::take(&mut self.refreshing);
        match answer {
            Ok(page) => {
                if refreshing {
                    self.items.clear();
                }
                self.items.extend(page.items);
                self.cursor = page.next;
                self.error = None;
            }
            Err(error) => {
                // A failed re-read keeps what is on screen, and is tried again at the next change.
                self.error = Some(error);
            }
        }
    }
}

/// Something the panel has to say: what came of what was asked from it.
struct PanelNotice {
    /// The broker it is about.
    broker: String,
    text: String,
    error: bool,
    at: Instant,
    on_screen: TimeOnScreen,
    /// Only that something was asked: the answer takes its place.
    is_interim: bool,
}

/// How long the panel shows a message, and how long at least when another one comes.
const NOTICE_FOR: Duration = Duration::from_secs(12);
const NOTICE_AT_LEAST: Duration = Duration::from_secs(4);

impl PanelNotice {
    /// In words, where `shown_at` is the broker whose panel it stands in: another one is named, and
    /// outside a panel each is.
    fn words(&self, shown_at: Option<&str>) -> String {
        if self.broker.is_empty() || shown_at == Some(self.broker.as_str()) {
            self.text.clone()
        } else {
            format!("{}: {}", self.broker, self.text)
        }
    }

    fn is_read(&self) -> bool {
        self.on_screen.total() >= NOTICE_AT_LEAST
    }

    fn is_old(&self, now: Instant) -> bool {
        now.duration_since(self.at) >= NOTICE_FOR
    }
}

/// What a closed panel has to say.
#[derive(Debug, Eq, PartialEq)]
pub struct Told {
    pub text: String,
    pub error: bool,
    /// The answer is still to come.
    pub is_interim: bool,
}

enum Flight {
    Cancel(Answer<CancelReport>),
    LookUp(Answer<LookedUp>),
    /// An order on a position whose sheet is gone.
    Order(Answer<Submitted>),
}

struct CancelAsk {
    ids: Vec<String>,
    title: String,
    message: String,
}

/// An edit that is open: the whole life of the edit.
pub struct OpenEdit {
    session: EditSession,
}

/// What the panel is told by the window that draws it, besides the venue.
#[derive(Clone, Copy, Debug)]
pub struct PanelContext {
    /// Whether cancelling a single order asks first (the user's choice, Settings ▸ Brokers).
    pub confirm_single_cancel: bool,
}

pub struct BrokerPanelState {
    tab: BrokerTab,
    selected: BTreeSet<String>,
    history: Paged<OrderRow>,
    history_choice: HistoryChoice,
    /// The orders the History list was last judged against: see [`finished_orders_mark`].
    history_mark: Option<u64>,
    /// Whether the History tab was drawn last frame, so opening it reads it again.
    history_shown: bool,
    fills_more: Paged<FillRow>,
    /// The venue and account the paged lists were read from.
    listed_for: Option<(String, String)>,
    /// The kind of venue `tab` was chosen at: another kind opens on its own first tab.
    tab_venue_holds_positions: bool,
    edit: Option<OpenEdit>,
    cancel_ask: Option<CancelAsk>,
    /// Closing or protecting a position.
    position: Option<PositionSheet>,
    leverage: Option<LeverageSheet>,
    /// The leverage was, or may have been, changed since the order sheet was last told.
    leverage_touched: bool,
    /// What was asked, each with the broker it was asked of: another may be on the screen when the
    /// answer comes.
    flights: Vec<(String, Flight)>,
    notices: Vec<PanelNotice>,
    /// The broker on the screen.
    broker: String,
    /// Presses a test makes for the edit sheet, applied at its next frame.
    #[cfg(test)]
    edit_events: Vec<EditEvent>,
}

impl Default for BrokerPanelState {
    fn default() -> Self {
        Self {
            tab: BrokerTab::Orders,
            listed_for: None,
            tab_venue_holds_positions: false,
            selected: BTreeSet::new(),
            history: Paged::default(),
            history_choice: HistoryChoice::All,
            history_mark: None,
            history_shown: false,
            fills_more: Paged::default(),
            edit: None,
            cancel_ask: None,
            position: None,
            leverage: None,
            leverage_touched: false,
            flights: Vec::new(),
            notices: Vec::new(),
            broker: String::new(),
            #[cfg(test)]
            edit_events: Vec::new(),
        }
    }
}

fn side_color(side: Side) -> Color32 {
    match side {
        Side::Buy => theme::up(),
        Side::Sell => theme::down(),
    }
}

fn side_word(side: Side) -> &'static str {
    if side == Side::Buy {
        tr_c!("side", "Buy")
    } else {
        tr_c!("side", "Sell")
    }
}

// ---- The panel -----------------------------------------------------------------------------------

/// The edit sheet and the cancel question, drawn when the panel itself is not (an edit started from
/// a chart's line, with the panel closed).
pub fn dialogs_only(
    ctx: &egui::Context,
    state: &mut BrokerPanelState,
    backend: &dyn TradingBackend,
) {
    state.broker = backend.info().name;
    if backend.state() == BackendState::NotConnected {
        state.drop_questions();
        return;
    }
    dialogs(ctx, state, backend, &backend.orders());
}

/// The tabs of a venue, in order; the first is where its panel opens.
fn tabs_of(holds_positions: bool) -> &'static [BrokerTab] {
    if holds_positions {
        // A futures account holds margin, not assets: there are no balances to list.
        &[
            BrokerTab::Positions,
            BrokerTab::Orders,
            BrokerTab::History,
            BrokerTab::Fills,
        ]
    } else {
        &[
            BrokerTab::Orders,
            BrokerTab::History,
            BrokerTab::Fills,
            BrokerTab::Balances,
        ]
    }
}

impl BrokerPanelState {
    /// Drops what was read from another venue or account: a demo's history is not the real one's.
    fn list_for(&mut self, venue: String, account: String) {
        let now = Some((venue, account));
        if self.listed_for == now {
            return;
        }
        if let Some((venue, _)) = self.listed_for.clone() {
            self.drop_position(venue);
            self.leverage = None;
            self.selected.clear();
            self.history = Paged::default();
            self.history_mark = None;
            self.history_shown = false;
            self.fills_more = Paged::default();
        }
        self.listed_for = now;
    }

    /// Whether any question is open (the workspace keeps drawing them while the panel is closed).
    pub fn has_dialog(&self) -> bool {
        self.edit.is_some()
            || self.cancel_ask.is_some()
            || self.position.is_some()
            || self.leverage.is_some()
    }

    /// What the panel has to say and nobody has read yet, each with its broker's name: a closed panel
    /// cannot show it.
    pub fn take_notices(&mut self) -> Vec<Told> {
        self.take_notices_at(Instant::now())
    }

    fn take_notices_at(&mut self, now: Instant) -> Vec<Told> {
        std::mem::take(&mut self.notices)
            .into_iter()
            .filter(|notice| !notice.is_read() && !notice.is_old(now))
            .map(|notice| Told {
                text: notice.words(None),
                error: notice.error,
                is_interim: notice.is_interim,
            })
            .collect()
    }

    /// The connection is gone: so are the questions about it.
    fn drop_questions(&mut self) {
        self.edit = None;
        self.cancel_ask = None;
        self.drop_position(self.broker.clone());
        self.leverage = None;
    }

    /// Closes the sheet of a position at `broker`. What comes of its order, if that is on its way, is
    /// still told.
    fn drop_position(&mut self, broker: String) {
        let sending = self.position.take().and_then(PositionSheet::into_sending);
        self.flights
            .extend(sending.map(|task| (broker, Flight::Order(task))));
    }

    /// Whether a change of leverage was made here, or may have been, and has ended since this was
    /// last asked: what an order would do was worked out before it.
    pub fn take_leverage_change(&mut self) -> bool {
        let sending = self
            .leverage
            .as_ref()
            .is_some_and(LeverageSheet::is_sending);
        !sending && std::mem::take(&mut self.leverage_touched)
    }

    /// Closes the sheets orders are changed or made in: a replay started, and none may be from one.
    pub fn close_order_entry(&mut self) -> bool {
        // One that is on its way cannot be called back, and its answer is still to be told.
        let position = self.position.take_if(|sheet| !sheet.is_sending());
        self.edit.take().is_some() || position.is_some()
    }

    /// Asks to cancel one order (a chart's ✕), following the user's confirmation choice.
    pub fn cancel_one(&mut self, commands: Option<&dyn BrokerCommands>, confirm: bool, id: String) {
        request_cancel(self, commands, vec![id], confirm);
    }

    /// Shows `tab`. The pictures and tests use it; the user does through the tab bar.
    #[cfg(test)]
    pub(crate) fn set_tab(&mut self, tab: BrokerTab) {
        self.tab = tab;
    }

    /// Whether the History tab has read its first page.
    #[cfg(test)]
    pub(crate) fn history_loaded(&self) -> bool {
        self.history.loaded
    }

    /// How many finished orders the History tab holds.
    #[cfg(test)]
    pub(crate) fn history_len(&self) -> usize {
        self.history.items.len()
    }

    #[cfg(test)]
    pub(crate) fn cancel_ask_open(&self) -> bool {
        self.cancel_ask.is_some()
    }

    #[cfg(test)]
    pub(crate) fn request_cancel_for_test(
        &mut self,
        commands: Option<&dyn BrokerCommands>,
        ids: Vec<String>,
        confirm: bool,
    ) {
        request_cancel(self, commands, ids, confirm);
    }

    #[cfg(test)]
    pub(crate) fn edit_ready(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| e.session.is_ready())
    }

    #[cfg(test)]
    pub(crate) fn edit_review_enabled(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| e.session.can_review())
    }

    #[cfg(test)]
    pub(crate) fn edit_preview_failed(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|e| e.session.preview_failed())
    }

    #[cfg(test)]
    pub(crate) fn retry_edit_preview(&mut self) {
        self.edit_events.push(EditEvent::TryAgain);
    }

    #[cfg(test)]
    pub(crate) fn edit_confirming(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|e| e.session.is_confirming())
    }

    #[cfg(test)]
    pub(crate) fn edit_open(&self) -> bool {
        self.edit.is_some()
    }

    /// The filled size of the order the sheet shows, as it shows it.
    #[cfg(test)]
    pub(crate) fn edit_filled_size(&self) -> Option<Decimal> {
        self.edit.as_ref().map(|e| e.session.filled_size())
    }

    #[cfg(test)]
    pub(crate) fn edit_error_text(&self) -> Option<&str> {
        self.edit.as_ref().and_then(|e| e.session.error())
    }

    /// Presses "Review change" at the next frame, whatever the button's state.
    #[cfg(test)]
    pub(crate) fn press_edit_review(&mut self) {
        self.edit_events.push(EditEvent::Review);
    }

    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.say_of(self.broker.clone(), text.into(), error);
    }

    /// Says what came of something. What was not on the screen for long enough stays beside it.
    fn say_of(&mut self, broker: String, text: String, error: bool) {
        self.notices.retain(|notice| {
            let is_same = notice.broker == broker && notice.text == text;
            !(notice.is_interim || notice.is_read() || is_same)
        });
        self.notices.push(PanelNotice {
            broker,
            text,
            error,
            at: Instant::now(),
            on_screen: TimeOnScreen::default(),
            is_interim: false,
        });
    }

    /// Says that `flight` is on its way, and waits for its answer.
    fn set_off(&mut self, broker: String, flight: Flight, text: &str) {
        self.say_of(broker.clone(), text.to_owned(), false);
        if let Some(notice) = self.notices.last_mut() {
            notice.is_interim = true;
        }
        self.flights.push((broker, flight));
    }

    /// The messages to draw in this frame, and whether each is a problem.
    fn notices_to_draw(&mut self, now: Instant) -> Vec<(String, bool)> {
        self.notices.retain(|notice| !notice.is_old(now));
        let draw = |notice: &mut PanelNotice| {
            notice.on_screen.draw(now);
            (notice.words(Some(&self.broker)), notice.error)
        };
        self.notices.iter_mut().map(draw).collect()
    }

    /// Starts editing the order with this id, as the venue has it now; `price` is where a dragged
    /// line was dropped, if it was. `false` when the order is not there (any more).
    pub fn begin_edit(
        &mut self,
        commands: Option<&dyn BrokerCommands>,
        id: &str,
        price: Option<Decimal>,
    ) -> bool {
        let Some(order) = commands.and_then(|commands| commands.world(&OrderId::new(id)).order)
        else {
            return false;
        };
        self.edit = Some(OpenEdit {
            session: EditSession::new(order, price, Instant::now()),
        });
        true
    }
}

pub fn ui(
    ui: &mut egui::Ui,
    state: &mut BrokerPanelState,
    backend: &dyn TradingBackend,
    context: PanelContext,
    bar: &VenueBar,
    stats: Option<&AccountStats>,
) -> Vec<PanelEvent> {
    let mut actions = Vec::new();
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    badge::rule_at(ui, backend.info().kind);
    state.broker = backend.info().name;
    let rows = backend.orders();
    let holds_positions = backend.holds_positions();
    if state.tab_venue_holds_positions != holds_positions {
        state.tab_venue_holds_positions = holds_positions;
        state.tab = tabs_of(holds_positions)[0];
    }

    if let Some(account) = backend.account() {
        state.list_for(backend.info().name, account.id);
    }

    header(ui, state, bar, backend, &rows, &mut actions);
    kit::panel_divider(ui);

    let connection = backend.state();
    if connection == BackendState::NotConnected
        || (connection == BackendState::Connecting && backend.account().is_none())
    {
        if connection == BackendState::NotConnected {
            state.drop_questions();
        }
        let message = if connection == BackendState::Connecting {
            tr!("Connecting…")
        } else if backend.read_only() {
            tr!("Connect this broker in Settings ▸ Brokers to see your account here.")
        } else {
            tr!("Connect this broker in Settings ▸ Brokers to trade here.")
        };
        // "Live trading" would promise what a view-only venue cannot do: it is named instead.
        let title = if backend.read_only() {
            backend.info().name.clone()
        } else {
            tr!("Live trading").to_owned()
        };
        if empty_with_settings(ui, &title, message) {
            actions.push(PanelEvent::OpenSettings);
        }
        return actions;
    }

    for note_line in backend.notes() {
        note(ui, &note_line.text, note_line.error);
    }
    for (text, error) in state.notices_to_draw(Instant::now()) {
        note(ui, &text, error);
    }
    stats_strip::show(ui, stats);
    kit::panel_divider(ui);

    watch_history(state, &rows);
    let commands = backend.broker_commands();
    match state.tab {
        BrokerTab::Positions => {
            let acts = backend.position_venue().is_some() && backend.can_order();
            match positions::table(ui, backend.positions().as_deref(), acts) {
                Some(PositionPress::Order {
                    product,
                    long,
                    action,
                }) => state.position = Some(PositionSheet::new(product, long, action)),
                Some(PositionPress::Leverage { product, market }) => {
                    state.leverage = LeverageSheet::open(product, market, backend);
                }
                None => {}
            }
        }
        BrokerTab::Orders => orders_tab(ui, state, commands, &rows, context, !backend.read_only()),
        BrokerTab::History => history_tab(ui, state, commands),
        BrokerTab::Fills => fills_tab(ui, state, commands, backend.recent_fills()),
        BrokerTab::Balances => balances_tab(ui, backend),
    }
    // The tables leave room for the orders footer, which only the Orders tab draws. Whatever is
    // left is taken, so the panel's content is as tall as the room it was given: a resizable panel
    // sizes itself to its content, and one that is short by a footer shrinks every frame, so a
    // drag of its edge never sticks.
    let rest = ui.available_height();
    if rest > 0.0 {
        ui.allocate_exact_size(egui::vec2(ui.available_width(), rest), egui::Sense::hover());
    }

    dialogs(ui.ctx(), state, backend, &rows);
    actions
}

fn empty_with_settings(ui: &mut egui::Ui, title: &str, message: &str) -> bool {
    crate::ui::paper::tables::empty_with_action(
        ui,
        Icon::ArrowLeftRight,
        title,
        message,
        Some(tr!("Open Settings")),
    )
}

fn note(ui: &mut egui::Ui, text: &str, error: bool) {
    notice::note(ui, text, error);
}

/// The shared header: the venue pill, the portfolio, the sections with the working-order count and
/// the panel's buttons.
fn header(
    ui: &mut egui::Ui,
    state: &mut BrokerPanelState,
    bar: &VenueBar,
    backend: &dyn TradingBackend,
    rows: &[OrderRow],
    actions: &mut Vec<PanelEvent>,
) {
    let working = rows.iter().filter(|row| row.working).count();
    let tabs: Vec<kit::TabItem<BrokerTab>> = tabs_of(backend.holds_positions())
        .iter()
        .copied()
        .map(|tab| kit::TabItem {
            value: tab,
            title: tab.title(),
            icon: tab.icon(),
            count: if tab == BrokerTab::Orders { working } else { 0 },
        })
        .collect();
    let chip = Chip {
        label: backend
            .account()
            .map(|account| account.label)
            .unwrap_or_default(),
        sub: None,
        tip: tr!("The account orders go to").to_owned(),
        rows: Vec::new(),
        add: None,
    };
    let events = panel_header::show(
        ui,
        &Header {
            bar,
            chip: &chip,
            tabs: &tabs,
            overlay: None,
            new_order: (!backend.read_only()).then(|| backend.can_order()),
            more: &[],
            settings_tip: tr!("Brokers settings"),
        },
        &mut state.tab,
    );
    for event in events {
        if let HeaderEvent::Panel(event) = event {
            actions.push(event);
        }
    }
}

/// Takes the answers to what was asked from here (a cancel, a look-up) and says them. Called every
/// frame whether or not anything of the panel is drawn: an answer comes after its question is gone.
pub fn poll_flights(ctx: &egui::Context, state: &mut BrokerPanelState) {
    if !state.flights.is_empty() {
        ctx.request_repaint_after(Duration::from_millis(120));
    }
    let mut done = Vec::new();
    state.flights.retain_mut(|(broker, flight)| {
        let said = match flight {
            Flight::Cancel(task) => task
                .poll()
                .map(|answer| answer.clone().map(|report| (report.text, report.error))),
            Flight::LookUp(task) => task.poll().map(|answer| answer.clone().map(look_up_report)),
            Flight::Order(task) => task.poll().map(|answer| {
                let placed = |_| (tr!("Order placed.").to_owned(), false);
                answer.clone().map(placed)
            }),
        };
        let is_done = said.is_some();
        done.extend(said.map(|said| (broker.clone(), said)));
        !is_done
    });
    for (broker, said) in done {
        match said {
            Ok((text, error)) if !text.is_empty() => state.say_of(broker, text, error),
            Err(error) => state.say_of(broker, error, true),
            Ok(_) => {}
        }
    }
}

// ---- Orders --------------------------------------------------------------------------------------

fn orders_tab(
    ui: &mut egui::Ui,
    state: &mut BrokerPanelState,
    commands: Option<&dyn BrokerCommands>,
    rows: &[OrderRow],
    context: PanelContext,
    acts: bool,
) {
    let mut selected = state.selected.clone();
    let actions = tables::orders(ui, "broker-orders", rows, &mut selected, acts);
    state.selected = selected;

    for action in actions {
        match action {
            OrderAction::Check(id) => {
                if let Some(commands) = commands {
                    state.set_off(
                        commands.broker_name(),
                        Flight::LookUp(commands.look_up(&id)),
                        tr!("Looking the order up at the broker…"),
                    );
                }
            }
            OrderAction::Edit(id) => {
                state.begin_edit(commands, &id, None);
            }
            OrderAction::Cancel(id) => {
                request_cancel(state, commands, vec![id], context.confirm_single_cancel);
            }
        }
    }

    // Selection only ever holds orders that are still working.
    let working_ids: BTreeSet<String> = rows
        .iter()
        .filter(|row| row.working && !row.pending)
        .map(|row| row.id.clone())
        .collect();
    state.selected.retain(|id| working_ids.contains(id));

    if !acts {
        return;
    }
    let bar = tables::orders_bar(ui, working_ids.len(), state.selected.len());
    if bar.cancel_selected {
        let ids: Vec<String> = state.selected.iter().cloned().collect();
        request_cancel(state, commands, ids, true);
    }
    if bar.cancel_all {
        // Always asks, and says which orders: what is cancelled is what is shown now.
        let ids: Vec<String> = working_ids.into_iter().collect();
        request_cancel(state, commands, ids, true);
    }
}

/// Cancels `ids`, asking first when `confirm` (always for more than one).
fn request_cancel(
    state: &mut BrokerPanelState,
    commands: Option<&dyn BrokerCommands>,
    ids: Vec<String>,
    confirm: bool,
) {
    if ids.is_empty() {
        return;
    }
    if !confirm && ids.len() == 1 {
        send_cancel(state, commands, ids);
        return;
    }
    let many = ids.len();
    state.cancel_ask = Some(CancelAsk {
        title: tr_n!(many, "Cancel this order?", "Cancel {count} orders?"),
        message: tr!("The broker is asked to cancel. An order can still fill before the cancel reaches it, and it stays listed until the broker confirms.")
            .to_owned(),
        ids,
    });
}

fn send_cancel(
    state: &mut BrokerPanelState,
    commands: Option<&dyn BrokerCommands>,
    ids: Vec<String>,
) {
    let Some(commands) = commands else {
        return;
    };
    for id in &ids {
        state.selected.remove(id);
    }
    state.set_off(
        commands.broker_name(),
        Flight::Cancel(commands.cancel(ids)),
        tr!("Asking the broker to cancel…"),
    );
}

// ---- History, fills, balances ---------------------------------------------------------------------

/// A mark of which orders exist and which are still working. An order that fills, is cancelled,
/// expires or is refused changes it, and so does one that appears: the History list is then behind
/// the broker. It is the orders list the panel already has, so watching costs no request.
fn finished_orders_mark(rows: &[OrderRow]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut seen: Vec<(&str, bool)> = rows
        .iter()
        .map(|row| (row.id.as_str(), row.working))
        .collect();
    seen.sort_unstable();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    seen.hash(&mut hasher);
    hasher.finish()
}

/// Marks the History list out of date when the orders changed under it or its tab was just opened.
/// Runs every frame, on every tab, so a change while another tab is shown is caught.
fn watch_history(state: &mut BrokerPanelState, rows: &[OrderRow]) {
    let mark = finished_orders_mark(rows);
    if state
        .history_mark
        .replace(mark)
        .is_some_and(|old| old != mark)
    {
        state.history.mark_stale();
    }
    if state.tab == BrokerTab::History {
        if !std::mem::replace(&mut state.history_shown, true) {
            state.history.mark_stale();
        }
    } else {
        state.history_shown = false;
    }
}

fn history_tab(
    ui: &mut egui::Ui,
    state: &mut BrokerPanelState,
    commands: Option<&dyn BrokerCommands>,
) {
    state.history.poll();
    let before = state.history_choice;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 4))
        .show(ui, |ui| {
            kit::segmented(
                ui,
                Id::unique("broker-history-filter"),
                &[
                    (HistoryChoice::All, tr!("All")),
                    (HistoryChoice::Filled, tr!("Filled")),
                    (HistoryChoice::Cancelled, tr!("Cancelled")),
                    (HistoryChoice::Expired, tr!("Expired")),
                    (HistoryChoice::Rejected, tr!("Rejected")),
                ],
                &mut state.history_choice,
            );
        });
    if state.history_choice != before {
        state.history.reset();
    }
    if !state.history.loaded
        && state.history.pending.is_none()
        && state.history.error.is_none()
        && let Some(commands) = commands
    {
        state.history.pending = Some(commands.history(state.history_choice, None));
    } else if let Some(commands) = commands
        && state.history.begin_refresh()
    {
        state.history.pending = Some(commands.history(state.history_choice, None));
    }
    if state.history.pending.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(120));
    }
    if let Some(error) = &state.history.error {
        note(ui, error, true);
    }
    if state.history.items.is_empty() {
        if state.history.pending.is_some() {
            empty(
                ui,
                Icon::List,
                tr!("Loading history…"),
                tr!("Reading finished orders from the broker."),
            );
        } else {
            empty(
                ui,
                Icon::List,
                tr!("No finished orders"),
                tr!("Filled, cancelled, expired and rejected orders are listed here."),
            );
        }
        return;
    }
    let cols = history_columns(ui, &state.history.items);
    let items = &state.history.items;
    grid::show(
        ui,
        "broker-history",
        &cols,
        items.len(),
        |ui, row, column| {
            let order = &items[row];
            let primary = theme::text_primary();
            let weak = theme::text_secondary();
            match column {
                0 => grid::figure(ui, &clock_time_seconds(order.created_ms), weak),
                1 => grid::text_cell(ui, &order.name, primary),
                2 => grid::tag(ui, side_tag(order.side), side_color(order.side)),
                3 => grid::text_cell(ui, &order.kind, weak),
                4 => grid::figure(
                    ui,
                    &order.price.map_or("—".to_owned(), rules::display),
                    primary,
                ),
                5 => grid::figure(
                    ui,
                    &format!(
                        "{} / {}",
                        rules::display(order.filled),
                        tables::size_text(order, rules::display)
                    ),
                    primary,
                ),
                6 => {
                    kit::status_badge(ui, order.status.label, badge_tone(order.status.tone));
                }
                _ => grid::figure(ui, &rules::display(order.fees), weak),
            }
        },
    );
    let more = state.history.cursor.is_some();
    if more
        && kit::sheet_button(ui, tr!("Load more"), false, state.history.pending.is_none()).clicked()
        && let Some(commands) = commands
    {
        let cursor = state.history.cursor.clone();
        state.history.pending = Some(commands.history(state.history_choice, cursor));
    }
}

/// The History table's columns. Side and Status hold a tag and a badge, so they are as wide as those
/// words are in the language in use.
fn history_columns(ui: &egui::Ui, items: &[OrderRow]) -> [Col; 8] {
    [
        col(tr!("Time"), 90.0, 0.0, false),
        col(tr!("Market"), 110.0, 1.2, false),
        col(tr!("Side"), tables::side_column_width(ui), 0.0, false),
        col(tr!("Type"), 120.0, 1.0, false),
        col(tr!("Price"), 110.0, 1.0, true),
        col(tr!("Filled / Size"), 130.0, 1.0, true),
        col(
            tr!("Status"),
            tables::status_column_width(ui, 110.0, items),
            0.0,
            false,
        ),
        col(tr!("Fees"), 90.0, 0.0, true),
    ]
}

/// The Fills table's columns.
fn fills_columns(ui: &egui::Ui) -> [Col; 7] {
    [
        col(tr!("Time"), 90.0, 0.0, false),
        col(tr!("Market"), 110.0, 1.2, false),
        col(tr!("Side"), tables::side_column_width(ui), 0.0, false),
        col(tr!("Price"), 110.0, 1.0, true),
        col(tr!("Size"), 120.0, 1.0, true),
        col(tr!("Fee"), 100.0, 0.0, true),
        col(tr!("Order"), 100.0, 1.0, false),
    ]
}

fn fills_tab(
    ui: &mut egui::Ui,
    state: &mut BrokerPanelState,
    commands: Option<&dyn BrokerCommands>,
    recent: Vec<FillRow>,
) {
    state.fills_more.poll();
    let mut all: Vec<&FillRow> = recent.iter().chain(state.fills_more.items.iter()).collect();
    all.sort_by_key(|fill| std::cmp::Reverse(fill.time_ms));
    all.dedup_by(|a, b| a.id == b.id);
    if all.is_empty() {
        empty(
            ui,
            Icon::List,
            tr!("No fills yet"),
            tr!("Executions of your orders are listed here."),
        );
        return;
    }
    let cols = fills_columns(ui);
    grid::show(ui, "broker-fills", &cols, all.len(), |ui, row, column| {
        let fill = all[row];
        let primary = theme::text_primary();
        let weak = theme::text_secondary();
        match column {
            0 => grid::figure(ui, &clock_time_seconds(Some(fill.time_ms)), weak),
            1 => grid::text_cell(ui, &fill.market, primary),
            2 => grid::tag(ui, side_tag(fill.side), side_color(fill.side)),
            3 => grid::figure(ui, &fill.price, primary),
            4 => grid::figure(ui, &rules::display(fill.size), primary),
            5 => grid::figure(ui, &rules::display(fill.fee), weak),
            _ => grid::figure(ui, &short_id(&fill.order), weak),
        }
    });
    if kit::sheet_button(
        ui,
        tr!("Load older fills"),
        false,
        state.fills_more.pending.is_none(),
    )
    .clicked()
        && let Some(commands) = commands
    {
        let cursor = state.fills_more.cursor.clone();
        state.fills_more.pending = Some(commands.fills(cursor));
    }
}

fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

fn balances_tab(ui: &mut egui::Ui, backend: &dyn TradingBackend) {
    let rows = backend.balances();
    if rows.is_empty() {
        empty(
            ui,
            Icon::List,
            tr!("No balances"),
            tr!("Assets held in this account appear here."),
        );
        return;
    }
    let cols: [Col; 4] = [
        col(tr!("Asset"), 100.0, 1.0, false),
        col(tr!("Available"), 140.0, 1.0, true),
        col(tr!("On hold"), 140.0, 1.0, true),
        col(tr!("Total"), 140.0, 1.0, true),
    ];
    grid::show(
        ui,
        "broker-balances",
        &cols,
        rows.len(),
        |ui, row, column| {
            let balance = &rows[row];
            let primary = theme::text_primary();
            match column {
                0 => grid::text_cell(ui, &balance.asset, primary),
                1 => grid::figure(ui, &rules::display(balance.available), primary),
                2 => grid::figure(ui, &rules::display(balance.held), theme::text_secondary()),
                _ => grid::figure_bold(ui, &rules::display(balance.total()), primary),
            }
        },
    );
}

// ---- Dialogs: the edit, the cancel question, positions -----------------------------------------------

fn dialogs(
    ctx: &egui::Context,
    state: &mut BrokerPanelState,
    backend: &dyn TradingBackend,
    rows: &[OrderRow],
) {
    order_dialogs(ctx, state, backend.broker_commands(), rows);
    state.leverage_touched |= state
        .leverage
        .as_ref()
        .is_some_and(LeverageSheet::is_sending);
    for (text, error) in [
        position_sheet::show(ctx, &mut state.position, backend),
        leverage_sheet::show(ctx, &mut state.leverage, backend),
    ]
    .into_iter()
    .flatten()
    {
        state.say(text, error);
    }
}

fn order_dialogs(
    ctx: &egui::Context,
    state: &mut BrokerPanelState,
    commands: Option<&dyn BrokerCommands>,
    rows: &[OrderRow],
) {
    if let Some(ask) = &state.cancel_ask {
        let count = ask.ids.len();
        // Not "Cancel order" or "Cancel this order": those are plain texts on a row, and one text
        // cannot be both counted and plain in the catalog.
        let confirm = tr_n!(count, "Cancel {count} order", "Cancel {count} orders");
        let mut spec =
            dialog::Dialog::new(Icon::Trash, kit::RED, &ask.title, &ask.message, &confirm);
        spec.destructive = true;
        spec.dismiss = tr!("Keep");
        let ids = ask.ids.clone();
        let preview: Vec<String> = ids
            .iter()
            .take(8)
            .filter_map(|id| rows.iter().find(|row| &row.id == id))
            .map(|row| {
                tr!(
                    "{side} {size} {market}",
                    side = side_word(row.side),
                    size = tables::size_text(row, rules::display),
                    market = row.name
                )
            })
            .collect();
        let outcome = dialog::show(ctx, Id::unique("broker-cancel-ask"), &spec, |ui| {
            ui.add_space(10.0);
            for line in &preview {
                ui.label(kit::text(
                    line,
                    kit::size::BODY,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            }
            if count > preview.len() {
                ui.label(kit::text(
                    tr!("and {count} more", count = count - preview.len()),
                    kit::size::BODY,
                    kit::REGULAR,
                    theme::text_tertiary(),
                ));
            }
        });
        match outcome {
            Some(dialog::Outcome::Accepted) => {
                state.cancel_ask = None;
                send_cancel(state, commands, ids);
            }
            Some(_) => state.cancel_ask = None,
            None => {}
        }
    }
    edit_sheet(ctx, state, commands);
}

fn edit_sheet(
    ctx: &egui::Context,
    state: &mut BrokerPanelState,
    commands: Option<&dyn BrokerCommands>,
) {
    let Some(open) = &mut state.edit else { return };
    let Some(commands) = commands else {
        state.edit = None;
        return;
    };
    let venue: &dyn EditVenue = commands;
    let now = Instant::now();
    let session = &mut open.session;
    let world = venue.world(&session.order().id);
    let frame = EditFrame {
        now,
        live: world.order.as_ref(),
        account: world.account.as_ref(),
        generation: world.generation,
        spec: world.spec.as_ref(),
    };
    let mut step = session.update(&frame, Some(venue));
    if matches!(step, Step::Open) {
        ctx.request_repaint_after(Duration::from_millis(120));
        #[cfg(test)]
        let mut events = std::mem::take(&mut state.edit_events);
        #[cfg(not(test))]
        let mut events = Vec::new();
        events.extend(draw_edit(ctx, &mut open.session));
        for event in events {
            step = open.session.handle(event, now, venue);
            if matches!(step, Step::Closed(_)) {
                break;
            }
        }
    }
    if let Step::Closed(notice) = step {
        state.edit = None;
        if let Some(notice) = notice {
            state.say(notice.text, notice.error);
        }
    }
}

/// Draws the sheet or, once a change is reviewed, the question about it; returns what was pressed.
fn draw_edit(ctx: &egui::Context, session: &mut EditSession) -> Vec<EditEvent> {
    match session.view() {
        EditView::Reviewing(lines) => draw_review(ctx, &lines).into_iter().collect(),
        EditView::Editing(form) => draw_form(ctx, session, &form),
    }
}

/// The approval: what changes, from what to what, with the broker's figures. Nothing is sent until
/// the user accepts.
fn draw_review(ctx: &egui::Context, lines: &[ReviewLine]) -> Option<EditEvent> {
    let message = tr!(
        "This changes the order at the broker. A new price may lose your place in the queue, and the order can fill at its old terms until the change is applied."
    );
    let mut spec = dialog::Dialog::new(
        Icon::Pencil,
        badge::LIVE,
        tr!("Change live order?"),
        message,
        tr!("Change order"),
    );
    spec.dismiss = tr!("Back");
    spec.cautious = true;
    let outcome = dialog::show(ctx, Id::unique("broker-edit-confirm"), &spec, |ui| {
        ui.add_space(12.0);
        for line in lines {
            kit::figure_row(ui, &kit::FigureRow::new(line.label, &line.value));
            ui.add_space(4.0);
        }
    });
    match outcome {
        Some(dialog::Outcome::Accepted) => Some(EditEvent::Confirm),
        Some(_) => Some(EditEvent::Back),
        None => None,
    }
}

fn draw_form(ctx: &egui::Context, session: &mut EditSession, form: &EditForm) -> Vec<EditEvent> {
    let mut events = Vec::new();
    let mut close = false;
    let mut review = false;
    sheet::show(ctx, Id::unique("broker-edit"), 440.0, |ui| {
        badge::rule(ui);
        sheet::inset(ui, |ui| {
            ui.add_space(20.0);
            ui.label(kit::text(
                tr!("Edit order"),
                kit::size::TITLE2 + 1.0,
                kit::SEMIBOLD,
                theme::text_primary(),
            ));
            ui.add_space(2.0);
            ui.label(kit::text(
                &form.heading,
                kit::size::SUBHEADLINE + 1.0,
                kit::REGULAR,
                theme::text_secondary(),
            ));
            ui.add_space(16.0);
            let (price, size) = session.fields_mut();
            kit::field(
                ui,
                "broker-edit-price",
                form.price_title,
                None,
                "0",
                price,
                false,
            );
            ui.add_space(12.0);
            kit::field(ui, "broker-edit-size", tr!("Size"), None, "0", size, false);
            ui.add_space(8.0);
            let red = |ui: &mut egui::Ui, text: &str, weight| {
                ui.label(kit::text(text, kit::size::CAPTION + 0.5, weight, kit::RED));
            };
            if let Some(text) = &form.typed_error {
                red(ui, text, kit::REGULAR);
            }
            for problem in &form.problems {
                red(ui, problem, kit::REGULAR);
            }
            for problem in &form.broker_problems {
                red(ui, problem, kit::MEDIUM);
            }
            if let Some(total) = &form.broker_total {
                ui.label(kit::text(
                    tr!(
                        "Broker's figure for the changed order: {total}",
                        total = total
                    ),
                    kit::size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            }
            if let degenview_brokers::model::preview::PreviewGate::Failed(error) = &form.gate {
                red(
                    ui,
                    &tr!(
                        "The broker could not preview this change ({error}). It cannot be sent without that.",
                        error = error
                    ),
                    kit::REGULAR,
                );
                ui.add_space(4.0);
                if kit::push_button(ui, None, tr!("Try again"), true).clicked() {
                    events.push(EditEvent::TryAgain);
                }
            } else if form.asking {
                ui.label(kit::text(
                    tr!("Asking the broker to check this change…"),
                    kit::size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_tertiary(),
                ));
            }
            if let Some(error) = &form.error {
                ui.add_space(8.0);
                kit::notice_card(
                    ui,
                    Icon::TriangleFill,
                    kit::RED,
                    tr!("Order not changed"),
                    Some(error),
                    None,
                );
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if form.sending {
                        ui.spinner();
                    } else if kit::sheet_button(ui, tr!("Review change"), true, form.can_review)
                        .clicked()
                    {
                        review = true;
                    }
                    if kit::sheet_button(ui, tr!("Cancel"), false, !form.sending).clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(20.0);
        });
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !form.sending {
        close = true;
    }
    if close {
        events.push(EditEvent::Cancel);
    } else if review {
        events.push(EditEvent::Review);
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trading::task::Task;

    #[test]
    fn lists_read_from_one_venue_are_not_carried_to_another() {
        let mut state = BrokerPanelState::default();
        let account = || "Futures account".to_owned();
        state.list_for("BingX Futures Demo".to_owned(), account());
        state.history.loaded = true;
        state.fills_more.loaded = true;
        state.list_for("BingX Futures Demo".to_owned(), account());
        assert!(state.history.loaded && state.fills_more.loaded);
        state.list_for("BingX Futures".to_owned(), account());
        assert!(!state.history.loaded && !state.fills_more.loaded);
    }

    /// Asks `broker` to cancel an order; the answer is there at once.
    fn cancel_at(state: &mut BrokerPanelState, broker: &str, answer: &str, error: bool) {
        let report = CancelReport {
            text: answer.to_owned(),
            error,
        };
        let flight = Flight::Cancel(Task::ready(Ok(report)));
        state.set_off(broker.to_owned(), flight, "Asking…");
    }

    fn told(text: &str, error: bool, is_interim: bool) -> Told {
        Told {
            text: text.to_owned(),
            error,
            is_interim,
        }
    }

    fn drawn(state: &mut BrokerPanelState, now: Instant) -> Vec<String> {
        let notices = state.notices_to_draw(now);
        notices.into_iter().map(|(text, _)| text).collect()
    }

    /// Whether they come in one frame or one frame later, both are read.
    #[test]
    fn an_answer_does_not_hide_the_one_before_it() {
        let ctx = egui::Context::default();
        let mut state = BrokerPanelState {
            broker: "Kraken".to_owned(),
            ..BrokerPanelState::default()
        };
        let mut now = Instant::now();
        cancel_at(&mut state, "Kraken", "It filled first.", true);
        assert_eq!(drawn(&mut state, now), ["Asking…"]);
        cancel_at(&mut state, "Kraken", "Cancel requested.", false);
        poll_flights(&ctx, &mut state);
        assert!(state.flights.is_empty());
        let both = ["It filled first.", "Cancel requested."];
        assert_eq!(drawn(&mut state, now), both);

        now += Duration::from_millis(16);
        state.say("The order was changed.", false);
        assert_eq!(drawn(&mut state, now)[..2], both, "seen for one frame only");
        // Read for long enough, they make room for the next.
        for _ in 0..50 {
            now += Duration::from_millis(100);
            drawn(&mut state, now);
        }
        state.say("Refused.", true);
        assert_eq!(drawn(&mut state, now), ["Refused."]);
    }

    /// The tab went to another broker before the answer came: the panel says whose it is, and so
    /// does the tab when the panel is closed.
    #[test]
    fn an_answer_names_its_broker_where_another_one_is_on_the_screen() {
        let ctx = egui::Context::default();
        let mut state = BrokerPanelState::default();
        cancel_at(&mut state, "Kraken", "Cancelled.", false);
        let asked = told("Kraken: Asking…", false, true);
        assert_eq!(state.take_notices(), [asked]);
        poll_flights(&ctx, &mut state);
        let now = Instant::now();
        state.broker = "Kraken".to_owned();
        assert_eq!(drawn(&mut state, now), ["Cancelled."]);
        state.broker = "Coinbase".to_owned();
        assert_eq!(drawn(&mut state, now), ["Kraken: Cancelled."]);
        let answer = told("Kraken: Cancelled.", false, false);
        assert_eq!(state.take_notices(), [answer]);
        assert_eq!(state.take_notices(), []);
    }

    /// The broker is disconnected, or the tab goes to another one, right after "Place order".
    #[test]
    fn the_answer_to_an_order_on_a_position_is_told_when_its_sheet_is_gone() {
        let ctx = egui::Context::default();
        let sending = || {
            let action = crate::trading::position::PositionAction::CloseAtMarket;
            let mut sheet = PositionSheet::new("BTC".to_owned(), true, action);
            sheet.send_for_test(Task::ready(Err("It was refused.".to_owned())));
            Some(sheet)
        };
        let refused = || told("Kraken: It was refused.", true, false);
        let mut state = BrokerPanelState::default();
        state.list_for("Kraken".to_owned(), "a".to_owned());
        state.position = sending();
        state.list_for("Coinbase".to_owned(), "b".to_owned());
        poll_flights(&ctx, &mut state);
        assert_eq!(state.take_notices(), [refused()]);

        state.broker = "Kraken".to_owned();
        state.position = sending();
        state.drop_questions();
        poll_flights(&ctx, &mut state);
        assert_eq!(state.take_notices(), [refused()]);
    }

    /// What was read in the panel, or said minutes ago, is not told as new when the panel is closed.
    #[test]
    fn a_closed_panel_does_not_repeat_an_old_message() {
        let mut state = BrokerPanelState::default();
        state.say("Refused.", true);
        let later = Instant::now() + NOTICE_FOR;
        assert_eq!(state.take_notices_at(later), []);

        state.say("Refused.", true);
        let mut now = Instant::now();
        for _ in 0..50 {
            drawn(&mut state, now);
            now += Duration::from_millis(100);
        }
        assert_eq!(state.take_notices_at(now), []);
    }

    #[test]
    fn ids_are_short() {
        assert_eq!(short_id("abcdefghijkl"), "abcdefgh");
    }

    /// The Side and Status columns of History and Fills hold a tag and a badge: in a language whose
    /// words are longer they are as wide as the words, and in English they keep their old width.
    #[test]
    fn the_tag_and_badge_columns_hold_their_words_in_every_language() {
        use crate::i18n::{Locale, with_locale};
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let widths = |locale: Locale| {
                with_locale(locale, || {
                    let mut row = tables::sample_row();
                    row.status.label = crate::i18n::translate("order status", "Partly filled");
                    let history = history_columns(ui, &[row]);
                    let fills = fills_columns(ui);
                    (history[2].min, history[6].min, fills[2].min)
                })
            };
            assert_eq!(widths(Locale::ENGLISH), (64.0, 110.0, 64.0));
            let (side, status, fills_side) = widths(Locale::PSEUDO);
            let (sell, partly_filled) = with_locale(Locale::PSEUDO, || {
                (
                    grid::tag_width(ui, side_tag(Side::Sell)),
                    grid::badges_width(
                        ui,
                        0.0,
                        [crate::i18n::translate("order status", "Partly filled")],
                    ),
                )
            });
            assert!(
                side >= sell && fills_side >= sell,
                "SELL fits: {side} {fills_side} {sell}"
            );
            assert!(
                status >= partly_filled,
                "the badge fits: {status} {partly_filled}"
            );
        });
        output.textures_delta.clear();
    }
}
