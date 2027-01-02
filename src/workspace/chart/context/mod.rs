//! The chart's right-click menu, from the click to the effect.
//!
//! A chart card reports a right-click (`ChartPointer::context`); this module turns it into a
//! [`ChartContext`] snapshot, builds the menu from the chart's current state
//! (`model::chart::context`), draws it (`ui::chart::context_menu`), and runs the chosen command.
//! Every effect goes through the owners that already exist: the drawing undo stack, the paper
//! panel's ticket, the alert editor, the settings sheet, the template dialogs. Opening the menu
//! and choosing an entry never place an order, save an alert or touch another chart: the
//! snapshot is checked against the live workspace first, and a stale one is refused with a
//! message.

use crate::i18n::{tr, tr_n};
use crate::model::Anchor;
use crate::model::Tool;
use crate::model::alert::{AlertCondition, Way};
use crate::model::chart;
use crate::model::chart::clipboard::{DrawingClip, Origin};
use crate::model::chart::context::IndicatorFacts;
use crate::model::chart::context::{
    ChartContext, Command, Entry, Facts, Hint, Live, OrderFacts, PaneFacts, PaperAccess,
    TemplateRow,
};
use crate::model::chart::object_tree::Key as TreeKey;
use crate::model::chart::price_scale::{PriceScaleMode, ScalePick};
use crate::model::chart::template::ApplyScope;
use crate::model::drawings::filing::{MAX_GROUP_DEPTH, new_group_id};
use crate::model::drawings::groups;
use crate::model::drawings::template::style_for;
use crate::model::overlay::{Move, OverlayCommand};
use crate::model::paper::{PaperOrderSide, PaperOrderType};
use crate::model::pine::command::ScriptCommand;
use crate::model::session_stats;
use crate::model::{BuiltIn, IndicatorConfig, IndicatorKey};
use crate::ui::ContextRequest;
use crate::ui::PlotMap;
use crate::ui::chart::context_menu::{self, MenuState, Outcome};
use crate::ui::chart::indicator_action::Action;
use crate::ui::chart::object_tree::{self as tree_view, TreeAction, TreeState};
use crate::ui::chart::session_stats_view::{self, StatsViewState};
use crate::ui::chart::settings::templates::{self, TemplateState};
use crate::ui::chart::table_view::{self, TableAction, TableViewState};
use crate::ui::{PlusButton, PlusSpot, shortcut};
use crate::workspace::alerts::AlertRequest;
use crate::workspace::overlay::actions::reverts_to_regular;
use crate::workspace::undo::Snapshot;
use crate::workspace::*;
use eframe::egui::{Context, Id, Pos2, Rect, Vec2};

/// How long a message stays up.
const NOTICE_LIFETIME: Duration = Duration::from_secs(4);

pub(in crate::workspace) struct OpenMenu {
    context: ChartContext,
    at: Pos2,
    /// The plus button that opened it, whose level stays marked and which closes it.
    button: Option<PlusButton>,
    state: MenuState,
    serial: u64,
    /// The templates the submenu lists, read once when the menu opened.
    templates: Vec<TemplateRow>,
}

pub(in crate::workspace) struct Notice {
    pub(in crate::workspace) text: String,
    pub(in crate::workspace) error: bool,
    amount: Option<ui::chart::notice::SignedAmount>,
    /// Since when it is on screen: one said to a tab nobody looks at waits for them.
    seen_at: Option<Instant>,
}

/// Everything the chart menus keep between frames.
#[derive(Default)]
pub(in crate::workspace) struct ContextState {
    menu: Option<OpenMenu>,
    serial: u64,
    pub(in crate::workspace) notice: Option<Notice>,
    /// The chart a Table view or Object Tree shows, when open.
    pub(in crate::workspace) table_chart: Option<u64>,
    pub(in crate::workspace) tree_chart: Option<u64>,
    /// The chart the Session statistics panel reads, when open.
    pub(in crate::workspace) stats_chart: Option<u64>,
    /// The Pine logs pane: the chart it shows and what it keeps between frames.
    pub(in crate::workspace) logs: crate::workspace::pine::logs::PineLogsPane,
    /// A bulk indicator removal waiting for its confirmation.
    confirm_remove_indicators: Option<u64>,
    /// The template dialogs opened from the menu, and the chart they act on.
    templates: TemplateState,
    templates_chart: Option<u64>,
    /// The price alerts the app holds, for the chart's alert lines and their menu.
    pub(in crate::workspace) alerts: Vec<PriceAlert>,
    /// The last time and price the pointer was over a chart's plot, where a pasted copy lands.
    hover: Option<(u64, crate::model::Anchor)>,
    table: TableViewState,
    tree: TreeState,
    stats: StatsViewState,
    /// A plus button shortcut waiting for the frame's paper account.
    plus_key: Option<(u64, PlusSpot, Hint)>,
}

impl ContextState {
    /// Drops what refers to the charts being replaced: the menu, the questions and dialogs opened
    /// from it, and the Object tree's rows. The panels themselves stay open.
    pub(in crate::workspace) fn forget_charts(&mut self) {
        self.menu = None;
        self.confirm_remove_indicators = None;
        self.templates_chart = None;
        self.hover = None;
        self.plus_key = None;
        self.tree.forget_chart();
    }
}

/// Where the copied drawings wait: shared by every tab and window of the app.
fn clip_id() -> Id {
    Id::unique("degenview-drawing-clip")
}

/// How far above its place a paste lands where it is placed by the screen, in points, so it does
/// not cover what it was copied from (TradingView's offset).
const PASTE_LIFT: f32 = 40.0;

fn stored_clip(ctx: &Context) -> Option<DrawingClip> {
    ctx.data(|data| data.get_temp::<DrawingClip>(clip_id()))
}

impl ChartWorkspace {
    // MARK: Opening

    /// Opens the menu for a right-click a chart reported.
    pub(in crate::workspace) fn open_context_menu(
        &mut self,
        chart_id: u64,
        request: ContextRequest,
    ) {
        let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) else {
            return;
        };
        if !chart.is_market() {
            return;
        }
        // A second click on the plus button shuts its menu.
        if request.button.is_some()
            && self
                .context
                .menu
                .as_ref()
                .is_some_and(|open| open.button.is_some() && open.context.chart_id == chart_id)
        {
            self.context.menu = None;
            return;
        }
        let current = Some(chart.chart.appearance());
        let context = ChartContext {
            chart_id,
            symbol: chart.symbol.clone(),
            title: chart.display_title(),
            source: chart.source,
            time_ms: request.time_ms,
            price: request.price,
            target: request.target,
        };
        self.focus_chart(chart_id);
        self.context.serial += 1;
        let templates = if matches!(context.target, chart::context::Target::Background) {
            self.context
                .templates
                .entries(&self.store)
                .into_iter()
                .map(|entry| TemplateRow {
                    id: entry.id,
                    name: entry.name,
                    built_in: entry.built_in,
                    // Applying it would leave the chart as it is: it is the current look.
                    current: current.as_ref().is_some_and(|look| {
                        ApplyScope::AppearanceAndCanvas.merge(look, &entry.appearance) == *look
                    }),
                })
                .collect()
        } else {
            Vec::new()
        };
        self.context.menu = Some(OpenMenu {
            context,
            at: request.at,
            button: request.button,
            state: MenuState::default(),
            serial: self.context.serial,
            templates,
        });
    }

    /// The chart and level of the plus button whose menu is up.
    pub(in crate::workspace) fn open_plus_level(&self) -> Option<(u64, PlusSpot)> {
        let open = self.context.menu.as_ref()?;
        let button = open.button.as_ref()?;
        Some((open.context.chart_id, button.spot.clone()))
    }

    /// The plus button's shortcuts, at the level it stands on under the pointer. Each runs what
    /// the button's own menu offers, so a key does nothing where the row would be greyed out or
    /// missing, and none of them places an order by itself.
    /// Returns whether it took one.
    pub(in crate::workspace) fn handle_plus_keys(&mut self, ui: &egui::Ui) -> bool {
        let Some((chart_id, spot)) = self
            .charts
            .iter()
            .find_map(|chart| chart.chart.plus_spot().map(|spot| (chart.id, spot.clone())))
        else {
            return false;
        };
        let mut taken = false;
        for (hint, shortcut) in [
            (Hint::AddAlert, shortcut::ADD_ALERT),
            (Hint::BuyLimit, shortcut::BUY_LIMIT),
            (Hint::SellLimit, shortcut::SELL_LIMIT),
            (Hint::AddOrder, shortcut::ADD_ORDER),
            (Hint::HorizontalLine, shortcut::TOOL_HORIZONTAL_LINE),
        ] {
            if ui.input_mut(|input| shortcut.consume(input)) {
                self.context.plus_key = Some((chart_id, spot.clone(), hint));
                taken = true;
            }
        }
        taken
    }

    /// Runs the key [`Self::handle_plus_keys`] took, now that the paper account is at hand.
    fn run_plus_key(&mut self, ctx: &Context, host: &mut PaperHost) -> Vec<WorkspaceAction> {
        let Some((chart_id, spot, hint)) = self.context.plus_key.take() else {
            return Vec::new();
        };
        let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) else {
            return Vec::new();
        };
        let context = ChartContext {
            chart_id,
            symbol: chart.symbol.clone(),
            title: chart.display_title(),
            source: chart.source,
            time_ms: Some(spot.time_ms),
            price: Some(spot.value),
            target: chart::context::Target::PriceAdd { pane: spot.pane },
        };
        let Some(facts) = self.context_facts(ctx, &context, &[]) else {
            return Vec::new();
        };
        let command = chart::context::menu(&context, &facts)
            .into_iter()
            .find_map(|entry| match entry {
                Entry::Item(item) if item.hint == Some(hint) && item.is_enabled() => item.command,
                _ => None,
            });
        match command {
            Some(command) => self.run_context_command(ctx, host, context, command),
            None => Vec::new(),
        }
    }

    /// A horizontal line at the level `context` was opened on, selected, as one undo step.
    fn draw_horizontal_line(&mut self, context: &ChartContext) {
        let Some(price) = context.price() else {
            return;
        };
        let pane = match &context.target {
            chart::context::Target::PriceAdd { pane } => pane.as_ref().map(|pane| pane.instance),
            _ => None,
        };
        let tool = Tool::HorizontalLine;
        let style = style_for(tool, self.drawing_templates().defaults());
        let chart_id = context.chart_id;
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            return;
        };
        // A pane's drawings are the chart's own, never shared.
        let id = if pane.is_some() {
            chart.drawings.own_next_id()
        } else {
            chart.drawings.next_id()
        };
        let anchor = Anchor {
            time_ms: context.time_ms.unwrap_or_default(),
            price,
        };
        let Some(mut drawing) = Drawing::build(tool, id, &[anchor], style) else {
            return;
        };
        drawing.set_pane(pane);
        chart.drawings.reserve_ids(id + 1);
        self.tools.reveal_all();
        self.apply_drawing_commands(chart_id, vec![DrawingCommand::Add(drawing)]);
        self.tools.select(chart_id, vec![id]);
    }

    /// Whether a chart menu is up, so Escape closes it before it disarms a tool.
    pub(in crate::workspace) fn context_menu_open(&self) -> bool {
        self.context.menu.is_some()
    }

    /// Remembers where the pointer is on a chart, for a keyboard paste.
    pub(in crate::workspace) fn note_hover(
        &mut self,
        chart_id: u64,
        anchor: Option<crate::model::Anchor>,
    ) {
        if let Some(anchor) = anchor {
            self.context.hover = Some((chart_id, anchor));
        }
    }

    /// Hands the workspace the price alerts the app holds.
    pub fn set_price_alerts(&mut self, alerts: &[PriceAlert]) {
        if self.context.alerts != alerts {
            self.context.alerts = alerts.to_vec();
        }
    }

    // MARK: Messages

    /// Shows a short message at the foot of the tab (a live order filled, say).
    pub fn announce(&mut self, text: impl Into<String>, error: bool) {
        self.say(text, error);
    }

    pub(in crate::workspace) fn say(&mut self, text: impl Into<String>, error: bool) {
        self.set_notice(text.into(), error, None);
    }

    pub(in crate::workspace) fn say_pnl(&mut self, text: String, amount: &str) {
        let amount = ui::chart::notice::SignedAmount::in_text(&text, amount);
        self.set_notice(text, false, amount);
    }

    fn set_notice(
        &mut self,
        text: String,
        error: bool,
        amount: Option<ui::chart::notice::SignedAmount>,
    ) {
        self.context.notice = Some(Notice {
            text,
            error,
            amount,
            seen_at: None,
        });
    }

    fn show_notice(&mut self, ctx: &Context) {
        if let Some((text, error)) = self.context.templates.take_notice() {
            self.say(text, error);
        }
        let Some(notice) = &mut self.context.notice else {
            return;
        };
        if notice.seen_at.get_or_insert_with(Instant::now).elapsed() > NOTICE_LIFETIME {
            self.context.notice = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        ui::chart::notice::show(
            ctx,
            Id::unique(("chart-notice", self.id)),
            &notice.text,
            notice.error,
            notice.amount.as_ref(),
        );
    }

    // MARK: Facts

    pub(in crate::workspace) fn chart_index(&self, chart_id: u64) -> Option<usize> {
        self.charts.iter().position(|chart| chart.id == chart_id)
    }

    /// Whether the chart can trade on paper at all. Having no account yet does not count against
    /// it: choosing an order entry creates the default account, as opening the paper panel does.
    pub(in crate::workspace) fn paper_access(chart: &Chart) -> PaperAccess {
        if !chart.is_market() || !chart.source.has_tradable_price_of(&chart.symbol) {
            PaperAccess::Unsupported
        } else {
            PaperAccess::Available
        }
    }

    fn context_facts(
        &self,
        ctx: &Context,
        context: &ChartContext,
        templates: &[TemplateRow],
    ) -> Option<Facts> {
        let index = self.chart_index(context.chart_id)?;
        let chart = &self.charts[index];
        let replay_ms = self.replay.cut_for(chart, self.shared_timeframe);
        let last_price = displayed_candles(&chart.candles, replay_ms)
            .last()
            .map(|candle| candle.close);
        let instrument = Self::paper_instrument(chart);
        let live = self.live_facts(chart);
        let paper = self.menu_paper_access(chart);
        let quantity = if paper == PaperAccess::Unsupported {
            String::new()
        } else {
            crate::model::paper::ticket::TicketDraft::opening(
                instrument.clone(),
                last_price,
                PaperOrderSide::Buy,
            )
            .quantity_text
        };
        let applied = BuiltIn::ALL
            .iter()
            .filter(|indicator| indicator.applied(&chart.indicators))
            .count();
        let appearance = chart.chart.appearance();
        let has_financials = self.fundamentals.is_some()
            && crate::host::fundamentals::security(&InstrumentId::new(chart.source, &chart.symbol))
                .is_some();
        let mut facts = Facts {
            financials: has_financials,
            price_format: chart.chart.price_format(),
            last_price,
            tick: instrument.tick_size,
            replay: self.replay.is_engaged(),
            alerts_supported: chart.is_market() && ui::supports_alerts(chart.source),
            paper,
            live,
            mt5_pending: self.mt5_pending_access(chart),
            quantity,
            drawings: chart.drawings.iter().filter(|d| is_lockable(d)).count(),
            // The compared markets count as indicators here, and go with them.
            indicators: applied + chart.chart.pine_instances().len() + chart.overlays.len(),
            clipboard: stored_clip(ctx).is_some(),
            time_locked: chart.chart.time_lock().is_some(),
            table_open: self.context.table_chart == Some(chart.id),
            tree_open: self.context.tree_chart == Some(chart.id),
            stats_open: self.context.stats_chart == Some(chart.id),
            scale_mode: chart.scale_mode,
            scale_inverted: chart.scale_inverted,
            scale_auto: chart.chart.prices_fit_screen(),
            session: chart.chart.session(),
            sessions: chart.sessions_offered(self.shared_timeframe),
            own_sessions: chart.source.sessions(&chart.symbol),
            canvas: appearance.canvas,
            bar_countdown_eligible: chart::countdown::eligible(
                chart.chart.effective_chart_type(chart.source),
                chart.source,
                &chart.symbol,
            ),
            can_remove: self.charts.len() > 1,
            can_duplicate: chart.can_copy(),
            ..Facts::default()
        };
        match &context.target {
            chart::context::Target::Pane { instance } => {
                facts.pane = chart
                    .chart
                    .pine_instances()
                    .iter()
                    .find(|candidate| candidate.id == *instance)
                    .map(|instance| PaneFacts {
                        name: instance.name.clone(),
                        has_points: self.charts[index].chart.has_point_inputs(instance.id),
                        visible: instance.visible,
                        order: instance.visual_order,
                    });
            }
            chart::context::Target::Indicator { key } => {
                facts.indicator = self.indicator_facts(context.chart_id, *key);
            }
            chart::context::Target::Alert { id } => {
                facts.alert = self
                    .context
                    .alerts
                    .iter()
                    .find(|alert| alert.id == *id)
                    .map(|alert| alert.state);
            }
            chart::context::Target::Order { id } => {
                facts.order = chart
                    .chart
                    .paper
                    .orders
                    .iter()
                    .find(|order| order.id == *id)
                    .map(|order| OrderFacts {
                        cancelable: order.status.is_working(),
                    });
            }
            _ => {}
        }
        facts.templates = templates.to_vec();
        Some(facts)
    }

    fn live_state(&self, context: &ChartContext) -> Live {
        let chart = self
            .charts
            .iter()
            .find(|chart| chart.id == context.chart_id);
        Live {
            chart: chart.map(|chart| (chart.symbol.clone(), chart.source)),
            instances: chart
                .map(|chart| chart.chart.pine_instances().iter().map(|i| i.id).collect())
                .unwrap_or_default(),
            built_ins: chart
                .map(|chart| {
                    BuiltIn::ALL
                        .into_iter()
                        .filter(|kind| kind.applied(&chart.indicators))
                        .collect()
                })
                .unwrap_or_default(),
            alerts: self.context.alerts.iter().map(|alert| alert.id).collect(),
            orders: chart
                .map(|chart| chart.chart.paper.orders.iter().map(|o| o.id).collect())
                .unwrap_or_default(),
            positions: chart
                .map(|chart| {
                    chart
                        .chart
                        .paper
                        .positions
                        .iter()
                        .map(|(position, _)| position.instrument.key.clone())
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    // MARK: Drawing the menu

    /// Draws the open menu and the dialogs it leads to, and runs what was chosen.
    pub(in crate::workspace) fn show_context_ui(
        &mut self,
        ctx: &Context,
        host: &mut PaperHost,
    ) -> Vec<WorkspaceAction> {
        let mut actions = self.apply_alert_moves();
        actions.extend(self.run_plus_key(ctx, host));
        self.apply_scale_requests();
        actions.extend(self.apply_session_requests(ctx));
        if let Some(mut open) = self.context.menu.take() {
            match self.context_facts(ctx, &open.context, &open.templates) {
                // The chart closed while the menu was up: it goes with it.
                None => {}
                Some(facts) => {
                    let entries = chart::context::menu(&open.context, &facts);
                    let id = Id::unique(("chart-context-menu", self.id, open.serial));
                    let outcome = context_menu::show(
                        ctx,
                        id,
                        open.at,
                        &entries,
                        &mut open.state,
                        ctx.content_rect(),
                        open.button.as_ref().map(|button| button.rect),
                    );
                    match outcome {
                        Outcome::Open => self.context.menu = Some(open),
                        Outcome::Close => {}
                        Outcome::Run(command) => {
                            actions.extend(self.run_context_command(
                                ctx,
                                host,
                                open.context,
                                command,
                            ));
                        }
                    }
                }
            }
        }
        self.confirm_indicators_removal(ctx);
        self.show_template_dialogs(ctx);
        self.poll_snapshot(ctx);
        self.show_snapshot_sheets(ctx);
        self.show_notice(ctx);
        actions
    }

    /// What the menu of the legend row `key` on `chart_id` offers.
    fn indicator_facts(&self, chart_id: u64, key: IndicatorKey) -> Option<IndicatorFacts> {
        let chart = self.charts.iter().find(|chart| chart.id == chart_id)?;
        match key {
            IndicatorKey::BuiltIn(kind) => Some(IndicatorFacts {
                visible: !kind.hidden(&chart.indicators),
                pending: false,
                has_settings: kind == BuiltIn::Ema,
                ema_period: (kind == BuiltIn::Ema).then_some(chart.indicators.ema_period),
                order: None,
                has_points: false,
                has_source: false,
            }),
            IndicatorKey::Script(id) => {
                let Some(instance) = chart
                    .chart
                    .pine_instances()
                    .iter()
                    .find(|instance| instance.id == id)
                else {
                    return Some(IndicatorFacts {
                        visible: true,
                        pending: true,
                        has_settings: false,
                        ema_period: None,
                        order: None,
                        has_points: false,
                        has_source: false,
                    });
                };
                let overlay = chart.chart.declaration(instance).overlay;
                Some(IndicatorFacts {
                    visible: instance.visible,
                    pending: false,
                    has_settings: true,
                    ema_period: None,
                    order: overlay.then_some(instance.visual_order),
                    has_points: chart.chart.has_point_inputs(id),
                    has_source: instance.saved_script_id().is_some(),
                })
            }
        }
    }

    fn show_template_dialogs(&mut self, ctx: &Context) {
        if !self.context.templates.has_dialog() {
            return;
        }
        let Some(chart_id) = self.context.templates_chart else {
            return;
        };
        let store = self.store.clone();
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            self.context.templates_chart = None;
            return;
        };
        let _ = templates::dialogs(ctx, &mut self.context.templates, &store, &mut chart.chart);
    }

    // MARK: Running a command

    fn run_context_command(
        &mut self,
        ctx: &Context,
        host: &mut PaperHost,
        context: ChartContext,
        command: Command,
    ) -> Vec<WorkspaceAction> {
        let mut actions = Vec::new();
        // The menu may have been open while the chart or its target changed.
        if let Err(stale) = chart::context::check(&context, &self.live_state(&context)) {
            self.say(stale.message(), true);
            return actions;
        }
        let chart_id = context.chart_id;
        let Some(index) = self.chart_index(chart_id) else {
            return actions;
        };
        match command {
            Command::CopyPrice => {
                let format = self.charts[index].chart.price_format();
                match context.price() {
                    Some(price) => {
                        let text = format.plain(price);
                        ctx.copy_text(text.clone());
                        self.say(tr!("Copied {text}", text = text), false);
                    }
                    None => self.say(tr!("There is no price at that point."), true),
                }
            }
            Command::Paste => self.paste(ctx, &context),
            Command::DuplicateChart => self.duplicate_chart(chart_id, ctx),
            Command::RemoveChart => self.removing_chart = Some(chart_id),
            Command::AddAlert => self.start_alert(&context, host),
            Command::DrawHorizontalLine => self.draw_horizontal_line(&context),
            Command::QuickOrder(order) => {
                if let Some(price) = context.price() {
                    self.open_ticket(host, index, Some((order.side, order.kind)), price);
                }
            }
            Command::AddOrder => {
                if let Some(price) = context.price() {
                    let cut = self
                        .replay
                        .cut_for(&self.charts[index], self.shared_timeframe);
                    let last = displayed_candles(&self.charts[index].candles, cut)
                        .last()
                        .map(|candle| candle.close);
                    let tick = Self::paper_instrument(&self.charts[index]).tick_size;
                    let suggestion = last
                        .and_then(|last| chart::context::suggest_orders(price, last, tick))
                        .map(|[first, _]| (first.side, first.kind));
                    self.open_ticket(host, index, suggestion, price);
                }
            }
            Command::ToggleTimeLock => {
                let card = &mut self.charts[index].chart;
                if card.time_lock().is_some() {
                    card.set_time_lock(None);
                } else {
                    card.set_time_lock(context.time_ms);
                }
            }
            Command::ToggleTable => {
                self.context.table_chart = toggled(self.context.table_chart, chart_id);
            }
            Command::ToggleObjectTree => {
                self.context.tree_chart = toggled(self.context.tree_chart, chart_id);
            }
            Command::ToggleSessionStats => {
                self.context.stats_chart = toggled(self.context.stats_chart, chart_id);
            }
            Command::ApplyTemplate(id) => {
                let store = self.store.clone();
                let card = &mut self.charts[index].chart;
                match self.context.templates.apply(&store, id, card) {
                    Ok(name) => self.say(tr!("Applied the template “{name}”.", name = name), false),
                    Err(message) => self.say(message, true),
                }
            }
            Command::SaveTemplate => {
                self.context.templates_chart = Some(chart_id);
                self.context.templates.open_save();
            }
            Command::ManageTemplates => {
                self.context.templates_chart = Some(chart_id);
                self.context.templates.open_manage();
            }
            Command::ResetTemplate => {
                self.context.templates_chart = Some(chart_id);
                self.context.templates.open_reset();
            }
            Command::RemoveDrawings => self.tools.ask_to_remove_all(chart_id),
            Command::RemoveIndicators => self.context.confirm_remove_indicators = Some(chart_id),
            Command::OpenSettings => {
                self.settings_state = ChartSettingsState::default();
                self.settings_state.tab = chart_settings::Tab::Appearance;
                self.settings_chart = Some(chart_id);
            }
            Command::ToggleAutoScale => self.charts[index].chart.toggle_price_autoscale(),
            Command::ToggleScaleChartOnly => {
                let canvas = &mut self.charts[index].chart.appearance_mut().canvas;
                canvas.scale_chart_only = !canvas.scale_chart_only;
            }
            Command::SetScaleMode(mode) => self.set_scale_mode(chart_id, mode),
            Command::ToggleInvertedScale => {
                let inverted = self.charts[index].scale_inverted;
                self.set_scale_inverted(chart_id, !inverted);
            }
            Command::SetSession(session) => {
                actions.extend(self.set_session(chart_id, session, ctx));
            }
            Command::ToggleBarCountdown => {
                let canvas = &mut self.charts[index].chart.appearance_mut().canvas;
                canvas.bar_countdown = !canvas.bar_countdown;
            }
            Command::ToggleLastPriceLabel => {
                let canvas = &mut self.charts[index].chart.appearance_mut().canvas;
                canvas.last_price_label = !canvas.last_price_label;
            }
            Command::ToggleLastPriceLine => {
                let canvas = &mut self.charts[index].chart.appearance_mut().canvas;
                canvas.last_price_line = !canvas.last_price_line;
            }
            Command::ToggleHighLowLabel => {
                let canvas = &mut self.charts[index].chart.appearance_mut().canvas;
                canvas.high_low_label = !canvas.high_low_label;
            }
            Command::ToggleHighLowLine => {
                let canvas = &mut self.charts[index].chart.appearance_mut().canvas;
                canvas.high_low_line = !canvas.high_low_line;
            }
            Command::OpenFinancials => {
                let chart = &self.charts[index];
                let instrument = InstrumentId::new(chart.source, &chart.symbol);
                return vec![WorkspaceAction::OpenFinancials(instrument, None)];
            }
            Command::ResetChartView => self.charts[index].chart.reset_view_for_user(),
            Command::GoTo => self.open_go_to(chart_id),
            Command::PaneSettings(_) => {
                self.settings_state = ChartSettingsState::default();
                self.settings_state.tab = chart_settings::Tab::Scripts;
                self.settings_chart = Some(chart_id);
            }
            Command::PaneToggle(instance) => self.toggle_script(chart_id, instance),
            Command::PaneResetPoints(instance) => self.reset_points(chart_id, instance),
            Command::PaneRemove(instance) => {
                self.edit_script(chart_id, &ScriptCommand::Remove(instance));
            }
            Command::PaneOrder(instance, order) => {
                self.edit_script(chart_id, &ScriptCommand::order(instance, order));
            }
            Command::ToggleStatus(item) => {
                let mut appearance = self.charts[index].chart.appearance();
                appearance.canvas.toggle(item);
                self.charts[index].chart.set_appearance(appearance);
            }
            Command::OpenStatusSettings => {
                self.settings_state = ChartSettingsState::default();
                self.settings_state.tab = chart_settings::Tab::StatusLine;
                self.settings_chart = Some(chart_id);
            }
            Command::ToggleIndicator(key) => {
                self.apply_indicator_action(chart_id, &Action::ToggleVisible(key));
            }
            Command::RemoveIndicator(key) => {
                let action = match key {
                    IndicatorKey::BuiltIn(kind) => Action::Remove(kind),
                    IndicatorKey::Script(instance) => Action::RemoveScript(instance),
                };
                self.apply_indicator_action(chart_id, &action);
            }
            Command::IndicatorSettings(key) => self.open_indicator_settings(ctx, chart_id, key),
            Command::IndicatorSource(instance) => {
                self.apply_indicator_action(chart_id, &Action::OpenSource(instance));
            }
            Command::EmaPeriod(period) => {
                self.apply_indicator_action(chart_id, &Action::EmaPeriod(period));
            }
            Command::OpenPineStudio => actions.push(WorkspaceAction::OpenPineScripts),
            Command::PineLogs(instance) => self.open_pine_logs(chart_id, Some(instance)),
            Command::AddPineAlert(instance) => self.open_pine_alert(chart_id, instance),
            Command::EditAlert(id) => {
                if let Some(alert) = self.context.alerts.iter().find(|alert| alert.id == id) {
                    self.alerts.edit(alert);
                }
            }
            Command::ToggleAlert(id) => {
                let next =
                    self.context.alerts.iter().find(|alert| alert.id == id).map(
                        |alert| match alert.state {
                            crate::model::alert::AlertState::Active => {
                                crate::model::alert::AlertState::Paused
                            }
                            _ => crate::model::alert::AlertState::Active,
                        },
                    );
                if let Some(state) = next {
                    actions.push(WorkspaceAction::SetAlertState { id, state });
                }
            }
            Command::DeleteAlert(id) => actions.push(WorkspaceAction::DeleteAlert(id)),
            Command::LiveOrder(request) => self.open_live_ticket(index, request),
            Command::MetaTraderPending { kind, price } => {
                if let Some(price) = price {
                    self.open_mt5_pending(index, kind, price);
                }
            }
            Command::CancelOrder(id) => {
                let failures = Self::apply_paper_overlay_actions(
                    host,
                    vec![PaperOverlayAction::CancelOrder(id)],
                );
                self.trade.report_paper_messages(&failures);
            }
            Command::ClosePosition(key) => {
                let account = self.charts[index]
                    .chart
                    .paper
                    .positions
                    .iter()
                    .find(|(position, _)| position.instrument.key == key)
                    .map(|(position, _)| position.account_id);
                if let Some(account_id) = account {
                    let failures = Self::apply_paper_overlay_actions(
                        host,
                        vec![PaperOverlayAction::ClosePosition {
                            account_id,
                            instrument_key: key,
                        }],
                    );
                    self.trade.report_paper_messages(&failures);
                }
            }
            Command::ShowPaperPanel => self.trade.open_panel(),
        }
        actions
    }

    /// Starts a price alert at the clicked price. The editor opens for the user to review; it
    /// saves nothing by itself.
    fn start_alert(&mut self, context: &ChartContext, _host: &PaperHost) {
        self.start_alert_at(context.chart_id, context.price());
    }

    /// Starts a price alert on `chart_id` at `price`: the click's price, or a horizontal line's.
    /// The editor opens for the user to review; it saves nothing by itself.
    pub(crate) fn start_alert_at(&mut self, chart_id: u64, price: Option<f64>) {
        let Some(index) = self.chart_index(chart_id) else {
            return;
        };
        let chart = &self.charts[index];
        if !chart.is_market() || !ui::supports_alerts(chart.source) {
            self.say(tr!("Alerts are not available for this chart."), true);
            return;
        }
        if self.replay.is_active() {
            self.say(tr!("Alerts are not available during replay."), true);
            return;
        }
        let Some(price) = price.filter(|price| price.is_finite()) else {
            self.say(tr!("There is no price at that point."), true);
            return;
        };
        let last = chart.market_close();
        self.alerts.request(AlertRequest {
            asset: Self::alert_asset(chart),
            price: Some(price),
            last,
        });
    }

    /// Starts an order in the sheet at a price on the chart, for the user to review. `pending` is the
    /// side and type the price suggests; without it the order starts as a market order.
    fn open_ticket(
        &mut self,
        _host: &mut PaperHost,
        index: usize,
        pending: Option<(PaperOrderSide, PaperOrderType)>,
        price: f64,
    ) {
        if self.replay.is_active() {
            self.say(tr!("Paper orders are not available during replay."), true);
            return;
        }
        let chart = &self.charts[index];
        if Self::paper_access(chart) == PaperAccess::Unsupported {
            self.say(tr!("Paper trading is not available for this chart."), true);
            return;
        }
        let price = price
            .is_finite()
            .then(|| price.to_string().parse::<degenview_brokers::Decimal>().ok())
            .flatten();
        let side = |side: PaperOrderSide| match side {
            PaperOrderSide::Buy => degenview_brokers::Side::Buy,
            PaperOrderSide::Sell => degenview_brokers::Side::Sell,
        };
        match pending {
            Some((order_side, kind)) => {
                let class = match kind {
                    PaperOrderType::Market => crate::trading::model::OrderClass::Market,
                    PaperOrderType::Limit => crate::trading::model::OrderClass::Limit,
                    PaperOrderType::Stop => crate::trading::model::OrderClass::Stop,
                    PaperOrderType::StopLimit => crate::trading::model::OrderClass::StopLimit,
                };
                self.start_order(side(order_side), Some(class), price);
            }
            None => self.start_order(
                degenview_brokers::Side::Buy,
                Some(crate::trading::model::OrderClass::Market),
                None,
            ),
        }
    }

    // MARK: Clipboard

    /// Copy and Paste from the keyboard: the platform reports them as events, not keys.
    pub(in crate::workspace) fn handle_clipboard(&mut self, ui: &egui::Ui) {
        let ctx = ui.ctx();
        // A selected table cell takes the clipboard keys for itself; the chart's draw this frame
        // handles them.
        let cell_selected = crate::ui::take_table_cell_selected(ctx);
        if self.indicator_picker.is_open()
            || self.sheet_over_charts()
            || !crate::ui::kit::focus::chords_reach(ui)
            || cell_selected
        {
            return;
        }
        let (copy, paste) = ui.input(|input| {
            let mut copy = false;
            let mut paste = None;
            for event in &input.events {
                match event {
                    egui::Event::Copy => copy = true,
                    egui::Event::Paste(text) => paste = Some(text.clone()),
                    _ => {}
                }
            }
            (copy, paste)
        });
        if copy {
            self.copy_selection(ctx);
        }
        if let Some(text) = paste {
            self.paste_text(ctx, &text);
        }
    }

    pub(in crate::workspace) fn copy_selection(&mut self, ctx: &Context) {
        let Some((chart_id, ids)) = self.tools.selection().cloned() else {
            return;
        };
        let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) else {
            return;
        };
        // A group picked as a group in the Object tree is pasted as one; drawings picked as
        // drawings are pasted loose.
        let picked: &[groups::Item] = if self.context.tree_chart == Some(chart_id) {
            &self.context.tree.picked
        } else {
            &[]
        };
        let selected = groups::carried(&chart.drawings, &ids, picked);
        let Some(clip) = DrawingClip::copy(&chart.symbol, &selected) else {
            return;
        };
        let from = Origin {
            market: chart.drawing_market(),
            tab: self.id,
            chart: chart_id,
        };
        let screen = self.plot_map(chart).map_or_else(Vec::new, |map| {
            clip.anchors()
                .zip(clip.on_bars())
                .map(|(anchor, on_bar)| map.fraction(anchor, on_bar))
                .collect()
        });
        let clip = clip.taken_from(from, screen);
        let count = clip.count();
        // What Paste would refuse is not put on either clipboard.
        let text = match clip.encode() {
            Ok(text) => text,
            Err(error) => {
                self.say(error.to_string(), true);
                return;
            }
        };
        ctx.copy_text(text);
        ctx.data_mut(|data| data.insert_temp(clip_id(), clip));
        self.say(
            tr_n!(count, "Copied {count} drawing.", "Copied {count} drawings."),
            false,
        );
    }

    /// A paste from the keyboard: DegenView's own copy goes to the chart the pointer was last
    /// over; anything else on the clipboard is not ours and is ignored.
    fn paste_text(&mut self, ctx: &Context, text: &str) {
        use crate::model::chart::clipboard::ClipError;
        let clip = match DrawingClip::decode(text) {
            Ok(clip) => clip,
            // Not DegenView's own copy: a link to an X post becomes a card;
            // anything else on the clipboard is not ours.
            Err(ClipError::NotDrawings) => {
                if let Ok(link) = crate::model::annotation::link_card::Link::parse(text) {
                    self.place_pasted_link(link);
                }
                return;
            }
            Err(error) => {
                self.say(error.to_string(), true);
                return;
            }
        };
        ctx.data_mut(|data| data.insert_temp(clip_id(), clip.clone()));
        let Some(chart_id) = self
            .context
            .hover
            .map(|(chart, _)| chart)
            .filter(|id| self.chart_index(*id).is_some())
            .or_else(|| self.resolved_focused_id())
        else {
            return;
        };
        self.place_clip(&clip, chart_id);
    }

    /// Paste from the menu: the copy waiting in the app clipboard, on the clicked chart.
    fn paste(&mut self, ctx: &Context, context: &ChartContext) {
        let Some(clip) = stored_clip(ctx) else {
            self.say(tr!("There are no copied drawings to paste."), true);
            return;
        };
        self.place_clip(&clip, context.chart_id);
    }

    /// What a chart's plot showed when it was last drawn.
    fn plot_map(&self, chart: &Chart) -> Option<PlotMap> {
        let cut = self.replay.cut_for(chart, self.shared_timeframe);
        chart.chart.plot_map(
            displayed_candles(&chart.candles, cut),
            (&chart.symbol, chart.source),
        )
    }

    /// Adds a copy of `clip` to a chart as one undoable step, placed as TradingView places a
    /// paste, wherever the pointer is: on another chart of the same market at the same times and
    /// prices; on the chart it was copied from, at the same spot on screen and a little higher;
    /// on another market, at the same spot on screen of that chart.
    fn place_clip(&mut self, clip: &DrawingClip, chart_id: u64) {
        let Some(index) = self.chart_index(chart_id) else {
            return;
        };
        let chart = &self.charts[index];
        if !chart.is_market() {
            return;
        }
        let market = chart.drawing_market();
        // A copy that does not say where it is from (an older build's) keeps its anchors.
        let same_market = clip.origin().is_none_or(|from| from.market == market);
        let same_chart = clip
            .origin()
            .is_some_and(|from| (from.tab, from.chart) == (self.id, chart_id));
        let map = (!same_market || same_chart)
            .then(|| self.plot_map(chart))
            .flatten();
        let on_bars = clip.on_bars();
        let position = |index: usize, anchor: Anchor| {
            let Some((map, [x, y])) = map.as_ref().zip(clip.screen(index)) else {
                return anchor;
            };
            Anchor {
                time_ms: map.time_at(x, anchor.time_ms, on_bars[index]),
                price: if same_market {
                    map.lifted(anchor.price, PASTE_LIFT)
                } else {
                    map.price_at(y, PASTE_LIFT)
                },
            }
        };
        let log = chart.scale_mode.is_logarithmic();
        let first_own_id = chart.drawings.own_next_id();
        // A pane's drawings go back to their pane, on the chart they were copied from.
        let panes: Vec<u64> = if same_chart {
            chart
                .chart
                .pine_instances()
                .iter()
                .map(|instance| instance.id)
                .collect()
        } else {
            Vec::new()
        };
        let drawings = match clip.placed(log, first_own_id, &panes, position) {
            Ok(drawings) => drawings,
            Err(error) => {
                self.say(error.to_string(), true);
                return;
            }
        };
        let ids: Vec<u64> = drawings.iter().map(Drawing::id).collect();
        let count = ids.len();
        let chart = &mut self.charts[index];
        chart.drawings.reserve_ids(first_own_id + count as u64);
        let commands = drawings.into_iter().map(DrawingCommand::Add).collect();
        self.apply_drawing_commands(chart_id, commands);
        // A paste while drawings are hidden would vanish; show them again.
        self.tools.reveal_all();
        self.select_drawings(chart_id, ids);
        self.say(
            tr_n!(count, "Pasted {count} drawing.", "Pasted {count} drawings."),
            false,
        );
    }

    // MARK: Panels

    /// The chart the Object tree would list: the focused one, when it shows a market.
    pub(in crate::workspace) fn object_tree_target(&self) -> Option<u64> {
        let id = self.resolved_focused_id()?;
        self.charts
            .iter()
            .any(|chart| chart.id == id && chart.is_market())
            .then_some(id)
    }

    pub(in crate::workspace) fn object_tree_open(&self) -> bool {
        self.context.tree_chart.is_some()
    }

    /// The toolbar's button and the shortcut: closes the Object tree, or opens it on the focused
    /// chart.
    pub(in crate::workspace) fn toggle_object_tree(&mut self) {
        self.context.tree_chart = match self.context.tree_chart {
            Some(_) => None,
            None => self.object_tree_target(),
        };
        self.context.tree.forget_chart();
    }

    /// Keeps the open panels honest: each follows its chart, and only that chart builds a feed.
    pub(in crate::workspace) fn sync_context_panels(&mut self) {
        // The Object tree is of the chart being worked on, as TradingView's is.
        if let Some(shown) = self.context.tree_chart
            && let Some(focused) = self.focused
            && shown != focused
            && self
                .charts
                .iter()
                .any(|chart| chart.id == focused && chart.is_market())
        {
            self.context.tree_chart = Some(focused);
            self.context.tree.forget_chart();
        }
        for panel in [
            &mut self.context.table_chart,
            &mut self.context.tree_chart,
            &mut self.context.stats_chart,
        ] {
            if panel.is_some_and(|id| !self.charts.iter().any(|chart| chart.id == id)) {
                *panel = None;
            }
        }
        if self
            .context
            .logs
            .chart
            .is_some_and(|id| !self.charts.iter().any(|chart| chart.id == id))
        {
            self.context.logs.chart = None;
        }
        let table = self.context.table_chart;
        let replaying = self.replay.is_engaged();
        for chart in &mut self.charts {
            chart.chart.set_table_wanted(table == Some(chart.id));
            let mut lines = if chart.is_market() {
                crate::model::alert::line::lines_for(
                    &self.context.alerts,
                    &InstrumentId::new(chart.source, &chart.symbol),
                    self.alerts.fx_rates(),
                )
            } else {
                Vec::new()
            };
            if !lines.is_empty() {
                // A level moved while the replay rewinds the market would be judged against a
                // price that is not the market's.
                for line in &mut lines {
                    line.editable &= !replaying;
                }
                let cut = self.replay.cut_for(chart, self.shared_timeframe);
                let last = displayed_candles(&chart.candles, cut)
                    .last()
                    .map(|candle| candle.close);
                let tick = Self::paper_instrument(chart).tick_size;
                chart.chart.set_alert_market(
                    last,
                    tick,
                    chart.source.takes_alert_levels_below_zero(),
                );
            }
            chart.chart.set_alert_lines(lines);
        }
    }

    /// Applies the modes picked from the charts' corner menus since the last frame. The chart
    /// picked from is the focused one from then on, as after any click on it.
    fn apply_scale_requests(&mut self) {
        let picks: Vec<(u64, ScalePick)> = self
            .charts
            .iter_mut()
            .filter_map(|chart| Some((chart.id, chart.chart.take_scale_request()?)))
            .collect();
        for (chart_id, pick) in picks {
            match pick {
                ScalePick::Mode(mode) => self.set_scale_mode(chart_id, mode),
                ScalePick::ToggleInverted => {
                    if let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) {
                        self.set_scale_inverted(chart_id, !chart.scale_inverted);
                    }
                }
            }
            self.focused = Some(chart_id);
        }
    }

    /// Turns the alert tags dropped on a new level since the last frame into saves, and the bins
    /// clicked into deletes.
    fn apply_alert_moves(&mut self) -> Vec<WorkspaceAction> {
        let mut actions = Vec::new();
        for index in 0..self.charts.len() {
            actions.extend(
                self.charts[index]
                    .chart
                    .take_alert_deletes()
                    .into_iter()
                    .map(WorkspaceAction::DeleteAlert),
            );
            for moved in self.charts[index].chart.take_alert_moves() {
                actions.extend(self.move_alert(index, moved));
            }
            let chart_id = self.charts[index].id;
            for command in self.charts[index].chart.take_script_commands() {
                self.edit_script(chart_id, &command);
            }
        }
        actions
    }

    /// The save for alert `moved.id` dragged to `moved.price` on chart `index`. The level is the
    /// drop's, in the alert's unit; the side is the one the level is on from the market's
    /// last price, as for "Add alert at this price". State, frequency, note and webhooks stay.
    fn move_alert(&mut self, index: usize, moved: ui::AlertMove) -> Option<WorkspaceAction> {
        if self.replay.is_engaged() {
            self.say(tr!("Alerts are not available during replay."), true);
            return None;
        }
        let chart = &self.charts[index];
        let market = InstrumentId::new(chart.source, &chart.symbol);
        let cut = self.replay.cut_for(chart, self.shared_timeframe);
        let last = displayed_candles(&chart.candles, cut)
            .last()
            .map(|candle| candle.close);
        let alert = self
            .context
            .alerts
            .iter()
            .find(|alert| alert.id == moved.id && alert.asset.instrument == market)?;
        let Some(rate) = alert.unit.rate(&alert.asset, self.alerts.fx_rates()) else {
            self.say(
                tr!("The exchange rate for this alert is not available yet."),
                true,
            );
            return None;
        };
        let way = alert
            .condition
            .way()
            .map(|way| crate::model::alert::line::way_after_drag(way, moved.price, last))?;
        // The rate leaves float noise (`90.00000000000001`) the alert would show.
        let target: f64 = format!("{:.9e}", moved.price * rate)
            .parse()
            .unwrap_or(moved.price * rate);
        let condition = match (&alert.condition, way) {
            // An alert that watches both ways keeps doing so wherever it is dropped.
            (AlertCondition::Crosses { .. }, _) => AlertCondition::Crosses { target },
            (
                AlertCondition::CrossesAbove { .. } | AlertCondition::CrossesBelow { .. },
                Way::Up,
            ) => AlertCondition::CrossesAbove { target },
            (
                AlertCondition::CrossesAbove { .. } | AlertCondition::CrossesBelow { .. },
                Way::Down,
            ) => AlertCondition::CrossesBelow { target },
            // A percentage alert has no level of its own to move.
            _ => return None,
        };
        if condition == alert.condition {
            return None;
        }
        let mut alert = alert.clone();
        alert.condition = condition;
        Some(WorkspaceAction::MoveAlert {
            alert: Box::new(alert),
            baseline: last.map(|last| last * rate),
        })
    }

    pub(in crate::workspace) fn show_table_panel(&mut self, ui: &mut egui::Ui) {
        let Some(chart_id) = self.context.table_chart else {
            return;
        };
        let Some(index) = self.chart_index(chart_id) else {
            return;
        };
        let chart = &self.charts[index];
        let timeframe = chart.timeframe_in(self.shared_timeframe);
        let title = format!("{} {}", chart.display_title(), timeframe.label());
        let price = chart.chart.price_format();
        let feed = chart.chart.table_feed();
        let action = table_view::show(ui, &mut self.context.table, &title, feed.as_deref(), price);
        if action == Some(TableAction::Close) {
            self.context.table_chart = None;
        }
    }

    /// The Session statistics panel: the bars the chart draws (its market's own candles, cut at the
    /// replay position, never a constructed type's bars) put to the panel's question.
    pub(in crate::workspace) fn show_stats_panel(&mut self, ui: &mut egui::Ui) {
        let Some(chart_id) = self.context.stats_chart else {
            return;
        };
        let Some(index) = self.chart_index(chart_id) else {
            return;
        };
        let timeframe = self.charts[index].timeframe_in(self.shared_timeframe);
        let title = format!(
            "{} {}",
            self.charts[index].display_title(),
            timeframe.label()
        );
        let hours = session_stats::MarketHours::for_market(
            self.charts[index].source,
            &self.charts[index].symbol,
        );
        let grid = self.charts[index]
            .source
            .market_grid(&self.charts[index].symbol);
        let bar_ms = timeframe.nominal_ms();
        // The chart data borrows the workspace, so the panel's state is lent out for the frame.
        let mut state = std::mem::take(&mut self.context.stats);
        let action = {
            let data = self.chart_data(chart_id);
            let input = data.as_ref().map(|data| session_stats_view::Input {
                chart_id,
                bars: data.candles,
                bar_ms,
                hours,
                grid,
                session: data.session,
                replay: data.replay_ms.is_some(),
            });
            session_stats_view::show(ui, &mut state, &title, input)
        };
        self.context.stats = state;
        if action == Some(session_stats_view::Action::Close) {
            self.context.stats_chart = None;
        }
    }

    pub(in crate::workspace) fn show_tree_panel(&mut self, ui: &mut egui::Ui) {
        let Some(chart_id) = self.context.tree_chart else {
            return;
        };
        let Some(index) = self.chart_index(chart_id) else {
            return;
        };
        let chart = &self.charts[index];
        let venue = chart.source.name_beside(&chart.symbol);
        let name = chart.display_title();
        let title = format!("{name} · {venue}");
        let inputs = chart::object_tree::Inputs {
            title: &name,
            source: venue,
            indicators: &chart.indicators,
            scripts: chart.chart.pine_instances(),
            overlays: &chart.overlays,
            drawings: &chart.drawings,
            price: chart.chart.appearance().price_format(),
            daily: (!chart.timeframe_in(self.shared_timeframe).is_intraday()).then(|| chart.grid()),
        };
        // The menu and the selection speak of every row, those the filter leaves out included.
        let every = chart::object_tree::every(&inputs);
        let rows = chart::object_tree::matching(&every, &self.context.tree.filter);
        let selected = self.tools.selected_on(chart_id);
        let actions = tree_view::show(ui, &mut self.context.tree, &title, &rows, &every, &selected);
        for action in actions {
            self.apply_tree_action(ui.ctx(), chart_id, action);
        }
    }

    /// What the user did in the Object Tree, through the paths the chart's own controls use.
    fn apply_tree_action(&mut self, ctx: &Context, chart_id: u64, action: TreeAction) {
        let Some(index) = self.chart_index(chart_id) else {
            return;
        };
        let drawing = |workspace: &Self, id: u64| {
            workspace.charts[index]
                .drawings
                .iter()
                .find(|candidate| candidate.stored_id() == id)
                .cloned()
        };
        match action {
            TreeAction::Close => self.context.tree_chart = None,
            TreeAction::Select(_) => self.focus_chart(chart_id),
            TreeAction::Pick(ids) => {
                self.select_drawings(chart_id, ids);
                self.focus_chart(chart_id);
            }
            TreeAction::Settings(TreeKey::Drawing(id)) => {
                self.open_drawing_properties(chart_id, id);
            }
            // An indicator's and a compared market's are what their legend rows open.
            TreeAction::Settings(TreeKey::Indicator(key)) => {
                self.open_indicator_settings(ctx, chart_id, key);
            }
            TreeAction::Settings(TreeKey::Overlay(id)) => {
                let action = Action::ConfigureOverlay(id, pointer_anchor(ctx));
                self.apply_indicator_action(chart_id, &action);
            }
            TreeAction::Settings(_) => {}
            TreeAction::ToggleShown(TreeKey::Indicator(IndicatorKey::BuiltIn(indicator))) => {
                self.edit_built_ins(chart_id, |config| indicator.toggle_visible(config));
            }
            TreeAction::ToggleShown(TreeKey::Indicator(IndicatorKey::Script(id))) => {
                self.toggle_script(chart_id, id);
            }
            TreeAction::ToggleShown(TreeKey::Overlay(id)) => {
                // One undo step, from `apply_overlay_command` itself.
                if let Some(visible) = self.charts[index].overlays.get(id).map(|o| o.visible) {
                    self.apply_overlay_command(chart_id, OverlayCommand::SetVisible(id, !visible));
                }
            }
            TreeAction::ToggleShown(_) => {}
            TreeAction::SetShown(ids, shown) => {
                self.change_drawings(chart_id, &ids, |drawing| drawing.set_hidden(!shown));
            }
            TreeAction::SetLocked(ids, locked) => {
                self.change_drawings(chart_id, &ids, |drawing| drawing.set_locked(locked));
            }
            TreeAction::Delete(TreeKey::Drawing(id)) => {
                if drawing(self, id).is_some_and(|d| !d.locked()) {
                    self.apply_drawing_commands(chart_id, vec![DrawingCommand::Remove(id)]);
                    self.tools.deselect(id);
                }
            }
            TreeAction::Share(ids, reach) => self.share_drawings(chart_id, &ids, reach),
            TreeAction::DeleteDrawings(ids) => self.remove_drawings(chart_id, ids),
            // Nothing to group is not a refusal to explain.
            TreeAction::Group(items) if items.is_empty() => {}
            TreeAction::Group(items) => {
                let drawings = &self.charts[index].drawings;
                let name = groups::free_name(drawings, |n| tr!("Group {number}", number = n));
                let id = new_group_id();
                let command = DrawingCommand::Group { items, id, name };
                self.apply_drawing_commands(chart_id, vec![command]);
                let tree = groups::build(&self.charts[index].drawings);
                let Some(group) = groups::group(&tree, id) else {
                    let number = MAX_GROUP_DEPTH;
                    self.say(
                        tr!("Groups nest up to {number} deep.", number = number),
                        true,
                    );
                    return;
                };
                let members = group.members();
                // A group just made is shown with what it holds.
                self.context.tree.opened.insert(id);
                self.context.tree.picked = vec![groups::Item::Group(id)];
                self.select_drawings(chart_id, members);
            }
            TreeAction::Move { items, place } => {
                let command = DrawingCommand::Move { items, place };
                self.apply_drawing_commands(chart_id, vec![command]);
            }
            TreeAction::Rename(TreeKey::Group(id), name) => {
                let command = DrawingCommand::RenameGroup { id, name };
                self.apply_drawing_commands(chart_id, vec![command]);
            }
            TreeAction::Rename(TreeKey::Drawing(id), name) => {
                let command = DrawingCommand::RenameDrawing { id, name };
                self.apply_drawing_commands(chart_id, vec![command]);
            }
            TreeAction::Rename(..) => {}
            TreeAction::Clone(ids) => {
                self.focus_chart(chart_id);
                // A copy made while drawings are hidden would not be seen.
                self.tools.reveal_all();
                self.charts[index].chart.clone_drawings(ids);
            }
            TreeAction::Copy(ids) => {
                self.select_drawings(chart_id, ids);
                self.copy_selection(ctx);
            }
            TreeAction::Delete(TreeKey::Indicator(IndicatorKey::BuiltIn(indicator))) => {
                self.edit_built_ins(chart_id, |config| indicator.set_applied(config, false));
            }
            TreeAction::Delete(TreeKey::Indicator(IndicatorKey::Script(id))) => {
                self.edit_script(chart_id, &ScriptCommand::Remove(id));
            }
            TreeAction::Delete(TreeKey::Overlay(id)) => {
                self.apply_overlay_command(chart_id, OverlayCommand::Remove(id));
            }
            TreeAction::Delete(_) => {}
            TreeAction::Reorder(id, step) => {
                self.apply_drawing_commands(
                    chart_id,
                    vec![DrawingCommand::Reorder {
                        ids: vec![id],
                        step,
                    }],
                );
            }
            TreeAction::Drop {
                key: TreeKey::Overlay(id),
                over: TreeKey::Overlay(over),
            } => {
                if let Some(to) = self.charts[index].overlays.position(over) {
                    self.apply_overlay_command(chart_id, OverlayCommand::Move(id, Move::To(to)));
                }
            }
            TreeAction::Drop {
                key: TreeKey::Indicator(IndicatorKey::Script(id)),
                over: TreeKey::Indicator(IndicatorKey::Script(over)),
            } => {
                let scripts = self.charts[index].chart.pine_instances();
                let place = |id: u64| scripts.iter().position(|script| script.id == id);
                if let Some(to) = place(over) {
                    self.edit_script(chart_id, &ScriptCommand::MoveTo(id, to));
                }
            }
            TreeAction::Drop { .. } => {}
        }
    }

    /// Opens an indicator's settings as its legend row does: a script's own popover, beside what
    /// asked for it, or the chart settings' Indicators page.
    fn open_indicator_settings(&mut self, ctx: &Context, chart_id: u64, key: IndicatorKey) {
        let action = match key {
            IndicatorKey::Script(id) => Action::ConfigureScript(id, pointer_anchor(ctx)),
            IndicatorKey::BuiltIn(_) => Action::OpenIndicatorSettings,
        };
        self.apply_indicator_action(chart_id, &action);
    }

    /// Changes each of the drawings `ids` as one undo step.
    fn change_drawings(&mut self, chart_id: u64, ids: &[u64], change: impl Fn(&mut Drawing)) {
        let Some(index) = self.chart_index(chart_id) else {
            return;
        };
        let commands = self.charts[index]
            .drawings
            .iter()
            .filter(|drawing| ids.contains(&drawing.id()))
            .map(|drawing| {
                let mut changed = drawing.clone();
                change(&mut changed);
                DrawingCommand::Replace {
                    id: drawing.id(),
                    drawing: changed,
                }
            })
            .collect();
        self.apply_drawing_commands(chart_id, commands);
    }

    // MARK: Removing indicators

    /// Puts the chart's built-in indicators on the undo stack before they change.
    /// Changes a chart's built-in indicators; a change that makes a difference is one undo step.
    /// Returns whether there is such a chart.
    pub(in crate::workspace) fn edit_built_ins(
        &mut self,
        chart_id: u64,
        edit: impl FnOnce(&mut IndicatorConfig),
    ) -> bool {
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            return false;
        };
        let before = Snapshot::built_ins_of(chart);
        let was = chart.indicators;
        edit(&mut chart.indicators);
        if chart.indicators != was {
            self.history.record(chart_id, before);
        }
        true
    }

    /// Removes the chart's built-in indicators, scripts and compared markets as one undo step.
    fn remove_all_indicators(&mut self, chart_id: u64) {
        self.script_setups.forget_chart(chart_id);
        let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) else {
            return;
        };
        // A chart that takes no indicators has none on it, and those that wait are not removed.
        let mut parts = if chart.takes_indicators() {
            vec![Snapshot::built_ins_of(chart), Snapshot::scripts_of(chart)]
        } else {
            Vec::new()
        };
        // With no compared markets left the axis goes back to Regular, and undo puts it back.
        let reverts = reverts_to_regular(chart.scale_mode);
        if !chart.overlays.is_empty() {
            parts.push(Snapshot::Overlays {
                list: chart.overlays.clone(),
                scale_mode: reverts.then_some(chart.scale_mode),
            });
        }
        let before = Snapshot::All(parts);
        self.history.record(chart_id, before);
        if let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) {
            for indicator in BuiltIn::ALL {
                indicator.set_applied(&mut chart.indicators, false);
            }
            chart.chart.set_pine_instances(Vec::new());
            if !chart.overlays.is_empty() && reverts {
                chart.scale_mode = PriceScaleMode::Regular;
            }
            chart.overlays = crate::model::overlay::OverlayList::new();
        }
    }

    /// The confirmation behind "Remove N indicators". The scripts' saved source and their alert
    /// subscriptions are left alone: only the chart's instances go, and Undo brings them back.
    fn confirm_indicators_removal(&mut self, ctx: &Context) {
        let Some(chart_id) = self.context.confirm_remove_indicators else {
            return;
        };
        let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) else {
            self.context.confirm_remove_indicators = None;
            return;
        };
        let applied = BuiltIn::ALL
            .iter()
            .filter(|indicator| indicator.applied(&chart.indicators))
            .count();
        let scripts = chart.chart.pine_instances().len();
        let compared = chart.overlays.len();
        let count = applied + scripts + compared;
        if count == 0 {
            self.context.confirm_remove_indicators = None;
            return;
        }
        let message = match compared {
            0 => tr_n!(
                count,
                "{count} indicator will be removed from this chart. Saved scripts are kept, and you can undo it.",
                "{count} indicators will be removed from this chart. Saved scripts are kept, and you can undo it."
            ),
            1 => tr_n!(
                count,
                "{count} indicator, the compared symbol included, will be removed from this chart. Saved scripts are kept, and you can undo it.",
                "{count} indicators, the compared symbol included, will be removed from this chart. Saved scripts are kept, and you can undo it."
            ),
            n => tr_n!(
                count,
                "{count} indicator, the {compared} compared symbols included, will be removed from this chart. Saved scripts are kept, and you can undo it.",
                "{count} indicators, the {compared} compared symbols included, will be removed from this chart. Saved scripts are kept, and you can undo it.",
                compared = n
            ),
        };
        let result = ui::kit::confirm(
            ctx,
            Id::unique(("remove-indicators", self.id)),
            &ui::kit::Confirm {
                icon: ui::icons::Icon::Trash,
                title: tr!("Remove all indicators?"),
                message: &message,
                destructive: tr!("Remove All"),
            },
        );
        match result {
            Some(ui::kit::ConfirmOutcome::Confirmed) => {
                self.context.confirm_remove_indicators = None;
                self.remove_all_indicators(chart_id);
            }
            Some(ui::kit::ConfirmOutcome::Cancelled) => {
                self.context.confirm_remove_indicators = None;
            }
            None => {}
        }
    }
}

/// An anchor where the pointer is, for a popover asked for by a menu row or a button elsewhere.
fn pointer_anchor(ctx: &Context) -> Rect {
    Rect::from_min_size(ctx.pointer_latest_pos().unwrap_or_default(), Vec2::ZERO)
}

/// `current` with `id` toggled in or out.
fn toggled(current: Option<u64>, id: u64) -> Option<u64> {
    if current == Some(id) { None } else { Some(id) }
}

#[cfg(test)]
mod tests;
