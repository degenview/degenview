//! The chart's right-click menus as data: what was clicked, what each menu offers, and whether
//! it is still true when an entry is chosen.
//!
//! Nothing here touches egui, a store or an engine. A menu is a `Vec<Entry>` built from a
//! [`ChartContext`] (the snapshot taken at the click) and [`Facts`] (the chart's current state);
//! the UI draws it and hands back the chosen [`Command`], and the workspace, which owns every
//! mutation, [`check`]s the snapshot against what is live before it acts. The price and time of
//! the click are captured once, so moving the pointer to an entry never changes them.

use crate::i18n::{tr, tr_n};
use crate::model::PriceFormat;
use crate::model::alert::{AlertId, AlertState};
use crate::model::broker::chart::Unavailable as LiveUnavailable;
use crate::model::chart::canvas::{ChartCanvas, StatusItem};
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::labels;
use crate::model::paper::{PaperOrderSide, PaperOrderType};
use crate::model::pine::instance::VisualOrder;
use crate::model::portfolio::PortfolioTransactionType;
use crate::model::{BuiltIn, EMA_PERIODS, IndicatorKey};
use degenview_brokers::model::ticket::TicketKind;
use degenview_market_core::DataSource;
use degenview_market_core::market::session::SessionMode;

/// What the right-click landed on. Drawings keep their own menu (`drawing_layer`), which opens
/// first when a drawing is under the pointer.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// The plot with nothing interactive under it.
    Background,
    PriceAxis,
    TimeAxis,
    /// A script's own pane (`instance` is the Pine instance id).
    Pane {
        instance: u64,
    },
    /// The status line: a right-click on a legend row.
    StatusLine,
    /// An indicator's row in the chart's legend.
    Indicator {
        key: IndicatorKey,
    },
    Alert {
        id: AlertId,
    },
    Order {
        id: u64,
    },
    Position {
        key: String,
    },
    /// The plus button on the crosshair's level line: on the price plot, or in a script pane.
    PriceAdd {
        pane: Option<PaneLevel>,
    },
}

/// A value on a script pane's own scale.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneLevel {
    pub instance: u64,
    /// The value as the pane writes it.
    pub label: String,
}

/// Everything a menu needs to remember about the click. Taken once; never recomputed from the
/// pointer's later position.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartContext {
    pub chart_id: u64,
    /// The market the chart shows, as its provider spells it.
    pub symbol: String,
    /// The name the chart shows for that market: what a row says.
    pub title: String,
    pub source: DataSource,
    /// The time under the click, when it was over the time scale or the plot.
    pub time_ms: Option<i64>,
    /// The price under the click, when it was over the price scale or the main plot.
    pub price: Option<f64>,
    pub target: Target,
}

impl ChartContext {
    /// The captured price, only when it is a number worth acting on.
    pub fn price(&self) -> Option<f64> {
        self.price.filter(|price| price.is_finite())
    }
}

/// Whether a chart can trade on paper. Having no account yet is not a reason to refuse: choosing
/// an order entry creates the default one, as opening the paper panel does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaperAccess {
    Available,
    /// This chart has no market to trade (a portfolio card, CoinMarketCap).
    Unsupported,
}

/// What the menu needs to offer live orders on this chart (a broker is the active venue).
#[derive(Clone, Debug, PartialEq)]
pub struct LiveFacts {
    /// The broker's name, for the menu's labels.
    pub broker_name: String,
    /// Why orders cannot be placed from this chart now; `None` when they can.
    pub unavailable: Option<LiveUnavailable>,
    /// The market's price step, to put a clicked price on it.
    pub price_increment: Option<degenview_brokers::Decimal>,
    pub market: bool,
    pub limit: bool,
    pub stop_limit: bool,
    /// The chart's prices are constructed (Renko, Heikin Ashi...): a click on one is not a price the
    /// market trades at.
    pub constructed: bool,
}

/// A live order the menu asks the ticket to open. The ticket, not the menu, places it, after the
/// user has seen exactly what will be sent.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveOrderRequest {
    pub side: degenview_brokers::Side,
    pub kind: TicketKind,
    pub price: Option<degenview_brokers::Decimal>,
}

/// One quick order the clicked price suggests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QuickOrder {
    pub side: PaperOrderSide,
    pub kind: PaperOrderType,
}

/// A manual transaction the user asks to record from a chart click: the clicked time and price
/// prefill the editor, but nothing is saved until the user reviews and submits it. The asset is
/// resolved in the workspace from the chart's source and symbol.
#[derive(Clone, Debug, PartialEq)]
pub struct ManualTransactionRequest {
    /// The market the chart shows, as its provider spells it.
    pub symbol: String,
    /// The chart's data source.
    pub source: DataSource,
    /// Epoch milliseconds under the click.
    pub timestamp: i64,
    /// The price under the click, already stepped to the series' min_tick.
    pub price: f64,
    pub side: PortfolioTransactionType,
    pub quantity: f64,
    pub fee: f64,
}

/// A saved or built-in appearance template, as the submenu lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TemplateRow {
    pub id: u64,
    pub name: String,
    /// One of the presets that ship with the app, rather than one the user saved.
    pub built_in: bool,
    /// Applying it would change nothing: it is the chart's look as it stands.
    pub current: bool,
}

/// What a script pane's menu needs to know about its instance.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneFacts {
    pub name: String,
    /// The script names chart points that "Reset points" can ask for again.
    pub has_points: bool,
    pub visible: bool,
    pub order: VisualOrder,
}

/// What a legend row's menu needs to know about its indicator.
#[derive(Clone, Debug, PartialEq)]
pub struct IndicatorFacts {
    pub visible: bool,
    /// A script still waiting for its inputs: it can only be taken off.
    pub pending: bool,
    pub has_settings: bool,
    /// The period of the EMA, whose row offers the others.
    pub ema_period: Option<usize>,
    /// Where an overlay script sits against the candles; `None` for anything else.
    pub order: Option<VisualOrder>,
    pub has_points: bool,
    /// It came from a saved script the editor can open.
    pub has_source: bool,
}

/// What an order pill's menu needs to know about its order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OrderFacts {
    /// Still working: a filled or cancelled order cannot be cancelled.
    pub cancelable: bool,
}

/// The chart's current state, for labels and eligibility.
#[derive(Clone, Debug)]
pub struct Facts {
    pub price_format: PriceFormat,
    /// The chart's last price (replay-cut), what a pending order is placed relative to.
    pub last_price: Option<f64>,
    /// The instrument's price step; the market is "at" a price within half of it.
    pub tick: f64,
    pub replay: bool,
    pub alerts_supported: bool,
    pub paper: PaperAccess,
    /// Live trading at a broker, when one is the active venue (then paper entries are not offered).
    pub live: Option<LiveFacts>,
    /// The ticket's default quantity text, empty when it has none (never assumed to be 1).
    pub quantity: String,
    /// The chart's market is a stock with financials to show.
    pub financials: bool,
    /// Drawings a Remove would delete (the user's, not the ruler).
    pub drawings: usize,
    /// Applied built-in indicators plus script instances.
    pub indicators: usize,
    /// Whether a valid drawing copy is waiting to be pasted.
    pub clipboard: bool,
    pub time_locked: bool,
    pub table_open: bool,
    pub tree_open: bool,
    pub stats_open: bool,
    /// The chart's price-scale mode, which the price-axis menu marks.
    pub scale_mode: PriceScaleMode,
    pub scale_inverted: bool,
    /// Whether the price axis fits the data to the screen (no pinned or stretched range).
    pub scale_auto: bool,
    /// The hours the chart shows.
    pub session: SessionMode,
    /// The hours its market offers at its timeframe, empty where there is no choice.
    pub sessions: &'static [SessionMode],
    /// Of those, the ones the chart's own provider has; picking another moves it to Alpaca.
    pub own_sessions: &'static [SessionMode],
    /// Whether the chart has bars that close on a clock (see `countdown::eligible`); the menu
    /// entry is offered greyed out where it has none.
    pub bar_countdown_eligible: bool,
    pub templates: Vec<TemplateRow>,
    pub pane: Option<PaneFacts>,
    pub indicator: Option<IndicatorFacts>,
    /// The chart's canvas, whose switches the status line and price-axis menus mark.
    pub canvas: ChartCanvas,
    pub alert: Option<AlertState>,
    pub order: Option<OrderFacts>,
    /// The tab has other charts, so this one may be removed.
    pub can_remove: bool,
    /// A tab may hold a second one of this chart (not of a card or a CoinMarketCap gauge).
    pub can_duplicate: bool,
}

impl Default for Facts {
    fn default() -> Self {
        Self {
            price_format: PriceFormat::AUTO,
            last_price: None,
            tick: 0.0,
            replay: false,
            alerts_supported: true,
            paper: PaperAccess::Available,
            live: None,
            quantity: String::new(),
            financials: false,
            drawings: 0,
            indicators: 0,
            clipboard: false,
            time_locked: false,
            table_open: false,
            tree_open: false,
            stats_open: false,
            scale_mode: PriceScaleMode::Regular,
            scale_inverted: false,
            scale_auto: true,
            session: SessionMode::Regular,
            sessions: &[],
            own_sessions: &[],
            bar_countdown_eligible: true,
            templates: Vec::new(),
            pane: None,
            indicator: None,
            canvas: ChartCanvas::default(),
            alert: None,
            order: None,
            can_remove: false,
            can_duplicate: true,
        }
    }
}

/// Which keyboard shortcut an entry shows; the UI turns it into the platform's label from the
/// shortcut table, so a hint is only ever printed for a binding that exists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hint {
    Paste,
    ResetView,
    InvertScale,
    AddAlert,
    BuyLimit,
    SellLimit,
    AddOrder,
    HorizontalLine,
}

/// What choosing an entry asks the workspace to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    CopyPrice,
    Paste,
    DuplicateChart,
    RemoveChart,
    AddAlert,
    /// A horizontal line at the clicked value.
    DrawHorizontalLine,
    QuickOrder(QuickOrder),
    AddOrder,
    /// Open the live order ticket at a broker, filled in from the click.
    LiveOrder(LiveOrderRequest),
    ToggleTimeLock,
    ToggleTable,
    ToggleObjectTree,
    ToggleSessionStats,
    ApplyTemplate(u64),
    SaveTemplate,
    ManageTemplates,
    ResetTemplate,
    RemoveDrawings,
    RemoveIndicators,
    OpenSettings,
    /// Turn the price scale's autoscale off, pinning the range shown, or back on.
    ToggleAutoScale,
    /// Fit the automatic price range to the main series alone, or to every indicator too.
    ToggleScaleChartOnly,
    SetScaleMode(PriceScaleMode),
    /// Turn the price scale over (prices grow downward), or back.
    ToggleInvertedScale,
    SetSession(SessionMode),
    ToggleBarCountdown,
    /// Show or hide the last price's tag on the axis, and its line across the plot.
    ToggleLastPriceLabel,
    ToggleLastPriceLine,
    /// Show the stock's financials window.
    OpenFinancials,
    ResetChartView,
    PaneSettings(u64),
    /// Ask for every point of a pane's script again.
    PaneResetPoints(u64),
    PaneToggle(u64),
    PaneRemove(u64),
    PaneOrder(u64, VisualOrder),
    OpenPineStudio,
    ToggleStatus(StatusItem),
    OpenStatusSettings,
    ToggleIndicator(IndicatorKey),
    RemoveIndicator(IndicatorKey),
    IndicatorSettings(IndicatorKey),
    /// Open the saved script an instance came from in the editor.
    IndicatorSource(u64),
    EmaPeriod(usize),
    /// Open the Pine logs pane on this script.
    PineLogs(u64),
    /// Create an independent alert from this applied script.
    AddPineAlert(u64),
    EditAlert(AlertId),
    ToggleAlert(AlertId),
    DeleteAlert(AlertId),
    CancelOrder(u64),
    ClosePosition(String),
    /// Open the portfolio transaction editor at the clicked time and price; the user reviews and
    /// saves, nothing is committed here.
    RecordManualTransaction(ManualTransactionRequest),
    ShowPaperPanel,
}

/// The glyph of a row that cannot be told from its command (a submenu has none).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Glyph {
    Template,
    Layers,
    Pause,
    Play,
    Hours,
}

/// One row of a menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// What it does; `None` on a row that only opens its submenu.
    pub command: Option<Command>,
    pub label: String,
    pub hint: Option<Hint>,
    /// Greyed out; the reason is the tooltip and the screen reader's description.
    pub disabled: Option<&'static str>,
    pub checked: bool,
    /// The current choice of its group (the applied template): marked at the trailing edge.
    pub current: bool,
    pub glyph: Option<Glyph>,
    pub destructive: bool,
    pub children: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Item(Item),
    Separator,
    /// A small label over the rows that follow; not a row.
    Heading(String),
}

impl Item {
    fn new(command: Command, label: impl Into<String>) -> Self {
        Self {
            command: Some(command),
            label: label.into(),
            hint: None,
            disabled: None,
            checked: false,
            current: false,
            glyph: None,
            destructive: false,
            children: Vec::new(),
        }
    }

    fn submenu(label: impl Into<String>, children: Vec<Entry>) -> Self {
        Self {
            command: None,
            label: label.into(),
            hint: None,
            disabled: None,
            checked: false,
            current: false,
            glyph: None,
            destructive: false,
            children,
        }
    }

    fn hint(mut self, hint: Hint) -> Self {
        self.hint = Some(hint);
        self
    }

    fn disabled_unless(mut self, enabled: bool, reason: &'static str) -> Self {
        if !enabled {
            self.disabled = Some(reason);
        }
        self
    }

    fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    fn glyph(mut self, glyph: Glyph) -> Self {
        self.glyph = Some(glyph);
        self
    }

    fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    pub fn is_enabled(&self) -> bool {
        self.disabled.is_none()
    }
}

impl Entry {
    fn item(item: Item) -> Self {
        Self::Item(item)
    }
}

// The reasons a row is greyed out. Functions, not constants, because they are put in the language
// in use when the menu is built.
pub fn titles_off() -> &'static str {
    tr!("Turn on Indicator titles to show inputs.")
}

pub fn in_replay() -> &'static str {
    tr!("Not available during replay")
}

fn no_bar_countdown() -> &'static str {
    tr!("This chart has no bars that close on a clock")
}

fn no_price() -> &'static str {
    tr!("No price at this point")
}

fn no_market() -> &'static str {
    tr!("Price is at the market")
}

fn nothing_to_paste() -> &'static str {
    tr!("No copied drawings to paste")
}

fn nothing_to_remove() -> &'static str {
    tr!("Nothing to remove")
}

fn order_not_working() -> &'static str {
    tr!("The order is no longer working")
}

// MARK: Labels

pub fn remove_drawings_label(count: usize) -> String {
    if count == 0 {
        tr!("Remove drawings").to_owned()
    } else {
        tr_n!(count, "Remove {count} drawing", "Remove {count} drawings")
    }
}

pub fn remove_indicators_label(count: usize) -> String {
    if count == 0 {
        tr!("Remove indicators").to_owned()
    } else {
        tr_n!(
            count,
            "Remove {count} indicator",
            "Remove {count} indicators"
        )
    }
}

/// A quick order's menu row: "Sell 0.5 BTC @ 70,000.00 limit". The quantity, when there is one,
/// carries its own trailing space.
fn quick_order_label(order: QuickOrder, quantity: &str, symbol: &str, price: &str) -> String {
    match (order.side, order.kind) {
        (PaperOrderSide::Sell, PaperOrderType::Limit) => tr!(
            "Sell {quantity}{symbol} @ {price} limit",
            quantity = quantity,
            symbol = symbol,
            price = price
        ),
        (PaperOrderSide::Buy, PaperOrderType::Stop) => tr!(
            "Buy {quantity}{symbol} @ {price} stop",
            quantity = quantity,
            symbol = symbol,
            price = price
        ),
        (PaperOrderSide::Buy, PaperOrderType::Limit) => tr!(
            "Buy {quantity}{symbol} @ {price} limit",
            quantity = quantity,
            symbol = symbol,
            price = price
        ),
        (PaperOrderSide::Sell, PaperOrderType::Stop) => tr!(
            "Sell {quantity}{symbol} @ {price} stop",
            quantity = quantity,
            symbol = symbol,
            price = price
        ),
        (PaperOrderSide::Buy, PaperOrderType::StopLimit) => tr!(
            "Buy {quantity}{symbol} @ {price} stop limit",
            quantity = quantity,
            symbol = symbol,
            price = price
        ),
        (PaperOrderSide::Sell, PaperOrderType::StopLimit) => tr!(
            "Sell {quantity}{symbol} @ {price} stop limit",
            quantity = quantity,
            symbol = symbol,
            price = price
        ),
        (PaperOrderSide::Buy, PaperOrderType::Market) => tr!(
            "Buy {quantity}{symbol} @ {price} market",
            quantity = quantity,
            symbol = symbol,
            price = price
        ),
        (PaperOrderSide::Sell, PaperOrderType::Market) => tr!(
            "Sell {quantity}{symbol} @ {price} market",
            quantity = quantity,
            symbol = symbol,
            price = price
        ),
    }
}

/// The greyed row shown while no order is suggested: "Sell BTC limit".
fn idle_order_label(order: QuickOrder, symbol: &str) -> String {
    match order.side {
        PaperOrderSide::Sell => tr!("Sell {symbol} limit", symbol = symbol),
        PaperOrderSide::Buy => tr!("Buy {symbol} stop", symbol = symbol),
    }
}

// MARK: Order suggestions

/// The pending orders a price suggests, relative to the market. Above the market a sell limit
/// takes profit and a buy stop breaks out; below it a buy limit buys the dip and a sell stop
/// cuts a loss. At the market (within half a tick) a pending order would fill at once, so none
/// is suggested.
pub fn suggest_orders(clicked: f64, last: f64, tick: f64) -> Option<[QuickOrder; 2]> {
    if !clicked.is_finite() || !last.is_finite() {
        return None;
    }
    let slack = if tick.is_finite() && tick > 0.0 {
        tick / 2.0
    } else {
        0.0
    };
    let gap = clicked - last;
    if gap.abs() <= slack || gap == 0.0 {
        return None;
    }
    let order = |side, kind| QuickOrder { side, kind };
    Some(if gap > 0.0 {
        [
            order(PaperOrderSide::Sell, PaperOrderType::Limit),
            order(PaperOrderSide::Buy, PaperOrderType::Stop),
        ]
    } else {
        [
            order(PaperOrderSide::Buy, PaperOrderType::Limit),
            order(PaperOrderSide::Sell, PaperOrderType::Stop),
        ]
    })
}

/// Which way the price has to travel to reach `clicked`, for an alert's default condition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AlertSide {
    Above,
    Below,
}

/// `None` when the market is not known or sits on the price, so the editor keeps its default.
pub fn alert_side(clicked: f64, last: Option<f64>) -> Option<AlertSide> {
    let last = last.filter(|last| last.is_finite())?;
    if !clicked.is_finite() || clicked == last {
        return None;
    }
    Some(if clicked > last {
        AlertSide::Above
    } else {
        AlertSide::Below
    })
}

// MARK: Menus

/// The menu for `context`, by what it landed on.
pub fn menu(context: &ChartContext, facts: &Facts) -> Vec<Entry> {
    match &context.target {
        Target::Background => background(context, facts),
        Target::PriceAxis => price_axis(facts),
        Target::TimeAxis => time_axis(facts),
        Target::Pane { instance } => pane(*instance, facts),
        Target::Indicator { key } => indicator(*key, facts),
        Target::StatusLine => status_line(facts),
        Target::Alert { id } => alert(*id, facts),
        Target::Order { id } => order(*id, facts),
        Target::Position { key } => position(key),
        Target::PriceAdd { pane } => price_add(context, facts, pane.as_ref()),
    }
}

/// Groups joined by one separator each, empty groups dropped.
fn grouped(groups: Vec<Vec<Item>>) -> Vec<Entry> {
    let mut entries = Vec::new();
    for group in groups.into_iter().filter(|group| !group.is_empty()) {
        if !entries.is_empty() {
            entries.push(Entry::Separator);
        }
        entries.extend(group.into_iter().map(Entry::item));
    }
    entries
}

/// The status line's switches, in TradingView's order.
fn status_line(facts: &Facts) -> Vec<Entry> {
    let switch = |item: StatusItem, label: &str| {
        Item::new(Command::ToggleStatus(item), label)
            .checked(facts.canvas.shows(item))
            // Only inputs are nested, under the titles.
            .disabled_unless(facts.canvas.applies(item), titles_off())
    };
    grouped(vec![
        vec![
            switch(StatusItem::ChartValues, tr!("Chart values")),
            switch(StatusItem::BarChange, tr!("Bar change values")),
        ],
        vec![
            switch(StatusItem::Titles, tr!("Indicator titles")),
            switch(StatusItem::Inputs, tr!("Indicator inputs")),
            switch(StatusItem::Values, tr!("Indicator values")),
        ],
        vec![Item::new(Command::OpenStatusSettings, tr!("Settings…"))],
    ])
}

/// The `…` menu of a legend row, in TradingView's order, with what this app can do.
fn indicator(key: IndicatorKey, facts: &Facts) -> Vec<Entry> {
    let Some(about) = &facts.indicator else {
        return Vec::new();
    };
    let remove = Item::new(Command::RemoveIndicator(key), tr!("Remove")).destructive();
    if about.pending {
        return grouped(vec![vec![remove]]);
    }
    let mut look = Vec::new();
    if let (IndicatorKey::Script(instance), Some(current)) = (key, about.order) {
        let order = |label: &str, order: VisualOrder| {
            Entry::Item(
                Item::new(Command::PaneOrder(instance, order), label).checked(current == order),
            )
        };
        look.push(
            Item::submenu(
                tr!("Visual order"),
                vec![
                    order(tr!("As the script declares"), VisualOrder::Script),
                    order(tr!("Bring to front"), VisualOrder::Front),
                    order(tr!("Send behind chart"), VisualOrder::Behind),
                ],
            )
            .glyph(Glyph::Layers),
        );
    }
    if let Some(current) = about.ema_period {
        let periods = EMA_PERIODS
            .into_iter()
            .map(|period| {
                Entry::Item(
                    Item::new(Command::EmaPeriod(period), period.to_string())
                        .checked(period == current),
                )
            })
            .collect();
        look.push(Item::submenu(tr!("EMA period"), periods));
    }
    let mut script = Vec::new();
    if let IndicatorKey::Script(instance) = key {
        if about.has_source {
            script.push(Item::new(
                Command::IndicatorSource(instance),
                tr!("Source code"),
            ));
        }
        if about.has_points {
            script.push(Item::new(
                Command::PaneResetPoints(instance),
                tr!("Reset points…"),
            ));
        }
        script.push(Item::new(
            Command::AddPineAlert(instance),
            tr!("Create Alert"),
        ));
        script.push(Item::new(Command::PineLogs(instance), tr!("Pine logs")));
    }
    let shown = Item::new(
        Command::ToggleIndicator(key),
        if about.visible {
            tr!("Hide")
        } else {
            tr!("Show")
        },
    );
    let mut last = Vec::new();
    if about.has_settings {
        last.push(Item::new(Command::IndicatorSettings(key), tr!("Settings…")));
    }
    grouped(vec![
        look,
        script,
        vec![shown, remove],
        vec![Item::new(Command::ToggleObjectTree, tr!("Object tree"))],
        last,
    ])
}

fn constructed_prices() -> &'static str {
    tr!("This chart's prices are constructed, not market prices. Use a candle or line chart.")
}

/// A live order's menu row: "Live · Buy BTC limit @ 70,000.00…". `price` is `None` for a row
/// without one (a market order, or a priced order while the clicked price is unknown).
fn live_label(
    side: degenview_brokers::Side,
    kind: TicketKind,
    symbol: &str,
    price: Option<&str>,
) -> String {
    use degenview_brokers::Side;
    match (side, kind, price) {
        (Side::Buy, TicketKind::Market, _) => {
            tr!("Live · Buy {symbol} at market…", symbol = symbol)
        }
        (Side::Sell, TicketKind::Market, _) => {
            tr!("Live · Sell {symbol} at market…", symbol = symbol)
        }
        (Side::Buy, TicketKind::Limit, Some(price)) => tr!(
            "Live · Buy {symbol} limit @ {price}…",
            symbol = symbol,
            price = price
        ),
        (Side::Buy, TicketKind::Limit, None) => {
            tr!("Live · Buy {symbol} limit…", symbol = symbol)
        }
        (Side::Sell, TicketKind::Limit, Some(price)) => tr!(
            "Live · Sell {symbol} limit @ {price}…",
            symbol = symbol,
            price = price
        ),
        (Side::Sell, TicketKind::Limit, None) => {
            tr!("Live · Sell {symbol} limit…", symbol = symbol)
        }
        (Side::Buy, TicketKind::StopLimit, Some(price)) => tr!(
            "Live · Buy {symbol} stop-limit @ {price}…",
            symbol = symbol,
            price = price
        ),
        (Side::Buy, TicketKind::StopLimit, None) => {
            tr!("Live · Buy {symbol} stop-limit…", symbol = symbol)
        }
        (Side::Sell, TicketKind::StopLimit, Some(price)) => tr!(
            "Live · Sell {symbol} stop-limit @ {price}…",
            symbol = symbol,
            price = price
        ),
        (Side::Sell, TicketKind::StopLimit, None) => {
            tr!("Live · Sell {symbol} stop-limit…", symbol = symbol)
        }
    }
}

/// The live entries: a market order and a limit and stop-limit order each way. They open the
/// ticket; none places anything. Greyed, with the reason, whenever an order could not be placed
/// from here.
fn live_items(context: &ChartContext, facts: &Facts, live: &LiveFacts) -> Vec<Item> {
    use degenview_brokers::{Side, validate::snap_to_increment};
    let symbol = &context.title;
    let shown = |price: f64| facts.price_format.format(price);
    let clicked = context.price();
    let snapped = clicked
        .zip(live.price_increment)
        .and_then(|(price, increment)| snap_to_increment(price, increment));
    let mut items = Vec::new();
    for side in [Side::Buy, Side::Sell] {
        for (kind, supported, needs_price) in [
            (TicketKind::Market, live.market, false),
            (TicketKind::Limit, live.limit, true),
            (TicketKind::StopLimit, live.stop_limit, true),
        ] {
            let price = clicked.filter(|_| needs_price).map(shown);
            let label = live_label(side, kind, symbol, price.as_deref());
            let item = Item::new(
                Command::LiveOrder(LiveOrderRequest {
                    side,
                    kind,
                    price: if needs_price { snapped } else { None },
                }),
                label,
            );
            let item = if let Some(reason) = live.unavailable {
                item.disabled_unless(false, reason.text())
            } else if facts.replay {
                item.disabled_unless(false, in_replay())
            } else if !supported {
                item.disabled_unless(false, tr!("Not available in this market."))
            } else if needs_price && live.constructed {
                item.disabled_unless(false, constructed_prices())
            } else if needs_price && snapped.is_none() {
                item.disabled_unless(false, no_price())
            } else {
                item
            };
            items.push(item);
        }
    }
    items
}

fn background(context: &ChartContext, facts: &Facts) -> Vec<Entry> {
    let price = context.price();
    let format = facts.price_format;
    let shown = |price: f64| format.format(price);

    let copy = Item::new(
        Command::CopyPrice,
        price.map_or_else(
            || tr!("Copy price").to_owned(),
            |p| tr!("Copy price {price}", price = shown(p)),
        ),
    )
    .disabled_unless(price.is_some(), no_price());
    let paste = Item::new(Command::Paste, tr!("Paste"))
        .hint(Hint::Paste)
        .disabled_unless(facts.clipboard, nothing_to_paste());

    let mut trading: Vec<Item> = alert_item(context, facts).into_iter().collect();
    trading.extend(order_items(context, facts));
    if let Some(item) = manual_transaction_item(context, facts) {
        trading.push(item);
    }

    let cursor = vec![
        Item::new(
            Command::ToggleTimeLock,
            if facts.time_locked {
                tr!("Unlock vertical cursor line")
            } else {
                tr!("Lock vertical cursor line by time")
            },
        )
        .disabled_unless(facts.time_locked || context.time_ms.is_some(), no_price()),
    ];

    let financials = facts
        .financials
        .then(|| Item::new(Command::OpenFinancials, tr!("Financials…")));
    let mut utilities = Vec::new();
    if facts.can_duplicate {
        utilities.push(Item::new(Command::DuplicateChart, tr!("Duplicate chart")));
    }
    if facts.can_remove {
        utilities.push(Item::new(Command::RemoveChart, tr!("Remove chart")));
    }
    utilities.extend([
        Item::new(Command::ToggleTable, tr!("Table view")).checked(facts.table_open),
        Item::new(Command::ToggleObjectTree, tr!("Object tree")).checked(facts.tree_open),
        Item::new(Command::ToggleSessionStats, tr!("Session statistics")).checked(facts.stats_open),
        template_submenu(facts),
    ]);
    utilities.extend(financials);
    utilities.extend(session_submenu(facts));

    let cleanup = vec![
        Item::new(
            Command::RemoveDrawings,
            remove_drawings_label(facts.drawings),
        )
        .disabled_unless(facts.drawings > 0, nothing_to_remove())
        .destructive(),
        Item::new(
            Command::RemoveIndicators,
            remove_indicators_label(facts.indicators),
        )
        .disabled_unless(facts.indicators > 0, nothing_to_remove())
        .destructive(),
    ];

    let settings = vec![Item::new(Command::OpenSettings, tr!("Settings…"))];
    grouped(vec![
        vec![reset_chart_view()],
        vec![copy, paste],
        trading,
        cursor,
        utilities,
        cleanup,
        settings,
    ])
}

/// The plus button's menu, in TradingView's order: the alert, the orders, the line. A script's pane
/// has only the line, at its own value.
fn price_add(context: &ChartContext, facts: &Facts, pane: Option<&PaneLevel>) -> Vec<Entry> {
    let price = context.price();
    let value = pane
        .map(|pane| pane.label.clone())
        .or_else(|| price.map(|price| facts.price_format.format(price)));
    let line = value.map(|value| {
        Item::new(
            Command::DrawHorizontalLine,
            tr!("Draw horizontal line at {price}", price = value),
        )
        .hint(Hint::HorizontalLine)
    });
    let (alert, orders) = if pane.is_some() {
        (None, Vec::new())
    } else {
        (alert_item(context, facts), order_items(context, facts))
    };
    grouped(vec![
        alert.into_iter().collect(),
        orders,
        line.into_iter().collect(),
    ])
}

/// Add alert at the clicked price, where the market takes alerts.
fn alert_item(context: &ChartContext, facts: &Facts) -> Option<Item> {
    if !facts.alerts_supported {
        return None;
    }
    let price = context.price();
    let shown = |price: f64| facts.price_format.format(price);
    let symbol = &context.title;
    let label = price.map_or_else(
        || tr!("Add alert on {symbol}…", symbol = symbol),
        |p| {
            tr!(
                "Add alert on {symbol} at {price}…",
                symbol = symbol,
                price = shown(p)
            )
        },
    );
    Some(
        Item::new(Command::AddAlert, label)
            .hint(Hint::AddAlert)
            .disabled_unless(price.is_some(), no_price())
            .disabled_unless(
                price.is_none_or(|p| p > 0.0),
                labels::alert_level_above_zero(),
            )
            .disabled_unless(!facts.replay, in_replay()),
    )
}

/// Record a manual transaction at the clicked time and price: opens the portfolio editor, the
/// user reviews and saves, nothing is committed here. Greyed during replay or with no click point.
fn manual_transaction_item(context: &ChartContext, facts: &Facts) -> Option<Item> {
    let price = context.price()?;
    let time = context.time_ms?;
    let shown = |price: f64| facts.price_format.format(price);
    let label = tr!("Record manual transaction at {price}", price = shown(price));
    Some(
        Item::new(
            Command::RecordManualTransaction(ManualTransactionRequest {
                symbol: context.symbol.clone(),
                source: context.source,
                timestamp: time,
                price,
                side: PortfolioTransactionType::Buy,
                quantity: 0.0,
                fee: 0.0,
            }),
            label,
        )
        .disabled_unless(!facts.replay, in_replay()),
    )
}

/// The order entries at the clicked price: live ones at a broker, else paper ones.
fn order_items(context: &ChartContext, facts: &Facts) -> Vec<Item> {
    let price = context.price();
    let shown = |price: f64| facts.price_format.format(price);
    let symbol = &context.title;
    let mut trading = Vec::new();
    if let Some(live) = &facts.live {
        trading.extend(live_items(context, facts, live));
    } else if facts.paper != PaperAccess::Unsupported {
        let reason = facts.replay.then_some(in_replay());
        let quantity = if facts.quantity.is_empty() {
            String::new()
        } else {
            format!("{} ", facts.quantity)
        };
        let suggestions = price
            .zip(facts.last_price)
            .and_then(|(clicked, last)| suggest_orders(clicked, last, facts.tick));
        for index in 0..2 {
            let item = match (suggestions, price) {
                (Some(orders), Some(clicked)) => {
                    let order = orders[index];
                    let item = Item::new(
                        Command::QuickOrder(order),
                        quick_order_label(order, &quantity, symbol, &shown(clicked)),
                    );
                    match (order.side, order.kind) {
                        (PaperOrderSide::Buy, PaperOrderType::Limit) => item.hint(Hint::BuyLimit),
                        (PaperOrderSide::Sell, PaperOrderType::Limit) => item.hint(Hint::SellLimit),
                        _ => item,
                    }
                }
                // At the market, or no market known: the entries stay so the menu does not
                // reshuffle, greyed out with the reason.
                _ => {
                    let order = QuickOrder {
                        side: if index == 0 {
                            PaperOrderSide::Sell
                        } else {
                            PaperOrderSide::Buy
                        },
                        kind: if index == 0 {
                            PaperOrderType::Limit
                        } else {
                            PaperOrderType::Stop
                        },
                    };
                    Item::new(Command::QuickOrder(order), idle_order_label(order, symbol))
                        .disabled_unless(
                            false,
                            if price.is_some() {
                                no_market()
                            } else {
                                no_price()
                            },
                        )
                }
            };
            trading.push(match reason {
                Some(reason) => item.disabled_unless(false, reason),
                None => item,
            });
        }
        let label = price.map_or_else(
            || tr!("Add order on {symbol}…", symbol = symbol),
            |p| {
                tr!(
                    "Add order on {symbol} at {price}…",
                    symbol = symbol,
                    price = shown(p)
                )
            },
        );
        let add = Item::new(Command::AddOrder, label)
            .hint(Hint::AddOrder)
            .disabled_unless(price.is_some(), no_price());
        trading.push(match reason {
            Some(reason) => add.disabled_unless(false, reason),
            None => add,
        });
    }
    trading
}

fn template_submenu(facts: &Facts) -> Item {
    let row = |row: &TemplateRow| {
        Entry::Item(
            Item::new(Command::ApplyTemplate(row.id), row.name.clone()).current(row.current),
        )
    };
    let mut children = vec![Entry::Heading(tr!("My templates").to_owned())];
    let mut saved = facts
        .templates
        .iter()
        .filter(|row| !row.built_in)
        .peekable();
    if saved.peek().is_none() {
        let mut none = Item::new(Command::SaveTemplate, tr!("None saved yet"))
            .disabled_unless(false, tr!("Save the current look to add one"));
        none.command = None;
        children.push(Entry::Item(none));
    }
    children.extend(saved.map(row));
    let mut presets = facts.templates.iter().filter(|row| row.built_in).peekable();
    if presets.peek().is_some() {
        children.push(Entry::Separator);
        children.push(Entry::Heading(tr!("Presets").to_owned()));
        children.extend(presets.map(row));
    }
    children.push(Entry::Separator);
    children.push(Entry::Item(Item::new(
        Command::SaveTemplate,
        tr!("Save current as template…"),
    )));
    children.push(Entry::Item(Item::new(
        Command::ManageTemplates,
        tr!("Manage templates…"),
    )));
    children.push(Entry::Separator);
    children.push(Entry::Item(Item::new(
        Command::ResetTemplate,
        tr!("Reset to default"),
    )));
    Item::submenu(tr!("Chart template"), children).glyph(Glyph::Template)
}

fn price_axis(facts: &Facts) -> Vec<Entry> {
    // TradingView's order: what the range fits, then the modes.
    grouped(vec![
        vec![
            Item::new(Command::ToggleAutoScale, tr!("Auto (fits data to screen)"))
                .checked(facts.scale_auto),
            Item::new(Command::ToggleScaleChartOnly, tr!("Scale price chart only"))
                .checked(facts.canvas.scale_chart_only),
            Item::new(Command::ToggleInvertedScale, tr!("Invert scale"))
                .hint(Hint::InvertScale)
                .checked(facts.scale_inverted),
        ],
        PriceScaleMode::ALL
            .into_iter()
            .map(|mode| {
                Item::new(Command::SetScaleMode(mode), mode.label())
                    .checked(facts.scale_mode == mode)
            })
            .collect(),
        // TradingView files the price's parts under these two.
        vec![
            Item::submenu(
                tr!("Labels"),
                vec![
                    Entry::Item(
                        Item::new(Command::ToggleLastPriceLabel, tr!("Last price label"))
                            .checked(facts.canvas.last_price_label),
                    ),
                    Entry::Item(
                        Item::new(Command::ToggleBarCountdown, tr!("Countdown to bar close"))
                            .checked(facts.canvas.bar_countdown)
                            .disabled_unless(facts.bar_countdown_eligible, no_bar_countdown()),
                    ),
                ],
            ),
            Item::submenu(
                tr!("Lines"),
                vec![Entry::Item(
                    Item::new(Command::ToggleLastPriceLine, tr!("Last price line"))
                        .checked(facts.canvas.last_price_line),
                )],
            ),
        ],
    ])
}

fn reset_chart_view() -> Item {
    Item::new(Command::ResetChartView, tr!("Reset chart view")).hint(Hint::ResetView)
}

fn time_axis(facts: &Facts) -> Vec<Entry> {
    grouped(vec![
        vec![reset_chart_view()],
        session_submenu(facts).into_iter().collect(),
    ])
}

/// The hours of the day to show, on an intraday chart of a market with a choice.
fn session_submenu(facts: &Facts) -> Option<Item> {
    if facts.sessions.is_empty() {
        return None;
    }
    let rows = facts
        .sessions
        .iter()
        .map(|&session| {
            let label = labels::session_name(session);
            let label = if facts.own_sessions.contains(&session) {
                label.to_owned()
            } else {
                tr!("{session} (Alpaca)", session = label)
            };
            Entry::Item(
                Item::new(Command::SetSession(session), label).checked(facts.session == session),
            )
        })
        .collect();
    Some(Item::submenu(tr!("Trading session"), rows).glyph(Glyph::Hours))
}

fn pane(instance: u64, facts: &Facts) -> Vec<Entry> {
    let Some(pane) = &facts.pane else {
        return Vec::new();
    };
    let order = |label: &str, order: VisualOrder| {
        Entry::Item(
            Item::new(Command::PaneOrder(instance, order), label).checked(pane.order == order),
        )
    };
    let reset = pane
        .has_points
        .then(|| Item::new(Command::PaneResetPoints(instance), tr!("Reset points…")));
    let mut script = vec![
        Item::new(
            Command::PaneSettings(instance),
            tr!("{name} settings…", name = pane.name),
        ),
        Item::new(
            Command::PaneToggle(instance),
            if pane.visible {
                tr!("Hide")
            } else {
                tr!("Show")
            },
        ),
        Item::submenu(
            tr!("Visual order"),
            vec![
                order(tr!("As the script declares"), VisualOrder::Script),
                order(tr!("Bring to front"), VisualOrder::Front),
                order(tr!("Send behind chart"), VisualOrder::Behind),
            ],
        )
        .glyph(Glyph::Layers),
        Item::new(Command::AddPineAlert(instance), tr!("Create Alert")),
        Item::new(Command::PineLogs(instance), tr!("Pine logs")),
        Item::new(Command::OpenPineStudio, tr!("Open Pine Studio")),
    ];
    if let Some(reset) = reset {
        script.insert(1, reset);
    }
    grouped(vec![
        script,
        vec![Item::new(Command::PaneRemove(instance), tr!("Remove from chart")).destructive()],
    ])
}

fn alert(id: AlertId, facts: &Facts) -> Vec<Entry> {
    let Some(state) = facts.alert else {
        return Vec::new();
    };
    let toggle = match state {
        AlertState::Paused => Some((tr!("Resume alert"), Glyph::Play)),
        AlertState::Active => Some((tr!("Pause alert"), Glyph::Pause)),
        AlertState::Triggered | AlertState::Unsupported => None,
    };
    let mut first = vec![Item::new(Command::EditAlert(id), tr!("Edit alert…"))];
    if let Some((label, glyph)) = toggle {
        first.push(Item::new(Command::ToggleAlert(id), label).glyph(glyph));
    }
    grouped(vec![
        first,
        vec![Item::new(Command::DeleteAlert(id), tr!("Delete alert")).destructive()],
    ])
}

fn order(id: u64, facts: &Facts) -> Vec<Entry> {
    let Some(order) = facts.order else {
        return Vec::new();
    };
    grouped(vec![
        vec![
            Item::new(Command::CancelOrder(id), tr!("Cancel order"))
                .disabled_unless(order.cancelable, order_not_working())
                .destructive(),
        ],
        vec![Item::new(
            Command::ShowPaperPanel,
            tr!("Show in Paper panel"),
        )],
    ])
}

fn position(key: &str) -> Vec<Entry> {
    grouped(vec![
        vec![
            Item::new(
                Command::ClosePosition(key.to_owned()),
                tr!("Close position"),
            )
            .destructive(),
        ],
        vec![Item::new(
            Command::ShowPaperPanel,
            tr!("Show in Paper panel"),
        )],
    ])
}

// MARK: Validity

/// What is true of the workspace right now, for [`check`].
#[derive(Clone, Debug, Default)]
pub struct Live {
    /// The clicked chart's symbol and source, `None` when it has been closed.
    pub chart: Option<(String, DataSource)>,
    pub instances: Vec<u64>,
    /// The built-in indicators applied to it.
    pub built_ins: Vec<BuiltIn>,
    pub alerts: Vec<AlertId>,
    pub orders: Vec<u64>,
    pub positions: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stale {
    ChartClosed,
    ChartChanged,
    TargetGone,
}

impl Stale {
    pub fn message(self) -> &'static str {
        match self {
            Self::ChartClosed => tr!("That chart was closed, so nothing was changed."),
            Self::ChartChanged => {
                tr!("The chart changed while the menu was open, so nothing was done.")
            }
            Self::TargetGone => tr!("That item is gone, so nothing was changed."),
        }
    }
}

/// Whether the snapshot still describes the chart: it exists, still shows the same market, and
/// what the menu was opened on is still there.
pub fn check(context: &ChartContext, live: &Live) -> Result<(), Stale> {
    let Some((symbol, source)) = &live.chart else {
        return Err(Stale::ChartClosed);
    };
    if *symbol != context.symbol || *source != context.source {
        return Err(Stale::ChartChanged);
    }
    let present = match &context.target {
        Target::Background | Target::PriceAxis | Target::TimeAxis | Target::StatusLine => true,
        Target::Pane { instance } => live.instances.contains(instance),
        Target::Indicator { key } => match key {
            IndicatorKey::BuiltIn(kind) => live.built_ins.contains(kind),
            IndicatorKey::Script(instance) => live.instances.contains(instance),
        },
        Target::Alert { id } => live.alerts.contains(id),
        Target::Order { id } => live.orders.contains(id),
        Target::Position { key } => live.positions.contains(key),
        Target::PriceAdd { pane } => pane
            .as_ref()
            .is_none_or(|pane| live.instances.contains(&pane.instance)),
    };
    if present {
        Ok(())
    } else {
        Err(Stale::TargetGone)
    }
}

#[cfg(test)]
mod tests;
