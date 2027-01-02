//! A chart card: one chart's state and how it is drawn. The card's state and the small shared
//! helpers live here; the children split the rest by concern, among them the header (`header`),
//! the plot's frame (`body`, `frame`), the layers under the crosshair (`paint`), the crosshair and
//! its readout (`crosshair`), the price scale (`price_scale`), what a frame shows (`view`) and the
//! Pine scripts on the chart (`scripts`).

use crate::host::pine::chart::{
    ChartFrame, ChartRuns, InstanceStatus, PineLogs, RunRevision, Series,
};
use crate::host::pine::declaration::{Declarations, ScriptDeclaration};
use crate::i18n::tr;
use crate::model::IndicatorKey;
use crate::model::chart;
use crate::model::chart::canvas::{PaneSpec, Window};
use crate::model::chart::countdown::Countdown;
use crate::model::chart::kind::{ChartStyle, ChartType, DataClass};
use crate::model::chart::moment_format;
use crate::model::chart::price_scale::{PriceScaleMode, ScalePick};
use crate::model::chart::sync::BarPeriod;
use crate::model::chart::synthetic::{BarShape, Construction, SyntheticBar, SyntheticSeries};
use crate::model::chart::viewport::{
    BarAxis, BarWidths, ChartViewport, PriceRange, SavedViewport, VerticalViewport,
};
use crate::model::paper::PaperOrderSide;
use crate::model::pine::instance::{PineInstance, VisualOrder};
use crate::model::{
    Anchor, BollingerSeries, ChartAppearance, IndicatorCache, IndicatorConfig, IndicatorSeries,
    PriceFormat,
};
use crate::service::provider_message;
use crate::ui::alert::lines;
use crate::ui::chart::buttons::{self, PaneAction};
use crate::ui::chart::canvas::{self, CanvasStyle};
use crate::ui::chart::indicator_action;
use crate::ui::chart::price_text;
use crate::ui::chart::scale_menu;
use crate::ui::chart::series::{self, SeriesFrame};
use crate::ui::chart::session_menu;
use crate::ui::drawing::layer::{DrawingFrame, DrawingLayer, Pass, Projection, TextMeasure};
use crate::ui::drawing::render::TimeIndex;
use crate::ui::paper::chart_trading::{self, PaperCardState};
use crate::ui::pine::chart_render::{self, HoverTarget, PineLayer};
use crate::ui::pine::geometry::{OverlayExtent, VisibleBars, overlay_extent, script_future_bars};
use crate::ui::replay::overlay::{self, ReplayChartFrame};
use crate::ui::theme;
use degenview_market::error::ProviderError;
use degenview_market::venue::search::StockListing;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::quote::{ExtendedQuote, ExtendedSession};
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, PmSeries, Timeframe};
use degenview_pine::compiler::program::ChartTheme;
use degenview_pine::compiler::program::{InputValue, SymbolInfo, VisualOutput};
use degenview_pine::outputs::style_overrides::StyleRow;
use degenview_pine::syntax::token::Diagnostic;
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Vec2,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

/// The least the price axis is wide, for a chart whose labels are short.
const PRICE_AXIS_WIDTH: f32 = 44.0;
/// The header's height: one row, the name and what follows it. The header is drawn over the top of
/// the plot (`set_top_inset`), which reaches the card's top edge.
pub const HEADER_HEIGHT: f32 = 30.0;
/// Its height with a second row: the bar's change, where the title's row has no room for it.
const HEADER_TWO_ROWS: f32 = 45.0;
/// A plot shorter than this is not drawn: only the time axis stays.
const MIN_PLOT_HEIGHT: f32 = 16.0;
/// How many screens from the oldest bar held the view asks for an older page.
const NEAR_OLDEST_SCREENS: usize = 2;

fn current_time_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as i64)
}

/// The header change uses the same candle window as the plot, including pan and zoom: the price
/// change (last close less first) and the percent.
fn visible_price_move(
    candles: &[Kline],
    visible_count: usize,
    right_offset: f64,
    reserved: usize,
    widths: Option<&BarWidths>,
) -> Option<(f64, f64)> {
    let window = chart::canvas::visible_window_of(
        candles.len(),
        visible_count,
        right_offset,
        reserved,
        widths,
    );
    let visible = candles.get(window.start..window.end)?;
    let (Some(first), Some(last)) = (visible.first(), visible.last()) else {
        return None;
    };
    if visible.len() < 2 || first.close == 0.0 {
        return None;
    }
    let amount = last.close - first.close;
    let percent = amount / first.close.abs() * 100.0;
    (amount.is_finite() && percent.is_finite()).then_some((amount, percent))
}

/// Signals a chart card emits while it is being drawn. The owning workspace
/// applies them after the frame, so rendering never mutates layout mid-pass.
#[derive(Clone, Debug, Default)]
pub struct ChartCardAction {
    pub focus_requested: bool,
    pub settings_requested: bool,
    /// CoinMarketCap charts have no settings sheet, so removal lives in the header.
    pub remove_requested: bool,
    /// A header SELL / BUY pill was clicked: open the order ticket on that side.
    pub quick_trade: Option<PaperOrderSide>,
    /// A live SELL / BUY pill was pressed: open the live ticket on that side.
    pub live_trade: Option<degenview_brokers::Side>,
    pub toggle_favorite: bool,
    pub watchlist_change: Option<(u64, bool)>,
}

pub struct WatchlistMembership {
    pub id: u64,
    pub name: String,
    pub contains_market: bool,
}

/// The shared crosshair a tab draws across all its charts: the owner follows the pointer, every
/// other chart puts its column at the same instant and its horizontal line at the shared price,
/// each on its own scales.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrosshairInfo {
    /// The pointer is on the overlay card, not the plot: the bar stays where it was and only the
    /// readouts are drawn (no lines, no tags).
    pub frozen: bool,
    pub owner_id: u64,
    /// Where the pointer is on the owner's plot, as a share of its width; the column stands in
    /// the middle of the slot under it. Only the owner reads it: another chart's plot has other bars under that share.
    pub x_fraction: f64,
    /// The period of the bar under the pointer (see `ChartCard::shared_period`), by which every
    /// other chart places its column.
    pub time: Option<BarPeriod>,
    /// What the pointer is level with: a price, which every chart draws on its own scale, or a
    /// value in the pane of the script instance `id`, which only the chart the pointer is over
    /// draws.
    pub level: Option<HoverLevel>,
}

/// The value the pointer is level with, and the scale it is read on. The price chart and each
/// script pane under it share the time axis, but each has a value scale of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HoverLevel {
    /// A price on the price plot.
    Price(f64),
    /// A value in the pane of the script instance `id`.
    Pane { id: u64, value: f64 },
}

use bar_colors::BarColors;
pub use context::ContextRequest;
use crosshair::{CrosshairBars, READOUT_MARGIN, READOUT_PAD, READOUT_ROW_GAP};
pub use error_state::ErrorAction;
#[cfg(test)]
pub use error_state::has_settings_page;
pub use events::NewsRequest;
use legend_change::BarChange;
use live_overlays::LiveOverlays;
use overlays::TagBand;
use paint::VolumeBars;
pub use plot_map::PlotMap;
pub use plus_button::{PlusButton, PlusSpot};
pub use points::{PendingScript, PickView, PointMove, SetupEvent, SetupView};
use press_claim::PressClaim;
use price_scale::tick_step;
pub(in crate::ui) use price_scale::{AxisTicks, PriceScale};
use scripts::{
    draw_script_pane, own_scale, pane_labels, pane_price_format, pane_tag_label,
    readable_pane_scale,
};
pub use snapshot::{FrozenOutputs, SnapshotError, SnapshotFrame, SnapshotGeometry, SnapshotInput};
use time_axis::{TimeAxisCache, TimeLabel};
#[cfg(test)]
use view::Probe;
pub use view::ViewGeometry;
use view::{Framing, View};

/// What a chart reports back while drawing, plus whether its plot was clicked.
#[derive(Clone, Debug, Default)]
pub struct ChartPointer {
    /// A right-click the chart's menu should answer (a drawing's own menu answers its clicks).
    pub context: Option<ContextRequest>,
    pub clicked: bool,
    /// Where the pointer is across the plot's width: on the price plot or a script pane under it.
    pub hover_x_fraction: Option<f64>,
    /// The time (ms) under the pointer, on a chart whose slots are time.
    pub hover_time: Option<BarPeriod>,
    /// What the pointer is level with: on the price plot, or in a script pane that has a scale.
    pub hover_level: Option<HoverLevel>,
    /// The time and price under the pointer on the price plot, through the chart's own projection.
    pub hover_anchor: Option<Anchor>,
    /// The chart's plot area, once allocated.
    pub rect: Option<Rect>,
    /// What a control on the overlay card or the indicator legend asked for.
    pub overlay_action: Option<indicator_action::Action>,
    /// What a button of the error card, shown where candles would be, asked for.
    pub error_action: Option<ErrorAction>,
    /// The pointer is on a control drawn over the plot (a header button, the legend, the overlay
    /// card, the navigation or pane buttons), which takes it from the plot.
    pub on_control: bool,
}

impl ChartPointer {
    /// The crosshair the pointer leaves on chart `owner_id`, for the next frame to draw: where it
    /// is across the plot, the bar's period and what it is level with. None off the plot.
    pub fn crosshair(&self, owner_id: u64) -> Option<CrosshairInfo> {
        self.hover_x_fraction.map(|x_fraction| CrosshairInfo {
            frozen: false,
            owner_id,
            x_fraction,
            time: self.hover_time,
            level: self.hover_level,
        })
    }

    /// The crosshair as it stays while the pointer is on a control over chart `chart_id`'s plot:
    /// where it was, drawn as readouts only, so those do not jump to the last bar. Only the chart
    /// that owned `previous` keeps it.
    pub fn held_crosshair(
        &self,
        previous: Option<CrosshairInfo>,
        chart_id: u64,
    ) -> Option<CrosshairInfo> {
        previous
            .filter(|crosshair| self.on_control && crosshair.owner_id == chart_id)
            .map(|crosshair| CrosshairInfo {
                frozen: true,
                ..crosshair
            })
    }
}

/// `label` cut to `max` characters, with an ellipsis when it was longer.
fn truncated(label: &str, max: usize) -> String {
    if label.chars().count() <= max {
        label.to_owned()
    } else {
        let cut: String = label.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

/// What the warning pill says: rate limits get their own wording, `detailed` appends the error.
fn refresh_warning_text(error: &ProviderError, source: DataSource, detailed: bool) -> String {
    if error.is_rate_limited() {
        tr!(
            "{source} rate limit reached · showing the last result",
            source = source.display_name()
        )
    } else if detailed {
        tr!(
            "Couldn't refresh · showing the last result ({error})",
            error = provider_message::message(error)
        )
    } else {
        tr!("Couldn't refresh · showing the last result").to_owned()
    }
}

/// A pill along the bottom of the chart saying the latest refresh failed.
fn refresh_warning(ui: &egui::Ui, rect: Rect, error: &ProviderError, source: DataSource) {
    // The detailed wording first, then the short one if the card is too narrow for it.
    let layout = |text: String| {
        ui.painter()
            .layout_no_wrap(text, FontId::proportional(10.5), theme::text_primary())
    };
    let mut galley = layout(refresh_warning_text(error, source, true));
    if galley.size().x + 26.0 > rect.width() - 16.0 {
        galley = layout(refresh_warning_text(error, source, false));
    }
    let size = galley.size() + Vec2::new(26.0, 8.0);
    if size.x > rect.width() - 16.0 {
        return;
    }
    let pill = Rect::from_center_size(
        Pos2::new(rect.center().x, rect.max.y - size.y / 2.0 - 8.0),
        size,
    );
    let painter = ui.painter();
    painter.rect_filled(pill, size.y / 2.0, theme::chrome());
    painter.rect_stroke(
        pill,
        size.y / 2.0,
        Stroke::new(1.0, theme::down().gamma_multiply(0.6)),
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(
        pill.left_center() + Vec2::new(11.0, 0.0),
        3.0,
        theme::down(),
    );
    painter.galley(
        pill.left_center() + Vec2::new(20.0, -galley.size().y / 2.0),
        galley,
        theme::text_primary(),
    );
}

/// Line colors for the choices of a multi-choice prediction market, in the order they were ticked.
const SERIES_PALETTE: [Color32; 7] = [
    Color32::from_rgb(10, 132, 255),
    Color32::from_rgb(255, 159, 10),
    Color32::from_rgb(191, 90, 242),
    Color32::from_rgb(48, 209, 88),
    Color32::from_rgb(255, 69, 58),
    Color32::from_rgb(100, 210, 255),
    Color32::from_rgb(255, 55, 95),
];
/// Room between the labels at the ends of the lines, and the longest one drawn.
const SERIES_LABEL_GAP: f32 = 13.0;
const SERIES_LABEL_CHARS: usize = 24;

/// One choice of a prediction market, drawn as a line over the chart.
pub struct SeriesLine {
    pub label: String,
    pub color: Color32,
    pub candles: Vec<Kline>,
}

impl SeriesLine {
    /// The lines for `choices`, colored by their place among them; a choice with no history is
    /// left out.
    pub fn build(choices: &[PmSeries], histories: Vec<(String, Vec<Kline>)>) -> Vec<Self> {
        let mut histories: HashMap<String, Vec<Kline>> = histories.into_iter().collect();
        choices
            .iter()
            .enumerate()
            .filter_map(|(index, choice)| {
                let candles = histories
                    .remove(&choice.token_id)
                    .filter(|candles| !candles.is_empty())?;
                Some(Self {
                    label: choice.label.clone(),
                    color: SERIES_PALETTE[index % SERIES_PALETTE.len()],
                    candles,
                })
            })
            .collect()
    }
}

/// A replay that starts before all the candles a chart holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplayGap {
    /// Older candles are being fetched.
    Loading,
    /// The market or the chart's history does not reach that far.
    Unavailable,
}

pub struct ChartCard {
    /// The places the market last drawn is quoted in (`DataSource::quoted_decimals`).
    quoted_decimals: Option<u8>,
    /// Whether the market last drawn is written in units (`DataSource::quoted_in_units`).
    quoted_in_units: bool,
    /// What one point of the market last drawn is worth (`DataSource::money_point_value`), which
    /// a position drawing sizes by.
    money_point_value: f64,
    appearance: ChartAppearance,
    /// Where the plot area was drawn at the last frame, in window points: what a snapshot is the
    /// size of, and what Select portion maps a selection from.
    body_rect: Rect,
    /// How wide the price axis was at the last frame, in points (0 while no plot is drawn): the
    /// header, drawn after the body over the plot, keeps its trade pills left of the axis.
    axis_width: f32,
    /// The change the header names beside the title, set by the live frame alone: a snapshot
    /// paints through the same painter and must leave it be.
    bar_change: Option<BarChange>,
    /// How much of the plot's top the header covers: the price scale starts below it, and what
    /// anchors to the plot's top (readouts, tags) sits under it. A snapshot has no header.
    top_inset: f32,
    /// The header offers to remove the card: it is not the only one in its grid.
    closable: bool,
    /// Pine Studio's preview: its header has nothing that acts on a workspace (no drag handle, no
    /// watchlist star), and its market title opens the market picker.
    preview: bool,
    /// How far down the last frame's status line and legend reached.
    readouts_bottom: std::cell::Cell<f32>,
    /// Whether the header last drawn needed a second row.
    header_wraps: std::cell::Cell<bool>,
    /// Where the header's buttons stood when it was last drawn; it is drawn over the plot.
    header_controls: std::cell::RefCell<Vec<Rect>>,
    /// Where the navigation and pane buttons stand on the plot this frame.
    plot_controls: Vec<Rect>,
    /// The plus button on the crosshair's level, as last painted.
    plus: Option<PlusButton>,
    /// The level of the plus button whose menu is up.
    plus_held: Option<PlusSpot>,
    plus_press: PressClaim,
    /// A human-readable title shown instead of an opaque provider id.
    title: Option<String>,
    /// The choices of a multi-choice prediction market; empty for every other chart.
    series: Vec<SeriesLine>,
    /// During replay, the last time the lines may reach.
    series_cutoff: Option<i64>,
    /// During replay, when the replayed bar is over: compared markets show nothing that had not
    /// happened by then.
    replay_end: Option<i64>,
    /// Why a replay leaves the plot with nothing, to say so in its place.
    replay_gap: Option<ReplayGap>,
    /// The dividends and splits of the stock shown, handed in by the workspace.
    actions: Option<Arc<degenview_fundamentals::CorporateActions>>,
    /// The stock's company and filings, and the results releases worked out from them once.
    company: Option<Arc<degenview_fundamentals::CompanyFilings>>,
    results: Vec<degenview_fundamentals::ResultsRelease>,
    /// The economic releases of every economy, and the ones this market's chart marks. Set each
    /// frame.
    releases: Option<std::sync::Arc<Vec<degenview_calendar::EconomicEvent>>>,
    release_countries: Vec<&'static str>,
    /// The newest story about the market, where this chart marks it. Set each frame.
    latest_news: Option<degenview_market_core::news::Article>,
    /// What the news marker's popover asked for.
    news_requested: Option<events::NewsRequest>,
    /// A marker's menu asked for the Events page of the settings.
    events_settings_requested: bool,
    /// Whether this chart has the "Go to" button: the workspace's charts do, a preview does not.
    offers_go_to: bool,
    /// The "Go to" button was clicked, until the workspace reads it.
    go_to_requested: bool,
    /// A jump refitted a price scale the user had placed: the next frame places it again, on
    /// what it then draws.
    pin_prices: bool,
    /// The day a marker's popover asked to see the calendar at, until the workspace reads it.
    calendar_requested: Option<i64>,
    /// The event marker a click pinned open. View state, not saved.
    event_pin: Option<crate::model::chart::events::MarkerKey>,
    /// Where the event markers were at the last frame: a press there is a marker's, not the
    /// chart's.
    event_hits: Vec<Rect>,
    marker_press: PressClaim,
    /// What an event popover's button asked the Financials window for, until the workspace takes
    /// it.
    financials_requested: Option<crate::ui::fundamentals::financials::Place>,
    /// The markets compared on this chart: their configuration and candles, handed in by the
    /// workspace. Drawn under the main series on the chart's own time axis.
    overlay: overlays::OverlayState,
    /// What part of the chart is on screen: the one place every pan, zoom and scale gesture
    /// writes and every painter reads.
    viewport: ChartViewport,
    /// The drag in progress, if one began on this chart.
    gesture: Option<navigation::ActiveGesture>,
    /// Whether the view reached the oldest bar the chart holds, so older ones are wanted.
    near_oldest: bool,
    /// The bars at the last frame: how far the newest one has moved since is how far a view that
    /// does not show it has to move to stay on the same bars.
    bars_seen: Option<navigation::BarsSeen>,
    /// The horizontal viewport as this frame's input found it, to tell what the user changed.
    sync_baseline: Option<crate::model::chart::viewport::HorizontalViewport>,
    /// What the user's navigation changed this frame, for the workspace to hand to linked charts.
    sync_change: Option<crate::model::chart::sync::HorizontalChange>,
    /// Where the plot last drawn lay, for [`Self::plot_map`].
    drawn: Option<ViewGeometry>,
    /// What the last frame drew, for the tests that drive the chart by pointer.
    #[cfg(test)]
    probe: Option<Probe>,
    /// What the overlay scripts need beyond the candles: slots past the last bar and prices the
    /// scale must reach. Set each frame before the view is built.
    script_extent: OverlayExtent,
    layer: DrawingLayer,
    /// Paper-trading inputs and outputs for this card; the workspace fills and drains it.
    pub paper: PaperCardState,
    /// Live trading at a broker: the header pills and the lines of working orders.
    pub live: crate::ui::broker::chart_trading::BrokerCardState,
    /// The Pine scripts applied to this chart, in order. Overlay scripts draw over the candles;
    /// the others share a pane under them.
    instances: Vec<PineInstance>,
    /// The preview's input overrides, kept here so they reach an instance made after they were set
    /// (the Pine Studio sets a script's saved inputs before its source arrives).
    preview_inputs: HashMap<String, InputValue>,
    /// The instances' runs: the latest output, failure and logs of each, run in the background.
    pine: ChartRuns,
    /// The last output each script pane drew while its script was shown, by instance id. A hidden
    /// script does not run, but its pane keeps the scale its drawings are laid on, so they stay
    /// where they were drawn (TradingView keeps drawing them).
    pane_scales: HashMap<u64, Arc<VisualOutput>>,
    /// What a click on a candle is for while the chart is in "click a candle" mode.
    pick_kind: overlay::PickKind,
    /// The bars a price-based chart type constructed from the candles, kept until the candles or
    /// the construction change. Restyling never rebuilds it.
    constructed: Option<Arc<ConstructedSeries>>,
    /// The workspace's timeframe, for the watermark.
    timeframe: Option<Timeframe>,
    /// Whether the market has volume at the timeframe asked for
    /// ([`DataSource::provides_volume`]), told by the fetch that asks.
    market_volume: bool,
    /// The user's series on the chart has had nothing new for longer than it says it may.
    stale: bool,
    /// The bars weighed for the time axis and the labels picked at the zooms seen lately.
    time_axis: std::sync::Mutex<TimeAxisCache>,
    /// The width table of the bars measured last (Volume Candles), shared by every pass that
    /// measures them.
    width_cache: width_cache::WidthCache,
    /// The built-in indicators of the bars last painted. Behind a lock for painting, which only
    /// reads the card.
    indicator_cache: std::sync::Mutex<IndicatorCache>,
    /// The time the forming bar has left, which the workspace works out each frame from the
    /// chart's data and the clock. The card draws it and never looks at either.
    countdown: Option<Countdown>,
    /// Whether the chart's price scale grows downward. The workspace pushes it each frame
    /// ([`Self::set_scale_inverted`]); a chart's own state, never a template's.
    scale_inverted: bool,
    /// Whether the price axis automatically fits the data to the screen (TradingView's "Auto").
    /// The persisted user preference; `prices_fit_screen()` additionally requires the viewport to
    /// be in its default state (no pinned range, no stretch).
    price_autoscale: bool,
    /// The extended-hours price of a stock, which the workspace reads from the quote book.
    /// Drawn as a second price tag; not part of a replayed chart.
    extended: Option<ExtendedQuote>,
    /// What a stock is listed as (company, exchange), which the workspace reads from its listing
    /// book. Names the market in the header, as TradingView does.
    listing: Option<StockListing>,
    /// The script pane that fills the chart, if one does. View state, not saved.
    maximized_pane: Option<u64>,
    /// The scripts that had a pane at the last frame, top to bottom.
    pane_ids: Vec<u64>,
    /// The line between panes being dragged. View state, not saved.
    pane_drag: Option<pane_divider::PaneDrag>,
    /// The time a vertical cursor line is locked at (context menu). View state, not saved: it is
    /// not a drawing, and it follows neither templates nor linked charts.
    time_lock: Option<i64>,
    /// The bars the logs pane lists, shown as a band. View state, not saved.
    logs_range: Option<(i64, i64)>,
    /// The bar "Scroll to bar" went to and when: a marker shown for a few seconds. View state.
    bar_marker: Option<(i64, std::time::Instant)>,
    /// Where the view was before a scroll the workspace made outside a frame, until the next frame
    /// measures the change for linked charts.
    scroll_from: Option<crate::model::chart::viewport::HorizontalViewport>,
    /// The Zoom In tool: armed state, the rectangle being dragged, the views to zoom out to.
    /// View state, never saved.
    zoom: zoom_rect::ZoomTool,
    /// The bars the wheel or a pinch asked to show, before rounding to whole bars, so slow smooth
    /// scrolling adds up. Meaningful only while it rounds to what the viewport shows.
    zoom_exact: f64,
    wheel_zoom: Option<navigation::WheelZoom>,
    /// The workspace's Select portion mode is on: the pointer is the selection's, not the
    /// chart's. View state, never saved.
    snapshot_select: bool,
    /// The workspace's cursor: which parts of the crosshair show and what the pointer looks like.
    /// View state, never saved with the chart.
    cursor: crate::model::CursorMode,
    /// The Dot cursor hid the system pointer on the last frame, so the card paints its own mark.
    dot_shown: bool,
    /// What the Demonstration cursor drew and has not yet faded. View state, never saved.
    demo: crate::model::cursor::demo::Marks,
    /// The option behind the values tooltip on long press, pushed each frame.
    values_tooltip: bool,
    /// Where the current press stands on its way to the tooltip.
    hold: values_tooltip::Hold,
    /// How many bars the newest end has moved by since this card began, whatever the view showed:
    /// up as bars arrive, down as a replay cuts them. What a stored view is translated by (see
    /// [`zoom_rect::ViewStep`]).
    arrivals: i64,
    /// Which series the viewport's offset counts in; moves when that changes meaning.
    series_epoch: u64,
    /// The construction the card last drew, to notice one being edited. View state.
    drawn_series: Option<Construction>,
    /// Table view is open on this chart: build its feed each frame something changes.
    table_wanted: bool,
    table_feed: Option<Arc<crate::model::chart::table::TableFeed>>,
    /// Fingerprint of what `table_feed` was built from.
    table_stamp: u64,
    /// The price alerts to draw as lines (the workspace fills them each frame), and the tag
    /// right-clicked since the last request was read.
    alert_lines: Vec<crate::model::alert::line::AlertLine>,
    alert_menu: Option<lines::LineMenu>,
    /// The market the alert tags are dragged on, and the tags dropped on a new level since the
    /// workspace last took them.
    alert_market: lines::Market,
    alert_moves: Vec<lines::AlertMove>,
    /// Pane buttons that change the chart's scripts, until the workspace takes them.
    script_commands: Vec<crate::model::pine::command::ScriptCommand>,
    /// What the workspace shows of scripts being set up from the chart.
    setup: SetupView,
    setup_events: Vec<SetupEvent>,
    declarations: Declarations,
    /// The indicator legend: folded away by its toggle, where it took the pointer last frame, the
    /// indicator menu it asked for, and the script whose settings are up.
    legend_collapsed: bool,
    legend_covered: Vec<Rect>,
    legend_press: PressClaim,
    #[cfg(test)]
    legend_toggle: Option<Rect>,
    /// The menu a row asked for: an indicator's, or the status line's.
    indicator_menu: Option<(Option<IndicatorKey>, Pos2)>,
    /// This frame's click that no drawing was under: it selects or removes the indicator there.
    indicator_click: Option<(Pos2, Click)>,
    /// Whether the pointer lifts a source to the front this frame, and the one lifted last.
    raising: Raising,
    raised: Option<Source>,
    configuring: Option<u64>,
    /// The highest instance id this card has given out.
    last_instance_id: u64,
    selected_indicator: Option<IndicatorKey>,
    /// The script whose points show.
    marked: Option<u64>,
    marker_drag: Option<points::MarkerDrag>,
    /// The pointer's shape over a marked point this frame.
    marker_cursor: Option<egui::CursorIcon>,
    point_moves: Vec<PointMove>,
    /// The alerts whose pill is open (the rest show only their arrow), and the ones deleted from
    /// their pill since the workspace last took them. Never saved.
    alert_open: std::collections::HashSet<crate::model::alert::AlertId>,
    alert_deletes: Vec<crate::model::alert::AlertId>,
    /// Whether the corner carries the price-scale menu (a script preview has none), and the mode
    /// picked from it since the workspace last took it.
    scale_menu: bool,
    scale_request: Option<ScalePick>,
    /// The hours the candles drawn cover, which the workspace sets with each fetch, and the ones
    /// picked from the corner menu since it last took them.
    session: SessionMode,
    session_request: Option<SessionMode>,
}

/// The bars a price-based type built, with what they were built from.
struct ConstructedSeries {
    construction: Construction,
    revision: RunRevision,
    series: SyntheticSeries,
    /// `series` as the candles scripts, indicators and the price scale read.
    klines: Vec<Kline>,
}

/// The instance the Pine Studio's single-script preview chart runs.
pub const PREVIEW_INSTANCE: u64 = 0;

impl Default for ChartCard {
    fn default() -> Self {
        Self {
            quoted_decimals: None,
            quoted_in_units: false,
            money_point_value: 1.0,
            appearance: ChartAppearance::default(),
            body_rect: Rect::ZERO,
            axis_width: 0.0,
            bar_change: Default::default(),
            top_inset: 0.0,
            closable: false,
            preview: false,
            readouts_bottom: Default::default(),
            header_wraps: Default::default(),
            header_controls: Default::default(),
            plot_controls: Vec::new(),
            plus: None,
            plus_held: None,
            plus_press: PressClaim::default(),
            title: None,
            series: Vec::new(),
            series_cutoff: None,
            replay_end: None,
            replay_gap: None,
            actions: None,
            company: None,
            results: Vec::new(),
            event_pin: None,
            releases: None,
            release_countries: Vec::new(),
            latest_news: None,
            news_requested: None,
            events_settings_requested: false,
            offers_go_to: false,
            go_to_requested: false,
            pin_prices: false,
            calendar_requested: None,
            event_hits: Vec::new(),
            marker_press: PressClaim::default(),
            financials_requested: None,
            overlay: overlays::OverlayState::default(),
            viewport: ChartViewport::default(),
            gesture: None,
            bars_seen: None,
            near_oldest: false,
            sync_baseline: None,
            sync_change: None,
            drawn: None,
            #[cfg(test)]
            probe: None,
            script_extent: OverlayExtent::default(),
            layer: DrawingLayer::default(),
            paper: PaperCardState::default(),
            live: Default::default(),
            instances: Vec::new(),
            preview_inputs: HashMap::new(),
            pine: ChartRuns::default(),
            pane_scales: HashMap::new(),
            pick_kind: overlay::PickKind::default(),
            constructed: None,
            timeframe: None,
            market_volume: true,
            stale: false,
            time_axis: Default::default(),
            width_cache: Default::default(),
            indicator_cache: Default::default(),
            countdown: None,
            scale_inverted: false,
            price_autoscale: true,
            extended: None,
            listing: None,
            maximized_pane: None,
            pane_ids: Vec::new(),
            pane_drag: None,
            time_lock: None,
            bar_marker: None,
            logs_range: None,
            scroll_from: None,
            zoom: zoom_rect::ZoomTool::default(),
            zoom_exact: 0.0,
            wheel_zoom: None,
            snapshot_select: false,
            cursor: crate::model::CursorMode::default(),
            dot_shown: false,
            demo: Default::default(),
            values_tooltip: true,
            hold: Default::default(),
            arrivals: 0,
            series_epoch: 0,
            drawn_series: None,
            table_wanted: false,
            table_feed: None,
            table_stamp: 0,
            alert_lines: Vec::new(),
            alert_menu: None,
            alert_market: lines::Market::default(),
            alert_moves: Vec::new(),
            script_commands: Vec::new(),
            setup: SetupView::default(),
            setup_events: Vec::new(),
            declarations: Declarations::default(),
            legend_collapsed: false,
            legend_covered: Vec::new(),
            legend_press: PressClaim::default(),
            #[cfg(test)]
            legend_toggle: None,
            indicator_menu: None,
            indicator_click: None,
            raising: Raising::default(),
            raised: None,
            configuring: None,
            last_instance_id: 0,
            selected_indicator: None,
            marked: None,
            marker_drag: None,
            marker_cursor: None,
            point_moves: Vec::new(),
            alert_open: std::collections::HashSet::new(),
            alert_deletes: Vec::new(),
            scale_menu: true,
            scale_request: None,
            session: SessionMode::Regular,
            session_request: None,
        }
    }
}

impl ChartCard {
    pub fn appearance(&self) -> ChartAppearance {
        self.appearance
    }

    /// How this chart prints its market's prices: the places the person pinned, else the places
    /// the market is quoted in, else by the price's size; in units where the market is a sum of
    /// trillions.
    pub fn price_format(&self) -> PriceFormat {
        let pinned = self.appearance.price_format();
        PriceFormat {
            decimals: pinned.decimals.or(self.quoted_decimals),
            in_units: self.quoted_in_units,
            ..pinned
        }
    }

    pub fn appearance_mut(&mut self) -> &mut ChartAppearance {
        &mut self.appearance
    }

    pub fn set_appearance(&mut self, appearance: ChartAppearance) {
        // A saved row may hold values the builders cannot use: heal them rather than draw nothing.
        self.appearance = ChartAppearance {
            style: appearance.style.sanitized(),
            canvas: appearance.canvas.sanitized(),
            ..appearance
        };
    }

    /// Replaces the chart's look with a template's, keeping what the template does not own: the
    /// market, the bars' construction (unless `scope` takes the type too), indicators, scripts,
    /// drawings and alerts are all elsewhere. A new chart type goes through
    /// [`Self::set_chart_type`], so the scroll position and the constructed bars follow it as they
    /// do for a pick in the selector.
    pub fn apply_template(
        &mut self,
        template: &ChartAppearance,
        scope: crate::model::chart::template::ApplyScope,
    ) {
        let merged = scope.merge(&self.appearance, template);
        let chart_type = merged.style.chart_type;
        let current = self.appearance.style.chart_type;
        self.set_appearance(ChartAppearance {
            style: ChartStyle {
                chart_type: current,
                ..merged.style
            },
            ..merged
        });
        self.set_chart_type(chart_type);
    }

    /// How many evaluated scripts draw in panes under the price chart. A pending script claims no
    /// pane until its compiled declaration says it needs one.
    pub fn pane_count(&self) -> usize {
        self.pane_ids.len()
    }

    pub fn set_timeframe(&mut self, timeframe: Timeframe) {
        self.timeframe = Some(timeframe);
    }

    /// The hours of the day the candles drawn cover.
    pub fn set_session(&mut self, session: SessionMode) {
        self.session = session;
    }

    pub fn session(&self) -> SessionMode {
        self.session
    }

    /// Where the candles drawn are cut.
    pub(super) fn grid(&self, symbol: &str, source: DataSource) -> Grid {
        source.session_grid(symbol, self.session)
    }

    /// The grid of bars that are days or longer, which are named by trading date.
    pub fn daily_grid(&self, symbol: &str, source: DataSource) -> Option<Grid> {
        self.timeframe
            .filter(|timeframe| !timeframe.is_intraday())
            .map(|_| self.grid(symbol, source))
    }

    /// The corner's session button: only on an intraday chart of a market with a choice of hours.
    pub(super) fn session_button(
        &self,
        symbol: &str,
        source: DataSource,
    ) -> Option<session_menu::SessionButton> {
        let offered = source.session_choices(symbol);
        let intraday = self.timeframe.is_some_and(Timeframe::is_intraday);
        (self.scale_menu && intraday && !offered.is_empty()).then_some(
            session_menu::SessionButton {
                shown: self.session,
                offered,
                own: source.sessions(symbol),
                source,
            },
        )
    }

    /// The time the forming bar has left, or `None` where there is nothing to promise (see
    /// [`Countdown::resolve`]). What the last-price tag shows, and what a snapshot freezes.
    /// Whether prices grow downward on this chart's price scale (TradingView's "Invert scale").
    /// Ends a move of drawings under way, before an undo or redo
    /// ([`DrawingLayer::end_move_for_history`]).
    pub fn end_drawing_move(&mut self) -> Option<crate::model::DrawingCommand> {
        self.layer.end_move_for_history()
    }

    pub fn set_scale_inverted(&mut self, inverted: bool) {
        self.scale_inverted = inverted;
    }

    /// Whether the user wants the price axis to fit the data to the screen (TradingView's
    /// "Auto"): the persisted preference, default on.
    pub fn price_autoscale(&self) -> bool {
        self.price_autoscale
    }

    /// Sets whether autoscale is wanted. Turning it on drops any hand-placed price range so the
    /// chart refits its data; turning it off leaves any placed range in place.
    pub fn set_price_autoscale(&mut self, on: bool) {
        self.price_autoscale = on;
        if on {
            self.viewport.vertical.manual = None;
        }
    }

    pub fn set_countdown(&mut self, countdown: Option<Countdown>) {
        self.countdown = countdown;
    }

    /// The extended-hours price to show beside the chart's own, or `None` inside the regular
    /// session and for a market without one.
    pub fn set_extended_quote(&mut self, extended: Option<ExtendedQuote>) {
        self.extended = extended;
    }

    /// What the chart's stock is listed as, once the workspace knows.
    pub fn set_listing(&mut self, listing: Option<StockListing>) {
        self.listing = listing;
    }

    /// The market's name in the header: an explicit title, else a stock's company, else the
    /// market's own symbol.
    fn header_name(&self, symbol: &str, source: DataSource) -> String {
        match (&self.title, &self.listing) {
            (None, Some(listing)) if source.is_named_by_listing(symbol) => listing.company.clone(),
            _ => self.display_title(symbol, source),
        }
    }

    /// What may follow the name in the header, as on TradingView, longest first: the timeframe and
    /// the exchange where the provider names one (`1D · NASDAQ`), then the timeframe alone. A
    /// prediction market's title is a question and an index has no timeframe, so neither has any.
    fn header_contexts(&self, source: DataSource) -> Vec<String> {
        if source.is_prediction_market() || source == DataSource::CoinMarketCap {
            return Vec::new();
        }
        let Some(timeframe) = self.timeframe.map(Timeframe::label) else {
            return Vec::new();
        };
        let exchange = self
            .listing
            .as_ref()
            .and_then(|listing| listing.exchange.as_deref())
            // Only a share has a listing; Twelve Data's pairs and coins have none.
            .filter(|_| source.trades_us_session() || source == DataSource::TwelveData);
        let mut contexts = Vec::new();
        if let Some(exchange) = exchange {
            contexts.push(tr!(
                "{timeframe} · {source}",
                timeframe = timeframe,
                source = exchange
            ));
        }
        contexts.push(timeframe);
        contexts
    }

    /// How late the newest price of `symbol` is, to be marked on its chart; `None` for a market
    /// published as it trades, and while a replay cuts the series.
    pub fn shown_delay(&self, symbol: &str, source: DataSource) -> Option<std::time::Duration> {
        source
            .data_delay(symbol)
            .filter(|_| self.series_cutoff.is_none())
    }

    pub fn set_stale(&mut self, stale: bool) {
        self.stale = stale;
    }

    /// Whether the chart says its data is old; not while a replay cuts the series.
    pub fn shown_stale(&self) -> bool {
        self.stale && self.series_cutoff.is_none()
    }

    /// What of the extended price this chart shows: nothing while a replay cuts the series.
    pub fn shown_extended_quote(&self) -> Option<ExtendedQuote> {
        self.extended.filter(|_| self.series_cutoff.is_none())
    }

    /// The change across the candles on screen as (price, percent), by the same window the plot
    /// draws.
    pub fn visible_move(&self, candles: &[Kline]) -> Option<(f64, f64)> {
        visible_price_move(
            candles,
            self.viewport.horizontal.visible,
            self.viewport.horizontal.right_offset,
            self.reserved_slots(),
            self.bar_widths(candles).as_deref(),
        )
    }

    /// What a horizontal limit or move of this chart over `bars` is measured against.
    fn bar_axis<'a>(&self, bars: usize, widths: Option<&'a BarWidths>) -> BarAxis<'a> {
        BarAxis::new(bars, self.reserved_slots(), widths)
    }

    /// The slots past the newest bar the plot keeps free: the right margin, or more where an
    /// overlay script draws further.
    fn reserved_slots(&self) -> usize {
        self.reserved_slots_with(&self.script_extent)
    }

    /// [`Self::reserved_slots`] for scripts that reach as far as `extent`.
    fn reserved_slots_with(&self, extent: &OverlayExtent) -> usize {
        if self.viewport.margin_folded {
            return 0;
        }
        self.margin_slots(extent)
    }

    /// The free slots of an unfolded view.
    fn margin_slots(&self, extent: &OverlayExtent) -> usize {
        usize::from(self.appearance.canvas.margins.sanitized().right).max(extent.future_bars)
    }

    /// Puts a folded right margin back once the view is wide enough to hold it. A view on the
    /// newest bar stays on it, with the margin beyond; any other keeps the bars it shows. Not in
    /// the middle of a drag or an eased zoom, which count in the slots they started with.
    fn unfold_margin(&mut self) {
        if !self.viewport.margin_folded || self.gesture.is_some() || self.wheel_zoom.is_some() {
            return;
        }
        let margin = self.margin_slots(&self.script_extent);
        let view = &mut self.viewport.horizontal;
        if view.visible >= crate::model::chart::viewport::MIN_ZOOM + margin {
            self.viewport.margin_folded = false;
            view.visible -= margin;
            if !view.follows_latest() {
                view.right_offset += margin as f64;
            }
        }
    }

    pub fn chart_style_mut(&mut self) -> &mut ChartStyle {
        &mut self.appearance.style
    }

    /// Switches the chart type; each type keeps the settings it had.
    pub fn set_chart_type(&mut self, chart_type: ChartType) {
        let before = self.appearance.style.chart_type;
        self.appearance.style.chart_type = chart_type;
        // A price-based type has its own number of bars: the scroll position of the old series
        // means nothing on it.
        if before != chart_type && (before.is_synthetic() || chart_type.is_synthetic()) {
            self.viewport.horizontal.right_offset = 0.0;
            self.viewport.margin_folded = false;
            self.gesture = None;
            self.new_series();
        }
    }

    /// Says whether the market is a series of values rather than of prices, which have chart types
    /// of their own (see [`ChartStyle::follow_market`]).
    pub fn set_market_values(&mut self, values: bool) {
        let mut style = self.appearance.style;
        style.follow_market(values);
        self.appearance.style.for_values = style.for_values;
        self.appearance.style.other_type = style.other_type;
        self.set_chart_type(style.chart_type);
    }

    /// What the card has to know of the market it is about to draw: whether it has volume at this
    /// timeframe, and whether it is a series of values, which have chart types of their own.
    pub fn set_market(&mut self, source: DataSource, symbol: &str, timeframe: Timeframe) {
        self.set_market_volume(source.provides_volume(symbol, timeframe));
        if let Some(values) = source.series_of_values(symbol) {
            self.set_market_values(values);
        }
    }

    /// Says whether the market has volume at the timeframe now asked for.
    pub fn set_market_volume(&mut self, has_volume: bool) {
        self.market_volume = has_volume;
    }

    /// Whether the chart's market, of `source`, has volume to draw.
    pub fn has_volume(&self, source: DataSource) -> bool {
        source.reports_volume() && self.market_volume
    }

    /// The chart type drawn for `source`: the selected one, else candles when the market cannot
    /// show it.
    pub fn effective_chart_type(&self, source: DataSource) -> ChartType {
        self.appearance
            .style
            .effective_type(source, self.has_volume(source))
    }

    /// The type the plot is drawn as for `source`: a line chart offers no choice of one.
    fn plotted_type(&self, source: DataSource) -> ChartType {
        if source.is_line_chart() {
            ChartType::Candles
        } else {
            self.effective_chart_type(source)
        }
    }

    /// Says what the next click on a candle is for, while the chart is picking one.
    pub fn set_pick_kind(&mut self, kind: overlay::PickKind) {
        self.pick_kind = kind;
    }

    /// The `syminfo` a script reads on a chart of plain candles for `symbol`.
    pub(crate) fn pine_symbol_info(
        symbol: &str,
        source: DataSource,
    ) -> degenview_pine::compiler::program::SymbolInfo {
        body::symbol_info(symbol, source, ChartType::Candles, SessionMode::Regular)
    }

    /// How the chart builds its bars for `source`: the construction of a price-based type, `None`
    /// for one that draws the market's candles. What a script alert on this chart runs over.
    pub fn construction(&self, source: DataSource) -> Option<Construction> {
        self.construction_of(self.effective_chart_type(source))
    }

    /// How `chart_type` builds its bars with this card's settings.
    fn construction_of(&self, chart_type: ChartType) -> Option<Construction> {
        let mut style = self.appearance.style;
        style.chart_type = chart_type;
        Construction::of(&style)
    }

    /// The bars `chart_type` constructs from `candles`, or `None` for a type that draws the
    /// provider's candles as they are. Rebuilt only when the candles or the construction change.
    fn constructed_series(
        &mut self,
        candles: &[Kline],
        chart_type: ChartType,
        market: (&str, DataSource),
    ) -> Option<Arc<ConstructedSeries>> {
        let built = self.constructed_for(candles, chart_type, market);
        self.constructed.clone_from(&built);
        built
    }

    /// The bars the chart draws and its scripts and indicators read when its type builds its own
    /// (Heikin Ashi, Renko, Kagi, Line Break, Point & Figure, Range) out of `candles`; `None`
    /// when it draws the candles themselves. Built by the code the renderer uses.
    pub fn constructed_bars(
        &self,
        candles: &[Kline],
        (symbol, source): (&str, DataSource),
    ) -> Option<Vec<Kline>> {
        if source.is_line_chart() {
            return None;
        }
        let chart_type = self.effective_chart_type(source);
        self.constructed_for(candles, chart_type, (symbol, source))
            .map(|built| built.klines.clone())
    }

    /// What [`Self::constructed_series`] answers, without keeping it.
    fn constructed_for(
        &self,
        candles: &[Kline],
        chart_type: ChartType,
        (symbol, source): (&str, DataSource),
    ) -> Option<Arc<ConstructedSeries>> {
        let construction = self.construction_of(chart_type)?;
        // The market's own time: a late market's last candle is still filling after its close.
        let now_ms = source.market_time_ms(symbol, self.session, current_time_ms());
        let revision = RunRevision::of(candles, None, now_ms);
        if let Some(built) = &self.constructed
            && built.construction == construction
            && built.revision == revision
        {
            return Some(Arc::clone(built));
        }
        let series = chart::synthetic::build_with(construction, candles, now_ms);
        let klines = series.klines();
        Some(Arc::new(ConstructedSeries {
            construction,
            revision,
            series,
            klines,
        }))
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn set_title(&mut self, title: Option<String>) {
        self.title = title;
    }

    pub fn set_series(&mut self, series: Vec<SeriesLine>) {
        self.series = series;
    }

    pub fn set_series_cutoff(&mut self, cutoff: Option<i64>) {
        // A replay start picked in history leaves the plot empty past its newest bar. With the
        // bars back that would be empty space in the middle of the present.
        let lifted = cutoff.is_none() && self.series_cutoff.is_some();
        if lifted && self.viewport.horizontal.right_offset < 0.0 {
            self.viewport.horizontal.follow_latest();
        }
        self.series_cutoff = cutoff;
    }

    pub fn set_replay_end(&mut self, end_ms: Option<i64>) {
        self.replay_end = end_ms;
    }

    pub fn set_replay_gap(&mut self, gap: Option<ReplayGap>) {
        self.replay_gap = gap;
    }

    /// The name in the header: the explicit title, else the market's own symbol.
    fn display_title(&self, symbol: &str, source: DataSource) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| source.display_symbol(symbol))
    }

    /// A line's points up to the replay cutoff.
    fn series_points<'a>(&self, line: &'a SeriesLine) -> impl Iterator<Item = &'a Kline> + use<'a> {
        let cutoff = self.series_cutoff;
        line.candles
            .iter()
            .take_while(move |candle| cutoff.is_none_or(|cutoff| candle.open_time <= cutoff))
    }

    /// The line of the choice with the highest probability right now and its newest point: what
    /// the header's change is of.
    fn leading_line(&self) -> Option<(&SeriesLine, &Kline)> {
        self.series
            .iter()
            .filter_map(|line| self.series_points(line).last().map(|last| (line, last)))
            .max_by(|a, b| a.1.close.total_cmp(&b.1.close))
    }

    pub fn set_y_zoom(&mut self, y_zoom: f64) {
        self.viewport.vertical.zoom = y_zoom;
    }

    pub fn y_zoom(&self) -> f64 {
        self.viewport.vertical.zoom
    }

    /// The scroll-zoom candle count (visible candles).
    pub fn visible_candles(&self) -> usize {
        self.viewport.horizontal.visible
    }

    /// Restores the scroll-zoom candle count. `0` means "keep the default".
    pub fn set_visible_candles(&mut self, count: usize) {
        if count > 0 {
            self.viewport.horizontal.visible = count.clamp(
                crate::model::chart::viewport::MIN_ZOOM,
                crate::model::chart::viewport::MAX_RESTORED_VISIBLE,
            );
        }
    }

    /// Whether the view is within two screens of the oldest bar the chart holds, early enough for
    /// the next page to arrive before the user scrolls onto it.
    pub fn near_oldest_bar(&self) -> bool {
        self.near_oldest
    }

    /// The scroll position and hand-placed price range a layout keeps.
    pub fn saved_viewport(&self) -> SavedViewport {
        self.viewport.saved()
    }

    /// Restores what [`Self::saved_viewport`] kept.
    pub fn restore_viewport(&mut self, saved: SavedViewport) {
        self.viewport.restore(saved);
    }
}

/// Whether a chart on `source` can raise price alerts: markets with a price quote feed.
pub fn supports_alerts(source: DataSource) -> bool {
    source != DataSource::CoinMarketCap && !source.is_prediction_market()
}

/// Where the drawing layer notes that a table's cell is selected. Each window has its own: every
/// window draws into one context, and one must not read, or forget, another's.
fn table_cell_flag(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("drawing-table-cell-selected", ctx.viewport_id()))
}

/// What the drawing layer leaves each frame while a table's cell is selected.
pub(crate) fn mark_table_cell_selected(ctx: &egui::Context) {
    let flag = table_cell_flag(ctx);
    ctx.data_mut(|data| data.insert_temp(flag, true));
}

/// Whether a table's cell was selected on some chart of this window in the last frame, and forgets
/// it: while one is, the keyboard's Copy, Cut and Paste are the cell's and the workspace leaves
/// them alone.
pub fn take_table_cell_selected(ctx: &egui::Context) -> bool {
    let flag = table_cell_flag(ctx);
    ctx.data_mut(|data| data.remove_temp::<bool>(flag).unwrap_or(false))
}

/// [`take_table_cell_selected`] without forgetting it, for what must ask before the clipboard does:
/// a selected cell also takes the characters typed, so nothing else may start on them.
pub fn table_cell_selected(ctx: &egui::Context) -> bool {
    let flag = table_cell_flag(ctx);
    ctx.data(|data| data.get_temp::<bool>(flag).unwrap_or(false))
}

impl ChartCard {
    /// Takes off a measurement made with Shift from the cursor.
    pub fn end_measure(&mut self) {
        self.layer.end_measure();
    }

    /// The measurement made with Shift that is on the chart, as the Ruler drawing it looks like:
    /// a snapshot shows what the chart does. It is not one of the chart's drawings.
    pub fn measure_drawing(&self) -> Option<crate::model::Drawing> {
        self.layer.measure_drawing()
    }

    /// The drawings whose note is open (a pin's), so a snapshot can show them as they stand.
    pub fn open_notes(&self) -> Vec<u64> {
        self.layer.open_notes()
    }

    /// Duplicates the drawings `ids` as the chart's own Duplicate does, when it is next drawn.
    pub fn clone_drawings(&mut self, ids: Vec<u64>) {
        self.layer.request_clone(ids);
    }
}

mod bar_colors;
mod bar_marker;
mod body;
mod context;
mod crosshair;
mod cursor;
mod demonstration;
mod error_state;
mod events;
#[cfg(test)]
mod events_tests;
mod frame;
mod go_to;
mod header;
pub(in crate::ui) mod header_buttons;
mod indicator_hit;
mod legend;
mod legend_change;
mod live_overlays;
mod navigation;
mod overlay_card;
mod overlays;
mod paint;
mod pane_divider;
mod plot_map;
mod plus_button;
mod points;
mod press_claim;
mod price_scale;
mod scripts;
mod session_shade;
mod snapshot;
mod snapshot_select;
mod source_order;
#[cfg(test)]
mod source_order_tests;
use source_order::{Click, Raising, Source, Stack};
mod sync;
mod table;
mod values_line;
mod values_tooltip;
mod view;
mod width_cache;
mod zoom_rect;
pub use bar_marker::Scrolled;
pub use zoom_rect::{ViewMove, ViewStep};
mod logs_range;
mod time_axis;
mod time_lock;

#[cfg(test)]
mod canvas_tests;
#[cfg(test)]
mod countdown_tests;
#[cfg(test)]
mod overlay_tests;
#[cfg(test)]
mod values_line_tests;
#[cfg(test)]
mod values_tooltip_tests;

#[cfg(test)]
mod snapshot_override_tests;
#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
pub(in crate::ui) mod studio_fixture;

#[cfg(test)]
mod navigation_tests;

#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tab_link_tests;

#[cfg(test)]
mod drawing_tests;
#[cfg(test)]
mod indicator_hit_tests;

#[cfg(test)]
mod invert_scale_tests;
#[cfg(test)]
mod price_scale_tests;

#[cfg(test)]
mod legend_tests;
#[cfg(test)]
mod market_switch_tests;

#[cfg(test)]
mod tests;
