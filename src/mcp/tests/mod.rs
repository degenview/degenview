//! End-to-end tests over a real loopback socket, with a stub standing in for the app thread.

use crate::host::mcp;
use crate::http_server::port_is_freed;
use crate::mcp::McpServer;
use crate::mcp::alert::AlertCommand;
use crate::mcp::bridge::{self, McpCommand, McpError, McpReply};
use crate::mcp::chart::ChartCommand;
use crate::mcp::market::WatchlistCommand;
use crate::mcp::paper::PaperCommand;
use crate::mcp::pine::PineCommand;
use crate::mcp::portfolio::PortfolioCommand;
use crate::mcp::replay::ReplayRequest;
use crate::mcp::snapshot::SnapshotCommand;
use crate::mcp::state::McpShared;
use crate::mcp::transport::auth::verifier_hex;
use crate::mcp::types::{
    AddChartResult, AddChartStatus, AddIndicatorResult, AlertChangeResult, AlertChangeStatus,
    AlertConditionKind, AlertFrequencyKind, AlertInfo, AlertStatus, AlertsResult,
    AppliedPineDetail, AppliedPineInfo, AppliedPineList, ChartsResult, CreateAlertResult,
    CreateAlertStatus, DrawingsStatus, IndicatorStatus, IndicatorsInfo, InstanceStatus,
    PineAlertsResult, PineReportResult, PineStylesResult, RunStatus, ScriptStatus,
    UpdateAlertResult, UpdateAlertStatus, WorkspaceInfo,
};
use crate::model::mcp::{McpClient, Permission, PermissionSet};
use degenview_market_core::InstrumentId;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// `(workspace, chart, indicator id, EMA period)` as the stub app received it.
type IndicatorCall = (u64, u64, String, Option<usize>);

/// What the stub app holds and records, shared with the tests.
#[derive(Default)]
struct Stub {
    alerts: Mutex<Vec<AlertInfo>>,
    /// Alert commands that reached the app: `create`, `pause`, `resume`, `delete`.
    alert_calls: Mutex<Vec<String>>,
    /// Pine commands that reached the app, by kind.
    pine_calls: Mutex<Vec<String>>,
    /// Scripts the app was asked to apply to a chart.
    applied: Mutex<Vec<crate::mcp::pine::ScriptToApply>>,
    /// `(inputs, visible)` the app was asked to change on an applied script.
    instance_updates: Mutex<Vec<(Option<crate::mcp::pine::InputArgs>, Option<bool>)>>,
    /// The strategy properties the app was asked to set on an applied script.
    property_updates:
        Mutex<Vec<Option<crate::model::pine::strategy_properties::StrategyProperties>>>,
    /// The one chart (workspace 1, chart 2) the candle and drawing tools run against.
    chart: Mutex<StubChart>,
    /// Candle and drawing commands that reached the app, by kind.
    draw_calls: Mutex<Vec<String>>,
    /// The watchlists the app holds: the real store over an in-memory database.
    watchlists: StubWatchlists,
    paper: StubPaper,
    portfolio: StubPortfolio,
    /// The replay clock over the stub chart's thirty bars.
    replay: Mutex<crate::model::ReplayEngine>,
    /// Polls seen per picture job: the first answers `pending`, the next the picture.
    snapshot_polls: Mutex<std::collections::HashMap<u64, u32>>,
}

/// The paper-trading host the stub app serves: the real host over an in-memory database.
struct StubPaper(
    Mutex<crate::host::paper::PaperHost>,
    Mutex<mcp::paper::OrderMemory>,
    crate::store::SharedStore,
);

impl Default for StubPaper {
    fn default() -> Self {
        let shared = crate::store::SharedStore::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("store"),
        ));
        Self(
            Mutex::new(crate::host::paper::PaperHost::load(shared.clone())),
            Mutex::new(mcp::paper::OrderMemory::default()),
            shared,
        )
    }
}

/// The portfolio host the stub app serves: the real host over an in-memory database.
struct StubPortfolio(Mutex<crate::host::portfolio::PortfolioHost>);

impl Default for StubPortfolio {
    fn default() -> Self {
        let shared = crate::store::SharedStore::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("store"),
        ));
        Self(Mutex::new(crate::host::portfolio::PortfolioHost::load(
            shared,
        )))
    }
}

struct StubWatchlists(Mutex<crate::store::watchlist::WatchlistStore>);

impl Default for StubWatchlists {
    fn default() -> Self {
        let shared = crate::store::SharedStore::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("store"),
        ));
        Self(Mutex::new(crate::store::watchlist::WatchlistStore::new(
            shared,
        )))
    }
}

/// The picture the stub hands out: the eight-byte PNG signature and a few bytes after it.
const STUB_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDRstub";

/// 2025-10-20T00:00:00Z.
const T0: i64 = 1_760_918_400_000;
const DAY: i64 = 86_400_000;

/// Thirty daily bars, then whatever the tests draw on them.
struct StubChart {
    candles: Vec<degenview_market_core::Kline>,
    drawings: Vec<crate::model::Drawing>,
    next_id: u64,
}

impl Default for StubChart {
    fn default() -> Self {
        Self {
            candles: (0..30)
                .map(|day| {
                    // A zig-zag with a swing low every ten days (5, 15, 25) and shallower dips between.
                    let wave = [0.0, 2.0, 4.0, 2.0, 1.0, -3.0, 1.0, 3.0, 5.0, 4.0];
                    let base = 100.0 + wave[(day % 10) as usize] + day as f64 * 0.5;
                    degenview_market_core::Kline {
                        open_time: T0 + day * DAY,
                        close_time: T0 + (day + 1) * DAY - 1,
                        open: base,
                        high: base + 2.0,
                        low: base - 2.0,
                        close: base + 1.0,
                        volume: 100.0 + day as f64,
                    }
                })
                .collect(),
            drawings: Vec::new(),
            next_id: 1,
        }
    }
}

fn stub_drawings_changed(stub: &Stub, status: DrawingsStatus, ids: &[u64]) -> McpReply {
    let chart = stub.chart.lock().unwrap();
    McpReply::DrawingsChanged(Box::new(crate::mcp::types::DrawingsChangeResult {
        workspace_id: "1".into(),
        chart_id: "2".into(),
        status,
        drawing_ids: ids.iter().map(u64::to_string).collect(),
        drawings: chart
            .drawings
            .iter()
            .filter(|drawing| ids.contains(&drawing.id()))
            .filter_map(crate::mcp::chart::data::drawing_info)
            .collect(),
        total_drawings: crate::mcp::chart::data::counted(&chart.drawings),
    }))
}

fn stub_chart_known(workspace_id: u64, chart_id: u64) -> Result<(), McpError> {
    if workspace_id == 1 && chart_id == 2 {
        Ok(())
    } else {
        Err(McpError::NotFound("No such chart".into()))
    }
}

pub struct Harness {
    /// Where this harness's scripts live; removed on drop.
    pub scripts_root: std::path::PathBuf,
    pub shared: Arc<McpShared>,
    bridge: crate::mcp::bridge::BridgeClient,
    pub port: u16,
    pub added: Arc<Mutex<Vec<(u64, InstrumentId)>>>,
    pub indicators: Arc<Mutex<Vec<IndicatorCall>>>,
    stub: Arc<Stub>,
    server: Option<McpServer>,
    stop_app: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    confirmations: Arc<Mutex<crate::host::mcp::confirmation::ConfirmationHost>>,
    app: Option<JoinHandle<()>>,
}

fn client(id: &str, token: &str, permissions: &[Permission]) -> McpClient {
    McpClient {
        id: id.into(),
        name: format!("client {id}"),
        verifier: verifier_hex(token),
        permissions: PermissionSet::of(permissions.iter().copied()),
        created_at_ms: 0,
        last_used_ms: None,
        remote_allowed: false,
        allowed_cidrs: Vec::new(),
    }
}

impl Harness {
    /// `clients`: `(id, token, grants)`. The global cap allows everything unless changed later.
    pub fn start(clients: &[(&str, &str, &[Permission])]) -> Self {
        let shared = McpShared::new();
        shared.replace(
            clients
                .iter()
                .map(|(id, token, perms)| client(id, token, perms))
                .collect(),
            PermissionSet::of(Permission::ALL),
        );
        let scripts_root = std::env::temp_dir().join(format!(
            "degenview-mcp-e2e-{}",
            crate::model::watchlist::new_id()
        ));
        let locator_root = scripts_root.clone();
        shared.set_script_locator(Box::new(move || Some(script_store_at(&locator_root))));
        let (bridge, inbox) = bridge::channel(shared.clone(), Arc::new(|| {}));
        let server = McpServer::start(shared.clone(), bridge.clone(), 0).expect("server starts");
        let port = match shared.status() {
            crate::mcp::state::McpStatus::Running { port } => port,
            other => panic!("not running: {other:?}"),
        };
        let stub = Arc::new(Stub::default());
        let added = Arc::new(Mutex::new(Vec::new()));
        let indicators = Arc::new(Mutex::new(Vec::new()));
        let stop_app = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        // The questions high-impact calls raise. Off unless a test turns it on, so the tests of
        // the tools themselves are not each interrupted by one.
        shared.set_require_confirmation(false);
        let confirmations = Arc::new(Mutex::new(
            crate::host::mcp::confirmation::ConfirmationHost::new(shared.clone()),
        ));
        let app = {
            let shared = shared.clone();
            let added = added.clone();
            let indicators = indicators.clone();
            let stub = stub.clone();
            let root = scripts_root.clone();
            let stop = stop_app.clone();
            let paused = paused.clone();
            let confirmations = confirmations.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if let Ok(mut host) = confirmations.lock() {
                        host.tick(Instant::now());
                    }
                    let batch = if paused.load(Ordering::Acquire) {
                        Vec::new()
                    } else {
                        inbox.take(8)
                    };
                    for request in batch {
                        let added = added.clone();
                        let indicators = indicators.clone();
                        let stub = stub.clone();
                        let root = root.clone();
                        let confirmations = confirmations.clone();
                        let client_id = request.client_id.clone();
                        let name = shared.client_name(&client_id);
                        let data = shared.data();
                        request.run(&shared, move |command, origin| {
                            // The same gate the app runs, with a stand-in description.
                            crate::host::mcp::confirmation::gate_command(
                                &confirmations,
                                Instant::now(),
                                &client_id,
                                &name,
                                origin.remote,
                                &command,
                                || {
                                    use crate::mcp::confirm::Operation;
                                    let operation = match crate::mcp::confirm::tool_of(&command) {
                                        Some("degenview_remove_chart") => Operation::RemoveChart,
                                        _ => Operation::DeleteAlert,
                                    };
                                    Ok(crate::mcp::confirm::Summary::new(
                                        operation,
                                        "the stub's target",
                                    ))
                                },
                            )?;
                            if let McpCommand::Data(command) = command {
                                return data_app(command, data);
                            }
                            stub_app(command, &added, &indicators, &stub, &root)
                        });
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            })
        };
        Self {
            scripts_root,
            shared,
            bridge,
            port,
            added,
            indicators,
            stub,
            server: Some(server),
            stop_app,
            paused,
            confirmations,
            app: Some(app),
        }
    }

    /// Opens a session of the assistant built into the app, as the app would.
    pub fn in_app(&self, mode: crate::model::mcp::InAppMode) -> crate::mcp::inapp::Session {
        crate::mcp::inapp::Session::open(
            self.shared.clone(),
            self.bridge.clone(),
            mode,
            Some(Arc::new(crate::host::mcp::confirmation::HostApprovals(
                self.confirmations.clone(),
            ))),
        )
        .expect("session opens")
    }

    /// The questions the stub app has open; a test answers them as the user would.
    pub fn confirmations(
        &self,
    ) -> std::sync::MutexGuard<'_, crate::host::mcp::confirmation::ConfirmationHost> {
        self.confirmations.lock().unwrap()
    }

    /// Turns the approval step on for a test (the harness starts with it off).
    pub fn require_confirmation(&self, required: bool) {
        self.shared.set_require_confirmation(required);
    }

    /// While paused the stub app takes nothing from the bridge, so calls stay queued.
    pub fn pause_app(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    /// Candle, drawing and chart-control commands that reached the stub app, in order.
    pub fn draw_calls(&self) -> Vec<String> {
        self.stub.draw_calls.lock().unwrap().clone()
    }

    /// The database behind the stub paper host, to seed what another Mac would have written.
    pub fn paper_store(&self) -> crate::store::SharedStore {
        self.stub.paper.2.clone()
    }

    /// The paper host behind the stub app, to seed accounts and orders.
    pub fn paper(&self) -> std::sync::MutexGuard<'_, crate::host::paper::PaperHost> {
        self.stub.paper.0.lock().unwrap()
    }

    /// The portfolio host behind the stub app, to seed portfolios and transactions.
    pub fn portfolio(&self) -> std::sync::MutexGuard<'_, crate::host::portfolio::PortfolioHost> {
        self.stub.portfolio.0.lock().unwrap()
    }

    /// The stub chart (workspace 1, chart 2), to seed what a person drew.
    fn stub_chart(&self) -> std::sync::MutexGuard<'_, StubChart> {
        self.stub.chart.lock().unwrap()
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    pub fn stop_server(&mut self) {
        if let Some(mut server) = self.server.take() {
            server.stop();
        }
    }
}

/// The script library a harness serves, so tests never read the user's own scripts.
pub fn script_store_at(root: &std::path::Path) -> crate::store::scripts::ScriptStore {
    crate::store::scripts::ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"))
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.scripts_root);
        self.stop_server();
        self.stop_app.store(true, Ordering::Release);
        if let Some(app) = self.app.take() {
            let _ = app.join();
        }
    }
}

fn instance_changed(status: InstanceStatus, instance_id: &str) -> McpReply {
    McpReply::PineInstanceChanged(Box::new(crate::mcp::types::PineInstanceChangeResult {
        status,
        instance_id: instance_id.into(),
        confirm_inputs_at_default: Vec::new(),
        chart: AppliedPineList {
            workspace_id: "1".into(),
            chart_id: "2".into(),
            instrument: "BINANCE:BTCUSDT".into(),
            timeframe: "1D".into(),
            instances: Vec::new(),
        },
    }))
}

/// The data tools' changes run as the app runs them, on the world the test gave the server.
fn data_app(
    command: crate::mcp::data::DataCommand,
    world: Arc<dyn crate::mcp::data::DataWorld>,
) -> Result<McpReply, McpError> {
    mcp::data::run(
        command,
        world.as_ref(),
        |_, definition| {
            world.keep_for_test(definition);
            Ok(())
        },
        1_800_000_000_000,
    )
}

fn stub_app(
    command: McpCommand,
    added: &Mutex<Vec<(u64, InstrumentId)>>,
    indicators: &Mutex<Vec<IndicatorCall>>,
    stub: &Stub,
    scripts_root: &std::path::Path,
) -> Result<McpReply, McpError> {
    match command {
        McpCommand::Data(_) => unreachable!("run by `data_app`"),
        McpCommand::Chart(ChartCommand::ListWorkspaces) => {
            Ok(McpReply::Workspaces(vec![WorkspaceInfo {
                workspace_id: "1".into(),
                title: "Unnamed".into(),
                chart_count: 0,
                active: true,
                timeframe: "1D".into(),
            }]))
        }
        McpCommand::Snapshot(SnapshotCommand::Begin {
            workspace_id,
            chart_id,
            scale,
        }) => {
            stub_chart_known(workspace_id, chart_id)?;
            stub.draw_calls
                .lock()
                .unwrap()
                .push(format!("snapshot:{scale:?}"));
            let factor = scale.factor() as u32;
            stub.snapshot_polls.lock().unwrap().insert(7, 0);
            Ok(McpReply::SnapshotStarted(
                crate::mcp::snapshot::SnapshotStarted {
                    job_id: 7,
                    width: 640 * factor,
                    height: 400 * factor,
                },
            ))
        }
        McpCommand::Snapshot(SnapshotCommand::Poll { job_id }) => {
            let mut polls = stub.snapshot_polls.lock().unwrap();
            let Some(seen) = polls.get_mut(&job_id) else {
                return Err(McpError::NotFound("No such picture job".into()));
            };
            *seen += 1;
            if *seen < 2 {
                return Ok(McpReply::SnapshotProgress(
                    crate::mcp::snapshot::SnapshotProgress::Pending,
                ));
            }
            polls.remove(&job_id);
            Ok(McpReply::SnapshotProgress(
                crate::mcp::snapshot::SnapshotProgress::Ready {
                    png: Arc::new(STUB_PNG.to_vec()),
                    width: 640,
                    height: 400,
                },
            ))
        }
        McpCommand::Replay(ReplayRequest::Get { workspace_id }) => {
            if workspace_id != 1 {
                return Err(McpError::NotFound("No such workspace".into()));
            }
            let engine = stub.replay.lock().unwrap();
            Ok(McpReply::Replay(crate::mcp::replay::replay_result(
                1,
                "1D",
                &engine.view(false),
            )))
        }
        McpCommand::Replay(ReplayRequest::Control {
            workspace_id,
            command,
        }) => {
            use crate::model::{ReplayCommand, ReplayStart};
            if workspace_id != 1 {
                return Err(McpError::NotFound("No such workspace".into()));
            }
            let mut engine = stub.replay.lock().unwrap();
            let clock = match command {
                ReplayCommand::Start { chart_id, at } => {
                    if chart_id.is_some_and(|id| id != 2) {
                        return Err(McpError::NotFound("No such chart".into()));
                    }
                    let timeline: Vec<i64> = stub
                        .chart
                        .lock()
                        .unwrap()
                        .candles
                        .iter()
                        .map(|bar| bar.open_time)
                        .collect();
                    let requested = match at {
                        ReplayStart::First => timeline[0],
                        ReplayStart::At(time) => time,
                    };
                    engine.start(requested, "BTCUSDT", timeline);
                    return Ok(McpReply::Replay(crate::mcp::replay::replay_result(
                        1,
                        "1D",
                        &engine.view(false),
                    )));
                }
                ReplayCommand::Play => crate::model::ClockCommand::Play,
                ReplayCommand::Pause => crate::model::ClockCommand::Pause,
                ReplayCommand::StepForward(steps) => crate::model::ClockCommand::StepForward(steps),
                ReplayCommand::StepBack(steps) => crate::model::ClockCommand::StepBack(steps),
                ReplayCommand::Restart => crate::model::ClockCommand::Restart,
                ReplayCommand::Seek(time) => crate::model::ClockCommand::Seek(time),
                ReplayCommand::SetSpeed(speed) => crate::model::ClockCommand::SetSpeed(speed),
                ReplayCommand::Stop => crate::model::ClockCommand::Stop,
            };
            if !engine.apply(clock) {
                return Err(McpError::Conflict("No replay is running".into()));
            }
            Ok(McpReply::Replay(crate::mcp::replay::replay_result(
                1,
                "1D",
                &engine.view(false),
            )))
        }
        McpCommand::Portfolio(PortfolioCommand::List) => {
            let host = stub.portfolio.0.lock().unwrap();
            mcp::portfolio::list_portfolios(&host).map(McpReply::Portfolios)
        }
        McpCommand::Portfolio(PortfolioCommand::GetHoldings { portfolio_id }) => {
            let host = stub.portfolio.0.lock().unwrap();
            mcp::portfolio::portfolio_holdings_base(&host, portfolio_id, 0)
                .map(|base| McpReply::PortfolioHoldings(Box::new(base)))
        }
        McpCommand::Portfolio(PortfolioCommand::ListTransactions {
            portfolio_id,
            asset,
            offset,
            limit,
        }) => {
            let host = stub.portfolio.0.lock().unwrap();
            mcp::portfolio::portfolio_transactions(
                &host,
                portfolio_id,
                asset.as_deref(),
                offset,
                limit,
            )
            .map(|result| McpReply::PortfolioTransactions(Box::new(result)))
        }
        McpCommand::Paper(PaperCommand::PlaceOrder {
            request,
            dry_run,
            request_id,
        }) => {
            let mut host = stub.paper.0.lock().unwrap();
            let mut memory = stub.paper.1.lock().unwrap();
            mcp::paper::place_paper_order(
                &mut host,
                &mut memory,
                *request,
                dry_run,
                request_id.as_deref(),
            )
            .map(|result| McpReply::PaperOrder(Box::new(result)))
        }
        McpCommand::Paper(PaperCommand::ModifyOrder { order_id, changes }) => {
            let mut host = stub.paper.0.lock().unwrap();
            mcp::paper::modify_paper_order(&mut host, order_id, changes)
                .map(|result| McpReply::PaperChange(Box::new(result)))
        }
        McpCommand::Paper(PaperCommand::CancelOrders {
            account_id,
            order_ids,
        }) => {
            let mut host = stub.paper.0.lock().unwrap();
            mcp::paper::cancel_paper_orders(&mut host, account_id, order_ids.as_deref())
                .map(|result| McpReply::PaperChange(Box::new(result)))
        }
        McpCommand::Paper(PaperCommand::ClosePositions {
            account_id,
            instrument_key,
        }) => {
            let mut host = stub.paper.0.lock().unwrap();
            mcp::paper::close_paper_positions(&mut host, account_id, instrument_key.as_deref())
                .map(|result| McpReply::PaperChange(Box::new(result)))
        }
        McpCommand::Paper(PaperCommand::ListAccounts) => {
            let host = stub.paper.0.lock().unwrap();
            mcp::paper::list_paper_accounts(&host).map(McpReply::PaperAccounts)
        }
        McpCommand::Paper(PaperCommand::GetAccount { account_id }) => {
            let host = stub.paper.0.lock().unwrap();
            mcp::paper::get_paper_account(&host, account_id)
                .map(|detail| McpReply::PaperAccount(Box::new(detail)))
        }
        McpCommand::Paper(PaperCommand::ListHistory {
            account_id,
            closed_trades,
            offset,
            limit,
        }) => {
            let host = stub.paper.0.lock().unwrap();
            if closed_trades {
                mcp::paper::paper_trades(&host, account_id, offset, limit)
                    .map(|result| McpReply::PaperTrades(Box::new(result)))
            } else {
                mcp::paper::paper_fills(&host, account_id, offset, limit)
                    .map(|result| McpReply::PaperFills(Box::new(result)))
            }
        }
        McpCommand::Watchlist(WatchlistCommand::List) => {
            let store = stub.watchlists.0.lock().unwrap();
            mcp::watchlist::list_watchlists(&store).map(McpReply::Watchlists)
        }
        McpCommand::Watchlist(WatchlistCommand::Get {
            watchlist_id,
            offset,
            limit,
        }) => {
            let store = stub.watchlists.0.lock().unwrap();
            mcp::watchlist::get_watchlist(&store, watchlist_id, offset, limit)
                .map(|page| McpReply::Watchlist(Box::new(page)))
        }
        McpCommand::Watchlist(WatchlistCommand::Create { name, markets }) => {
            let mut store = stub.watchlists.0.lock().unwrap();
            mcp::watchlist::create_watchlist(&mut store, &name, markets)
                .map(|result| McpReply::WatchlistChanged(Box::new(result)))
        }
        McpCommand::Watchlist(WatchlistCommand::Update {
            watchlist_id,
            changes,
        }) => {
            let mut store = stub.watchlists.0.lock().unwrap();
            mcp::watchlist::update_watchlist(&mut store, watchlist_id, *changes)
                .map(|result| McpReply::WatchlistChanged(Box::new(result)))
        }
        McpCommand::Watchlist(WatchlistCommand::Delete { watchlist_id }) => {
            let mut store = stub.watchlists.0.lock().unwrap();
            mcp::watchlist::delete_watchlist(&mut store, watchlist_id)
                .map(|result| McpReply::WatchlistChanged(Box::new(result)))
        }
        McpCommand::Chart(ChartCommand::ListCharts { workspace_id: 1 }) => {
            Ok(McpReply::Charts(ChartsResult {
                workspace_id: "1".into(),
                charts: Vec::new(),
            }))
        }
        McpCommand::Chart(ChartCommand::ListCharts { .. }) => {
            Err(McpError::NotFound("No such workspace".into()))
        }
        McpCommand::Alert(AlertCommand::CommandOutcome { .. }) => Ok(McpReply::AlertCommand(
            crate::mcp::alert::AlertCommandOutcome::Applied,
        )),
        McpCommand::Alert(AlertCommand::List { only }) => {
            let alerts = stub.alerts.lock().unwrap();
            let matching: Vec<_> = alerts
                .iter()
                .filter(|alert| only.is_none_or(|id| alert.alert_id == id.to_string()))
                .cloned()
                .collect();
            Ok(McpReply::Alerts(AlertsResult {
                total: matching.len(),
                truncated: false,
                alerts: matching,
            }))
        }
        McpCommand::Alert(AlertCommand::Create(request)) => {
            stub.alert_calls.lock().unwrap().push("create".into());
            let mut alerts = stub.alerts.lock().unwrap();
            let condition = kind_of(request.way);
            if let Some(existing) = alerts.iter().find(|alert| {
                alert.instrument == request.instrument.key()
                    && alert.condition == condition
                    && alert.target_price.as_deref() == Some(request.target_text.as_str())
            }) {
                return Ok(McpReply::AlertCreated(CreateAlertResult {
                    status: CreateAlertStatus::AlreadyExists,
                    alert: existing.clone(),
                    command_id: None,
                }));
            }
            let alert = AlertInfo {
                alert_id: (1000 + alerts.len()).to_string(),
                instrument: request.instrument.key(),
                source: "binance".into(),
                symbol: request.instrument.symbol.clone(),
                condition,
                target_price: Some(request.target_text.clone()),
                percent: None,
                reference_price: None,
                currency: request
                    .currency
                    .map_or("USD", |currency| currency.code())
                    .into(),
                frequency: AlertFrequencyKind::Once,
                status: AlertStatus::Active,
                note: request.note.clone(),
                sends_to_webhooks: false,
                created_at: "2026-10-12T10:00:00Z".into(),
                updated_at: "2026-10-12T10:00:00Z".into(),
                last_triggered_at: None,
            };
            alerts.push(alert.clone());
            Ok(McpReply::AlertCreated(CreateAlertResult {
                status: CreateAlertStatus::Queued,
                alert,
                command_id: None,
            }))
        }
        McpCommand::Pine(PineCommand::ListInstances { .. })
        | McpCommand::Pine(PineCommand::GetInstance { .. })
        | McpCommand::Pine(PineCommand::GetStyles { .. })
        | McpCommand::Pine(PineCommand::GetReport { .. }) => {
            let (workspace_id, chart_id, instance_id, kind) = match &command {
                McpCommand::Pine(PineCommand::ListInstances {
                    workspace_id,
                    chart_id,
                }) => (*workspace_id, *chart_id, None, "list"),
                McpCommand::Pine(PineCommand::GetInstance {
                    workspace_id,
                    chart_id,
                    instance_id,
                }) => (*workspace_id, *chart_id, Some(*instance_id), "detail"),
                McpCommand::Pine(PineCommand::GetStyles {
                    workspace_id,
                    chart_id,
                    instance_id,
                }) => (*workspace_id, *chart_id, Some(*instance_id), "styles"),
                McpCommand::Pine(PineCommand::GetReport {
                    workspace_id,
                    chart_id,
                    instance_id,
                    ..
                }) => (*workspace_id, *chart_id, Some(*instance_id), "report"),
                _ => unreachable!(),
            };
            stub.pine_calls.lock().unwrap().push(kind.into());
            if workspace_id != 1 || chart_id != 2 || instance_id.is_some_and(|id| id != 1) {
                return Err(McpError::NotFound("No such chart or instance".into()));
            }
            let info = AppliedPineInfo {
                instance_id: "1".into(),
                script_id: None,
                script_name: "Strat".into(),
                visible: true,
                source_hash: "h".repeat(64),
                run_status: RunStatus::Ok,
                error: None,
                is_strategy: Some(true),
            };
            Ok(match command {
                McpCommand::Pine(PineCommand::ListInstances { .. }) => {
                    McpReply::ChartPine(AppliedPineList {
                        workspace_id: "1".into(),
                        chart_id: "2".into(),
                        instrument: "BINANCE:BTCUSDT".into(),
                        timeframe: "1D".into(),
                        instances: vec![info],
                    })
                }
                McpCommand::Pine(PineCommand::GetInstance { .. }) => {
                    McpReply::ChartPineDetail(AppliedPineDetail {
                        workspace_id: "1".into(),
                        chart_id: "2".into(),
                        instrument: "BINANCE:BTCUSDT".into(),
                        timeframe: "1D".into(),
                        instance: info,
                        inputs: Default::default(),
                        style_overrides: Default::default(),
                        bar_count: Some(500),
                        script_status: ScriptStatus::Unknown,
                        properties: None,
                    })
                }
                McpCommand::Pine(PineCommand::GetStyles { .. }) => {
                    McpReply::PineStyles(PineStylesResult {
                        workspace_id: "1".into(),
                        chart_id: "2".into(),
                        instance_id: "1".into(),
                        available: false,
                        reason: Some("not run".into()),
                        rows: Vec::new(),
                    })
                }
                McpCommand::Pine(PineCommand::GetReport { offset, .. }) => {
                    McpReply::PineReport(Box::new(PineReportResult {
                        workspace_id: "1".into(),
                        chart_id: "2".into(),
                        instance_id: "1".into(),
                        available: false,
                        reason: Some("No report yet".into()),
                        context: None,
                        metrics: None,
                        settings: None,
                        trades: Vec::new(),
                        trades_total: 0,
                        trades_offset: offset,
                        open_trades: Vec::new(),
                        equity_curve: Vec::new(),
                        equity_points_total: 0,
                    }))
                }
                _ => unreachable!(),
            })
        }
        McpCommand::Pine(PineCommand::EditScript {
            script_id,
            expected_revision,
            source,
        }) => {
            stub.pine_calls.lock().unwrap().push("edit".into());
            let mut store = script_store_at(scripts_root);
            // The same functions the app runs, with no Pine Studio editor open.
            let result = match source {
                Some(source) => crate::mcp::pine::update_draft(
                    &mut store,
                    &script_id,
                    &expected_revision,
                    &source,
                    None,
                ),
                None => crate::mcp::pine::save_script(
                    &mut store,
                    &script_id,
                    &expected_revision,
                    None,
                    None,
                ),
            }?;
            Ok(McpReply::PineEdit(Box::new(result)))
        }
        McpCommand::Pine(PineCommand::CreateScript { name, kind, source }) => {
            stub.pine_calls.lock().unwrap().push("create".into());
            let mut store = script_store_at(scripts_root);
            let result =
                crate::mcp::pine::create_script(&mut store, &name, kind, source.as_deref())?;
            Ok(McpReply::PineEdit(Box::new(result)))
        }
        McpCommand::Pine(PineCommand::AddInstance { script, .. }) => {
            stub.pine_calls.lock().unwrap().push("add".into());
            stub.applied.lock().unwrap().push(*script);
            Ok(instance_changed(InstanceStatus::Added, "7"))
        }
        McpCommand::Pine(PineCommand::UpdateInstance {
            instance_id,
            inputs,
            visible,
            properties,
            ..
        }) => {
            stub.pine_calls.lock().unwrap().push("update".into());
            stub.property_updates.lock().unwrap().push(properties);
            stub.instance_updates
                .lock()
                .unwrap()
                .push((inputs, visible));
            Ok(instance_changed(
                InstanceStatus::Updated,
                &instance_id.to_string(),
            ))
        }
        McpCommand::Pine(PineCommand::RemoveInstance { instance_id, .. }) => {
            stub.pine_calls.lock().unwrap().push("remove".into());
            Ok(instance_changed(
                InstanceStatus::Removed,
                &instance_id.to_string(),
            ))
        }
        McpCommand::Chart(ChartCommand::GetCandles {
            workspace_id,
            chart_id,
            limit,
            before,
        }) => {
            stub.draw_calls.lock().unwrap().push("candles".into());
            stub_chart_known(workspace_id, chart_id)?;
            let chart = stub.chart.lock().unwrap();
            let meta = crate::mcp::chart::data::CandleMeta {
                session: Default::default(),
                workspace_id,
                chart_id,
                instrument: InstrumentId::new(
                    degenview_market_core::DataSource::Binance,
                    "BTCUSDT",
                ),
                timeframe: "1D".into(),
                chart_type: crate::model::ChartType::Candles,
                older_supported: true,
                replay_ms: None,
                now_ms: T0 + 30 * DAY - 1_000,
            };
            Ok(McpReply::Candles(Box::new(
                crate::mcp::chart::data::candles_result(&meta, &chart.candles, limit, before),
            )))
        }
        McpCommand::Chart(ChartCommand::ListDrawings {
            workspace_id,
            chart_id,
        }) => {
            stub.draw_calls.lock().unwrap().push("list".into());
            stub_chart_known(workspace_id, chart_id)?;
            let chart = stub.chart.lock().unwrap();
            Ok(McpReply::Drawings(Box::new(
                crate::mcp::chart::data::drawings_result(workspace_id, chart_id, &chart.drawings),
            )))
        }
        McpCommand::Chart(ChartCommand::AddDrawings {
            workspace_id,
            chart_id,
            drawings,
        }) => {
            stub.draw_calls.lock().unwrap().push("add".into());
            stub_chart_known(workspace_id, chart_id)?;
            let ids = {
                let mut chart = stub.chart.lock().unwrap();
                let planned = crate::mcp::chart::data::plan_add(
                    &chart.drawings,
                    &chart.candles,
                    false,
                    chart.next_id,
                    &drawings,
                )?;
                chart.next_id += planned.len() as u64;
                let ids: Vec<u64> = planned.iter().map(crate::model::Drawing::id).collect();
                chart.drawings.extend(planned);
                ids
            };
            Ok(stub_drawings_changed(stub, DrawingsStatus::Added, &ids))
        }
        McpCommand::Chart(ChartCommand::EditDrawing {
            workspace_id,
            chart_id,
            edit,
        }) => {
            stub.draw_calls.lock().unwrap().push("edit".into());
            stub_chart_known(workspace_id, chart_id)?;
            let changed = {
                let mut chart = stub.chart.lock().unwrap();
                let command = crate::mcp::chart::data::plan_edit(
                    &chart.drawings,
                    &chart.candles,
                    false,
                    &edit,
                )?;
                if let Some(crate::model::DrawingCommand::Replace { id, drawing }) = command {
                    if let Some(slot) = chart.drawings.iter_mut().find(|d| d.id() == id) {
                        *slot = drawing;
                    }
                    true
                } else {
                    false
                }
            };
            Ok(stub_drawings_changed(
                stub,
                if changed {
                    DrawingsStatus::Updated
                } else {
                    DrawingsStatus::Unchanged
                },
                &[edit.drawing_id],
            ))
        }
        McpCommand::Chart(ChartCommand::RemoveDrawings {
            workspace_id,
            chart_id,
            drawing_ids,
        }) => {
            stub.draw_calls.lock().unwrap().push("remove".into());
            stub_chart_known(workspace_id, chart_id)?;
            let removed: Vec<u64> = {
                let mut chart = stub.chart.lock().unwrap();
                let commands = crate::mcp::chart::data::plan_remove(&chart.drawings, &drawing_ids)?;
                let removed: Vec<u64> = commands
                    .iter()
                    .filter_map(|command| match command {
                        crate::model::DrawingCommand::Remove(id) => Some(*id),
                        _ => None,
                    })
                    .collect();
                chart.drawings.retain(|d| !removed.contains(&d.id()));
                removed
            };
            Ok(stub_drawings_changed(
                stub,
                DrawingsStatus::Removed,
                &removed,
            ))
        }
        McpCommand::Pine(PineCommand::ListAlerts) => {
            stub.pine_calls.lock().unwrap().push("alerts".into());
            Ok(McpReply::PineAlerts(PineAlertsResult {
                subscriptions: Vec::new(),
                total: 0,
                event_history_available: false,
                recent_events: Vec::new(),
            }))
        }
        McpCommand::Alert(AlertCommand::Update(request)) => {
            let mut alerts = stub.alerts.lock().unwrap();
            let alert = alerts
                .iter_mut()
                .find(|alert| alert.alert_id == request.alert_id.to_string())
                .ok_or_else(|| McpError::NotFound("No such alert".into()))?;
            let before = alert.clone();
            if let Some(way) = request.way {
                alert.condition = kind_of(way);
            }
            if let Some(target) = &request.target_text {
                alert.target_price = Some(target.clone());
            }
            if let Some(currency) = request.currency {
                alert.currency = currency.code().into();
            }
            if let Some(frequency) = request.frequency {
                alert.frequency = match frequency {
                    crate::model::alert::AlertFrequency::Once => AlertFrequencyKind::Once,
                    crate::model::alert::AlertFrequency::EveryTime => AlertFrequencyKind::EveryTime,
                };
            }
            if let Some(note) = &request.note {
                alert.note = note.clone();
            }
            let status = if *alert == before {
                UpdateAlertStatus::Unchanged
            } else {
                stub.alert_calls.lock().unwrap().push("update".into());
                UpdateAlertStatus::Queued
            };
            Ok(McpReply::AlertUpdated(UpdateAlertResult {
                status,
                alert: alert.clone(),
                command_id: None,
            }))
        }
        McpCommand::Alert(AlertCommand::SetPaused { alert_id, paused }) => {
            let mut alerts = stub.alerts.lock().unwrap();
            let alert = alerts
                .iter_mut()
                .find(|alert| alert.alert_id == alert_id.to_string())
                .ok_or_else(|| McpError::NotFound("No such alert".into()))?;
            let (wanted, already) = if paused {
                (AlertStatus::Paused, AlertChangeStatus::AlreadyPaused)
            } else {
                (AlertStatus::Active, AlertChangeStatus::AlreadyActive)
            };
            let status = if alert.status == wanted {
                already
            } else {
                stub.alert_calls
                    .lock()
                    .unwrap()
                    .push(if paused { "pause" } else { "resume" }.into());
                alert.status = wanted;
                AlertChangeStatus::Queued
            };
            Ok(McpReply::AlertChanged(AlertChangeResult {
                alert_id: alert_id.to_string(),
                status,
            }))
        }
        McpCommand::Alert(AlertCommand::Delete { alert_id }) => {
            let mut alerts = stub.alerts.lock().unwrap();
            let before = alerts.len();
            alerts.retain(|alert| alert.alert_id != alert_id.to_string());
            if alerts.len() == before {
                return Err(McpError::NotFound("No such alert".into()));
            }
            stub.alert_calls.lock().unwrap().push("delete".into());
            Ok(McpReply::AlertChanged(AlertChangeResult {
                alert_id: alert_id.to_string(),
                status: AlertChangeStatus::Queued,
            }))
        }
        McpCommand::Chart(ChartCommand::ApplyIndicator {
            workspace_id,
            chart_id,
            indicator,
            ema_period,
        }) => {
            if workspace_id != 1 || chart_id != 2 {
                return Err(McpError::NotFound("No such chart".into()));
            }
            indicators.lock().unwrap().push((
                workspace_id,
                chart_id,
                indicator.id().to_owned(),
                ema_period,
            ));
            Ok(McpReply::IndicatorApplied(AddIndicatorResult {
                workspace_id: "1".into(),
                chart_id: "2".into(),
                indicator: indicator.id().to_owned(),
                status: IndicatorStatus::Added,
                indicators: IndicatorsInfo {
                    volume: false,
                    rsi: false,
                    ema: true,
                    ema_period: ema_period.unwrap_or(20),
                    bollinger: false,
                    trend_flips: false,
                },
            }))
        }
        McpCommand::Chart(ChartCommand::SetTimeframe {
            workspace_id,
            timeframe,
        }) => {
            if workspace_id != 1 {
                return Err(McpError::NotFound("No such workspace".into()));
            }
            stub.draw_calls
                .lock()
                .unwrap()
                .push(format!("timeframe:{}", timeframe.label()));
            Ok(McpReply::Timeframe(
                crate::mcp::chart::control::TimeframeResult {
                    workspace_id: "1".into(),
                    timeframe: timeframe.label(),
                    previous_timeframe: "1D".into(),
                    status: "changed".into(),
                    chart_count: 1,
                },
            ))
        }
        McpCommand::Chart(ChartCommand::SetSymbol {
            workspace_id,
            chart_id,
            item,
        }) => {
            stub.draw_calls.lock().unwrap().push(format!(
                "symbol:{workspace_id:?}:{chart_id:?}:{}",
                item.instrument.key()
            ));
            Ok(McpReply::ChartChanged(Box::new(
                crate::mcp::chart::control::ChartChangeResult {
                    workspace_id: "1".into(),
                    chart_id: "2".into(),
                    status: "changed".into(),
                    chart: None,
                    charts_in_workspace: 1,
                },
            )))
        }
        McpCommand::Chart(ChartCommand::SetChartType {
            workspace_id,
            chart_id,
            chart_type,
        }) => {
            stub_chart_known(workspace_id, chart_id)?;
            stub.draw_calls
                .lock()
                .unwrap()
                .push(format!("chart_type:{}", chart_type.slug()));
            Ok(McpReply::ChartChanged(Box::new(
                crate::mcp::chart::control::ChartChangeResult {
                    workspace_id: "1".into(),
                    chart_id: "2".into(),
                    status: "changed".into(),
                    chart: None,
                    charts_in_workspace: 1,
                },
            )))
        }
        McpCommand::Chart(ChartCommand::RemoveChart {
            workspace_id,
            chart_id,
        }) => {
            stub_chart_known(workspace_id, chart_id)?;
            stub.draw_calls.lock().unwrap().push("remove_chart".into());
            Ok(McpReply::ChartChanged(Box::new(
                crate::mcp::chart::control::ChartChangeResult {
                    workspace_id: "1".into(),
                    chart_id: "2".into(),
                    status: "removed".into(),
                    chart: None,
                    charts_in_workspace: 0,
                },
            )))
        }
        McpCommand::Chart(ChartCommand::RemoveIndicator {
            workspace_id,
            chart_id,
            indicator,
        }) => {
            stub_chart_known(workspace_id, chart_id)?;
            stub.draw_calls
                .lock()
                .unwrap()
                .push(format!("remove_indicator:{}", indicator.id()));
            Ok(McpReply::IndicatorApplied(AddIndicatorResult {
                workspace_id: "1".into(),
                chart_id: "2".into(),
                indicator: indicator.id().to_owned(),
                status: IndicatorStatus::Removed,
                indicators: IndicatorsInfo {
                    volume: false,
                    rsi: false,
                    ema: false,
                    ema_period: 20,
                    bollinger: false,
                    trend_flips: false,
                },
            }))
        }
        McpCommand::Chart(ChartCommand::GetIndicatorValues {
            workspace_id,
            chart_id,
            request,
        }) => {
            stub_chart_known(workspace_id, chart_id)?;
            let chart = stub.chart.lock().unwrap();
            let meta = crate::mcp::indicator::ReadingMeta {
                workspace_id,
                chart_id,
                instrument: "BINANCE:BTCUSDT".into(),
                timeframe: "1D".into(),
                chart_type: "candles".into(),
                constructed: false,
                replay_ms: None,
                market_time_ms: i64::MAX,
            };
            Ok(McpReply::IndicatorValues(Box::new(
                crate::mcp::indicator::indicator_values(&meta, &chart.candles, &request),
            )))
        }
        McpCommand::Chart(ChartCommand::GetSessionStats {
            workspace_id,
            chart_id,
            query,
        }) => {
            stub_chart_known(workspace_id, chart_id)?;
            let chart = stub.chart.lock().unwrap();
            let meta = crate::mcp::session_stats::Meta {
                workspace_id,
                chart_id,
                instrument: "BINANCE:BTCUSDT".into(),
                timeframe: "1D".into(),
                bar_ms: 86_400_000,
                session: degenview_market_core::market::session::SessionMode::Regular,
                hours: crate::model::session_stats::MarketHours::Continuous,
                grid: degenview_market_core::market::bucket::Grid::Utc,
            };
            crate::mcp::session_stats::session_stats(&meta, &chart.candles, &query)
                .map(|result| McpReply::SessionStats(Box::new(result)))
        }
        McpCommand::Chart(ChartCommand::AddChart {
            workspace_id,
            instrument,
        }) => {
            if workspace_id != 1 {
                return Err(McpError::NotFound("No such workspace".into()));
            }
            added
                .lock()
                .unwrap()
                .push((workspace_id, instrument.clone()));
            Ok(McpReply::ChartAdded(AddChartResult {
                workspace_id: "1".into(),
                chart_id: "2".into(),
                instrument: instrument.key(),
                source: "binance".into(),
                symbol: instrument.symbol.clone(),
                display_symbol: instrument.symbol.clone(),
                timeframe: "1D".into(),
                status: AddChartStatus::Created,
            }))
        }
    }
}

pub struct Reply {
    pub status: u16,
    pub body: String,
}

impl Reply {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| {
            // An SSE-framed answer carries the JSON on its `data:` line.
            self.body
                .lines()
                .find_map(|line| line.strip_prefix("data:"))
                .and_then(|data| serde_json::from_str(data.trim()).ok())
                .unwrap_or(Value::Null)
        })
    }
}

/// `EINVAL`, which macOS now and then gives a loopback `connect` or `setsockopt` when many test
/// servers are being hit at once. Seen about once in a hundred runs of this suite, in a different
/// test each time, and always as an error from the client's own socket, never as a server
/// response; the tests retry it rather than fail on it.
fn is_os_einval(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(22)
}

/// A TCP connection to the local server, retrying the macOS loopback quirk above.
pub(super) fn connect_local(port: u16) -> std::net::TcpStream {
    for _ in 0..5 {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => return stream,
            Err(error) if is_os_einval(&error) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => panic!("connect to 127.0.0.1:{port}: {error}"),
        }
    }
    std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect")
}

pub fn post(url: &str, token: Option<&str>, headers: &[(&str, &str)], body: &str) -> Reply {
    for _ in 0..4 {
        let reply = post_once(url, token, headers, body);
        // Only the client-side loopback quirk is retried; a server answer never is.
        if !(reply.status == 0 && reply.body.contains("os error 22")) {
            return reply;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    post_once(url, token, headers, body)
}

fn post_once(url: &str, token: Option<&str>, headers: &[(&str, &str)], body: &str) -> Reply {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let mut request = agent
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    match request.send(body) {
        Ok(mut response) => Reply {
            status: response.status().as_u16(),
            body: response.body_mut().read_to_string().unwrap_or_default(),
        },
        Err(error) => Reply {
            status: 0,
            body: error.to_string(),
        },
    }
}

const READ: &[Permission] = &[Permission::ChartsRead];
const BOTH: &[Permission] = &[Permission::ChartsRead, Permission::ChartsCreate];
const ALL: &[Permission] = &Permission::ALL;
const PROTOCOL: (&str, &str) = ("MCP-Protocol-Version", "2025-06-18");

fn rpc(url: &str, token: Option<&str>, method: &str, params: Value) -> Reply {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    post(url, token, &[PROTOCOL], &body.to_string())
}

fn call(url: &str, token: &str, name: &str, arguments: Value) -> Value {
    let reply = rpc(
        url,
        Some(token),
        "tools/call",
        json!({"name": name, "arguments": arguments}),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()["result"].clone()
}

/// Every tool `tools/list` returns for this token, as the client receives them.
fn listed_tools(url: &str, token: &str) -> Vec<Value> {
    let reply = rpc(url, Some(token), "tools/list", json!({}));
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()["result"]["tools"].as_array().unwrap().clone()
}

/// The names of the listed tools this credential may call now (`_meta.degenview.granted`), sorted.
/// The list itself holds every tool; see `every_tool_is_listed_and_a_grant_applies_to_the_next_call`.
fn tool_names(url: &str, token: &str) -> Vec<String> {
    let mut names: Vec<String> = listed_tools(url, token)
        .iter()
        .filter(|tool| tool["_meta"]["degenview"]["granted"] == json!(true))
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

/// Fails when a tool's answer holds a minus zero, in its structured content or in the text that
/// repeats it (a client that reads and writes the answer again refuses it; see `mcp::zero`).
fn assert_no_minus_zero(answer: &Value) {
    fn minus_zeros(value: &Value, found: &mut Vec<String>, at: String) {
        match value {
            Value::Number(number) => {
                if number
                    .as_f64()
                    .is_some_and(|n| n == 0.0 && n.is_sign_negative())
                {
                    found.push(at);
                }
            }
            Value::Array(items) => items
                .iter()
                .enumerate()
                .for_each(|(i, item)| minus_zeros(item, found, format!("{at}[{i}]"))),
            Value::Object(fields) => fields
                .iter()
                .for_each(|(key, field)| minus_zeros(field, found, format!("{at}.{key}"))),
            Value::Null | Value::Bool(_) | Value::String(_) => {}
        }
    }
    let mut found = Vec::new();
    minus_zeros(
        &answer["structuredContent"],
        &mut found,
        "structured".into(),
    );
    for (i, block) in answer["content"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let text = block["text"].as_str().unwrap_or_default();
        if let Ok(value) = serde_json::from_str::<Value>(text) {
            minus_zeros(&value, &mut found, format!("text{i}"));
        }
    }
    assert!(found.is_empty(), "minus zero at {found:?} in {answer}");
}

fn error_code(result: &Value) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    result["structuredContent"]["error"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn raw_request(port: u16, head: &str, body: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = connect_local(port);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let request = format!(
        "POST /mcp HTTP/1.1\r\n{head}Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    response
}

fn status_line(response: &str) -> &str {
    response.lines().next().unwrap_or_default()
}

const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;

#[test]
fn an_unknown_protocol_version_header_is_refused() {
    let harness = Harness::start(&[("c1", "tok", BOTH)]);
    let port = harness.port;
    let base = format!("Authorization: Bearer tok\r\nHost: 127.0.0.1:{port}\r\n");
    let list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;

    for version in ["1999-01-01", "2099-12-31", "latest", ""] {
        let head = format!("{base}MCP-Protocol-Version: {version}\r\n");
        let response = raw_request(port, &head, list);
        assert!(
            status_line(&response).contains("400"),
            "{version:?}: {response}"
        );
    }
    // The revisions the server answers; a request without the header is read as 2025-03-26.
    for version in ["2025-03-26", "2025-06-18", "2025-11-25"] {
        let head = format!("{base}MCP-Protocol-Version: {version}\r\n");
        let response = raw_request(port, &head, list);
        assert!(
            status_line(&response).contains("200"),
            "{version}: {response}"
        );
    }
    let response = raw_request(port, &base, list);
    assert!(status_line(&response).contains("200"), "{response}");
}

#[test]
fn every_request_needs_a_valid_token() {
    let harness = Harness::start(&[("c1", "good-token", BOTH)]);
    let url = harness.url();
    let init = json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}});

    for token in [
        None,
        Some(""),
        Some("wrong"),
        Some("good-toke"),
        Some("good-token2"),
    ] {
        let reply = rpc(&url, token, "initialize", init.clone());
        assert_eq!(reply.status, 401, "token {token:?}: {}", reply.body);
        assert!(!reply.body.contains("good-token"));
    }
    // Wrong scheme, and a token in the URL instead of the header, are not accepted.
    let body = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":init}).to_string();
    let basic = post(&url, None, &[("Authorization", "Basic good-token")], &body);
    assert_eq!(basic.status, 401, "{}", basic.body);
    let query = post(
        &format!("{url}?token=good-token&access_token=good-token"),
        None,
        &[],
        &body,
    );
    assert_eq!(query.status, 401);
    // Not even an unknown path answers without a token.
    let other = post(
        &format!("http://127.0.0.1:{}/other", harness.port),
        None,
        &[],
        &body,
    );
    assert_eq!(other.status, 401);
    let reply = post(
        &format!("http://127.0.0.1:{}/other", harness.port),
        Some("good-token"),
        &[],
        &body,
    );
    assert_eq!(reply.status, 404);

    assert_eq!(
        rpc(&url, Some("good-token"), "initialize", init).status,
        200
    );
}

#[test]
fn discovery_and_calls_work_for_a_permitted_client() {
    let harness = Harness::start(&[("c1", "tok", BOTH)]);
    let url = harness.url();
    assert_eq!(
        tool_names(&url, "tok"),
        [
            "degenview_add_chart",
            "degenview_get_replay",
            "degenview_list_charts",
            "degenview_list_indicators",
            "degenview_list_workspaces"
        ]
    );

    let workspaces = call(&url, "tok", "degenview_list_workspaces", json!({}));
    assert_eq!(workspaces["isError"], json!(false));
    assert_eq!(
        workspaces["structuredContent"]["workspaces"][0]["workspace_id"],
        "1"
    );

    let charts = call(
        &url,
        "tok",
        "degenview_list_charts",
        json!({"workspace_id": "1"}),
    );
    assert_eq!(charts["structuredContent"]["workspace_id"], "1");
    let missing = call(
        &url,
        "tok",
        "degenview_list_charts",
        json!({"workspace_id": "99"}),
    );
    assert_eq!(error_code(&missing), "NOT_FOUND");

    let added = call(
        &url,
        "tok",
        "degenview_add_chart",
        json!({"workspace_id": "1", "source": "binance", "symbol": " btcusdt "}),
    );
    assert_eq!(added["isError"], json!(false), "{added}");
    assert_eq!(added["structuredContent"]["chart_id"], "2");
    // The app side received the validated, normalised market.
    let seen = harness.added.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, 1);
    assert_eq!(seen[0].1.key(), "BINANCE:BTCUSDT");
}

#[test]
fn bad_arguments_never_reach_the_app() {
    let harness = Harness::start(&[("c1", "tok", BOTH)]);
    let url = harness.url();
    let cases = [
        json!({"workspace_id": "1", "source": "binance", "symbol": "BTC-USD"}),
        json!({"workspace_id": "1", "source": "binance", "symbol": ""}),
        json!({"workspace_id": "1", "source": "binance", "symbol": "BTCUSDT|title"}),
        json!({"workspace_id": "one", "source": "binance", "symbol": "BTCUSDT"}),
        json!({"workspace_id": "-1", "source": "binance", "symbol": "BTCUSDT"}),
        json!({"workspace_id": "1", "source": "polymarket", "symbol": "0xabc"}),
        json!({"workspace_id": "1", "source": "binance", "symbol": "BTCUSDT", "timeframe": "1h"}),
        json!({"workspace_id": "1", "symbol": "BTCUSDT"}),
        json!({"workspace_id": "1", "source": "binance", "symbol": "B".repeat(500)}),
    ];
    for arguments in cases {
        let reply = rpc(
            &url,
            Some("tok"),
            "tools/call",
            json!({"name": "degenview_add_chart", "arguments": arguments}),
        );
        let json = reply.json();
        let rejected = json.get("error").is_some() || json["result"]["isError"] == json!(true);
        assert!(rejected, "accepted {arguments}: {}", reply.body);
    }
    assert!(harness.added.lock().unwrap().is_empty());
}

#[test]
fn a_bad_id_names_the_tool_that_lists_good_ones() {
    let harness = Harness::start(&[("c1", "tok", ALL)]);
    let url = harness.url();
    for (arguments, listed_by) in [
        (
            json!({"workspace_id": "one", "chart_id": "2"}),
            "degenview_list_workspaces",
        ),
        (
            json!({"workspace_id": "1", "chart_id": "two"}),
            "degenview_list_charts",
        ),
    ] {
        let result = call(
            &url,
            "tok",
            "degenview_list_chart_pine_instances",
            arguments.clone(),
        );
        assert_eq!(error_code(&result), "INVALID_ARGUMENT", "{arguments}");
        let message = result["structuredContent"]["message"]
            .as_str()
            .unwrap_or_default();
        assert!(message.contains(listed_by), "{arguments}: {message}");
    }
}

#[test]
fn every_routed_tool_has_a_permission_and_an_unmapped_name_is_not_run() {
    use crate::mcp::tools::{DegenViewMcp, required_permission};
    let shared = McpShared::new();
    let (bridge, _inbox) = crate::mcp::bridge::channel(shared.clone(), Arc::new(|| {}));
    let routed = DegenViewMcp::new(bridge, shared).routed_tool_names();
    assert!(routed.len() >= 30, "{routed:?}");
    for name in &routed {
        assert!(
            required_permission(name).is_some(),
            "{name} is routed but has no permission: it would be callable by anyone with a token"
        );
    }
    // The other direction: a name with no tool behind it maps to nothing.
    assert_eq!(required_permission("degenview_not_a_tool"), None);

    let harness = Harness::start(&[("full", "full-tok", BOTH)]);
    let url = harness.url();
    let unknown = rpc(
        &url,
        Some("full-tok"),
        "tools/call",
        json!({"name": "degenview_not_a_tool", "arguments": {}}),
    );
    let body = unknown.json();
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("Unknown tool")),
        "{body}"
    );
}

/// Every tool this server routes, with the permission it needs. A change here changes what a
/// credential can do, so it is made on purpose, never as a side effect of moving code.
#[test]
fn the_tool_list_and_its_permissions_are_pinned() {
    use crate::mcp::tools::{DegenViewMcp, required_permission};
    const TOOLS: [(&str, &str); 73] = [
        ("degenview_add_chart", "charts.create"),
        ("degenview_add_data_observations", "data_sources.ingest"),
        ("degenview_add_drawings", "drawings.write"),
        ("degenview_add_indicator", "charts.indicators.write"),
        (
            "degenview_add_pine_script_to_chart",
            "charts.pine_instances.write",
        ),
        ("degenview_cancel_backtest", "pine.backtests.run"),
        ("degenview_cancel_paper_orders", "paper.orders.cancel"),
        ("degenview_close_paper_positions", "paper.positions.close"),
        ("degenview_compile_pine_script", "pine.diagnostics.read"),
        ("degenview_control_replay", "charts.replay.write"),
        ("degenview_create_pine_script", "pine.scripts.create"),
        ("degenview_create_price_alert", "alerts.create"),
        ("degenview_create_watchlist", "watchlists.write"),
        ("degenview_delete_drawings", "drawings.delete"),
        ("degenview_delete_price_alert", "alerts.delete"),
        ("degenview_delete_watchlist", "watchlists.delete"),
        ("degenview_get_backtest", "pine.backtests.run"),
        ("degenview_get_candles", "charts.candles.read"),
        ("degenview_get_chart_snapshot", "charts.snapshot.read"),
        ("degenview_get_data_diagnostics", "data_sources.read"),
        ("degenview_get_data_observations", "data_sources.read"),
        ("degenview_get_economic_events", "markets.read"),
        ("degenview_get_fear_greed", "markets.read"),
        ("degenview_get_fundamentals", "markets.read"),
        ("degenview_get_indicator_values", "charts.candles.read"),
        ("degenview_get_market_candles", "markets.read"),
        ("degenview_get_paper_account", "paper.read"),
        ("degenview_get_pine_inputs", "pine.inputs.read"),
        ("degenview_get_pine_instance", "pine.inputs.read"),
        ("degenview_get_pine_report", "pine.reports.read"),
        ("degenview_get_pine_script", "pine.scripts.read"),
        ("degenview_get_pine_styles", "pine.styles.read"),
        ("degenview_get_portfolio_holdings", "portfolio.read"),
        ("degenview_get_quotes", "markets.read"),
        ("degenview_get_replay", "charts.read"),
        ("degenview_get_session_stats", "charts.candles.read"),
        ("degenview_get_watchlist", "watchlists.read"),
        ("degenview_list_chart_pine_instances", "pine.scripts.list"),
        ("degenview_list_charts", "charts.read"),
        ("degenview_list_data_sources", "data_sources.read"),
        ("degenview_list_data_symbols", "data_sources.read"),
        ("degenview_list_drawings", "drawings.read"),
        ("degenview_list_indicators", "charts.read"),
        ("degenview_list_paper_accounts", "paper.read"),
        ("degenview_list_paper_fills", "paper.read"),
        ("degenview_list_paper_trades", "paper.read"),
        ("degenview_list_pine_alerts", "pine.alerts.read"),
        ("degenview_list_pine_scripts", "pine.scripts.list"),
        ("degenview_list_portfolio_transactions", "portfolio.read"),
        ("degenview_list_portfolios", "portfolio.read"),
        ("degenview_list_price_alerts", "alerts.read"),
        ("degenview_list_watchlists", "watchlists.read"),
        ("degenview_list_workspaces", "charts.read"),
        ("degenview_modify_paper_order", "paper.orders.place"),
        ("degenview_pause_price_alert", "alerts.pause"),
        ("degenview_place_paper_order", "paper.orders.place"),
        ("degenview_read_data_source", "data_sources.sync"),
        (
            "degenview_register_data_symbol",
            "data_sources.symbols.write",
        ),
        ("degenview_remove_chart", "charts.delete"),
        ("degenview_remove_indicator", "charts.indicators.write"),
        (
            "degenview_remove_pine_instance",
            "charts.pine_instances.write",
        ),
        ("degenview_resume_price_alert", "alerts.pause"),
        ("degenview_save_pine_script", "pine.scripts.save"),
        ("degenview_search_symbols", "markets.read"),
        ("degenview_set_chart_type", "charts.view.write"),
        ("degenview_set_symbol", "charts.view.write"),
        ("degenview_set_timeframe", "charts.view.write"),
        ("degenview_start_backtest", "pine.backtests.run"),
        ("degenview_update_drawing", "drawings.write"),
        (
            "degenview_update_pine_instance",
            "charts.pine_instances.write",
        ),
        ("degenview_update_pine_script", "pine.scripts.write"),
        ("degenview_update_price_alert", "alerts.edit"),
        ("degenview_update_watchlist", "watchlists.write"),
    ];
    let shared = McpShared::new();
    let (bridge, _inbox) = crate::mcp::bridge::channel(shared.clone(), Arc::new(|| {}));
    let mut routed = DegenViewMcp::new(bridge, shared).routed_tool_names();
    routed.sort();
    let found: Vec<(String, &str)> = routed
        .into_iter()
        .map(|name| {
            let permission = required_permission(&name).map_or("none", |p| p.id());
            (name, permission)
        })
        .collect();
    let expected: Vec<(String, &str)> = TOOLS
        .iter()
        .map(|(name, permission)| ((*name).to_owned(), *permission))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn permissions_are_enforced_on_every_call_not_just_discovery() {
    let harness = Harness::start(&[
        ("reader", "read-tok", READ),
        ("writer", "write-tok", BOTH),
        ("none", "none-tok", &[]),
    ]);
    let url = harness.url();

    assert_eq!(
        tool_names(&url, "read-tok"),
        [
            "degenview_get_replay",
            "degenview_list_charts",
            "degenview_list_indicators",
            "degenview_list_workspaces"
        ]
    );
    assert!(tool_names(&url, "none-tok").is_empty());

    // A tool the credential may not use is listed but denied, and nothing runs.
    let add = json!({"workspace_id": "1", "source": "binance", "symbol": "BTCUSDT"});
    let denied = call(&url, "read-tok", "degenview_add_chart", add.clone());
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
    let denied = call(&url, "none-tok", "degenview_list_workspaces", json!({}));
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
    assert!(harness.added.lock().unwrap().is_empty());

    // Two clients with different rights, at the same time.
    let handles: Vec<_> = [
        ("read-tok", false),
        ("write-tok", true),
        ("read-tok", false),
        ("write-tok", true),
    ]
    .into_iter()
    .map(|(token, may_add)| {
        let url = url.clone();
        let add = add.clone();
        std::thread::spawn(move || {
            let result = call(&url, token, "degenview_add_chart", add);
            (may_add, result["isError"] == json!(false))
        })
    })
    .collect();
    for handle in handles {
        let (may_add, added) = handle.join().unwrap();
        assert_eq!(may_add, added);
    }

    // The global cap overrides a client's own grant, immediately.
    harness.shared.replace(
        harness.shared.clients(),
        PermissionSet::of([Permission::ChartsRead]),
    );
    let denied = call(&url, "write-tok", "degenview_add_chart", add.clone());
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
    assert_eq!(
        tool_names(&url, "write-tok"),
        [
            "degenview_get_replay",
            "degenview_list_charts",
            "degenview_list_indicators",
            "degenview_list_workspaces"
        ]
    );
}

#[test]
fn every_tool_is_listed_and_a_grant_applies_to_the_next_call() {
    // A client may read the list once and keep it for days, while the user changes its permissions
    // in Settings: the list must not depend on them, and the call must see the change at once.
    let harness = Harness::start(&[("c1", "tok", READ)]);
    let url = harness.url();
    let add = json!({"workspace_id": "1", "source": "binance", "symbol": "BTCUSDT"});

    let listed = listed_tools(&url, "tok");
    let find = |name: &str| listed.iter().find(|tool| tool["name"] == name).cloned();
    let add_chart =
        find("degenview_add_chart").expect("a tool the credential may not use is listed");
    assert!(listed.len() > tool_names(&url, "tok").len());
    assert_eq!(add_chart["_meta"]["degenview"]["granted"], json!(false));
    assert_eq!(
        add_chart["_meta"]["degenview"]["permission"],
        json!(Permission::ChartsCreate.id())
    );
    let description = add_chart["description"].as_str().unwrap();
    assert!(
        description.ends_with(&format!(
            "Needs the “{}” permission.",
            Permission::ChartsCreate.title()
        )),
        "{description}"
    );
    // The read tools carry the same sentence; a granted one says so in `_meta` only.
    assert_eq!(
        find("degenview_list_charts").unwrap()["_meta"]["degenview"]["granted"],
        json!(true)
    );

    // Refused, and the message says what to turn on.
    let denied = call(&url, "tok", "degenview_add_chart", add.clone());
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
    let message = denied["structuredContent"]["message"].as_str().unwrap();
    assert!(
        message.contains(Permission::ChartsCreate.title()),
        "{message}"
    );
    assert!(message.contains(Permission::ChartsCreate.id()), "{message}");
    assert!(message.contains("Settings"), "{message}");
    assert!(message.contains("for this client"), "{message}");
    assert!(!message.contains("Maximum permissions"), "{message}");
    assert!(harness.added.lock().unwrap().is_empty());

    // The client holds it but the global cap does not: the message points at the cap, since turning
    // on the client again would change nothing.
    harness.shared.replace(
        vec![client("c1", "tok", BOTH)],
        PermissionSet::of([Permission::ChartsRead]),
    );
    let capped = call(&url, "tok", "degenview_add_chart", add.clone());
    assert_eq!(error_code(&capped), "PERMISSION_DENIED");
    let message = capped["structuredContent"]["message"].as_str().unwrap();
    assert!(message.contains("Maximum permissions"), "{message}");
    assert!(!message.contains("for this client"), "{message}");

    // The user grants it: the same call, from the same list, now runs.
    harness.shared.replace(
        vec![client("c1", "tok", BOTH)],
        PermissionSet::of(Permission::ALL),
    );
    let done = call(&url, "tok", "degenview_add_chart", add);
    assert_ne!(done["isError"], json!(true), "{done}");
    assert_eq!(harness.added.lock().unwrap().len(), 1);
    assert!(tool_names(&url, "tok").contains(&"degenview_add_chart".to_owned()));
}

#[test]
fn revoking_a_credential_takes_effect_on_the_next_request() {
    let harness = Harness::start(&[("c1", "tok", BOTH), ("c2", "other", BOTH)]);
    let url = harness.url();
    assert_eq!(rpc(&url, Some("tok"), "tools/list", json!({})).status, 200);

    let remaining: Vec<_> = harness
        .shared
        .clients()
        .into_iter()
        .filter(|c| c.id != "c1")
        .collect();
    harness.shared.replace(remaining, harness.shared.global());
    assert_eq!(rpc(&url, Some("tok"), "tools/list", json!({})).status, 401);
    assert_eq!(
        rpc(&url, Some("other"), "tools/list", json!({})).status,
        200
    );
}

#[test]
fn foreign_hosts_and_browser_origins_are_rejected() {
    let harness = Harness::start(&[("c1", "tok", BOTH)]);
    let port = harness.port;
    let auth = "Authorization: Bearer tok\r\n";
    let good_host = format!("Host: 127.0.0.1:{port}\r\n");

    let ok = raw_request(port, &format!("{auth}{good_host}"), INITIALIZE);
    assert!(status_line(&ok).contains("200"), "{ok}");
    let localhost = raw_request(
        port,
        &format!("{auth}Host: localhost:{port}\r\n"),
        INITIALIZE,
    );
    assert!(status_line(&localhost).contains("200"), "{localhost}");

    // DNS rebinding: the attacker's name resolves to 127.0.0.1 but the Host header gives it away.
    for host in [
        "Host: evil.example\r\n".to_owned(),
        format!("Host: evil.example:{port}\r\n"),
        "Host: 127.0.0.1:1\r\n".to_owned(),
    ] {
        let response = raw_request(port, &format!("{auth}{host}"), INITIALIZE);
        assert!(
            !status_line(&response).contains("200"),
            "{host}: {response}"
        );
    }
    // A request from a web page carries an Origin; a native MCP client does not.
    for origin in [
        "https://evil.example",
        "http://127.0.0.1",
        &format!("http://localhost:{port}"),
        "null",
    ] {
        let response = raw_request(
            port,
            &format!("{auth}{good_host}Origin: {origin}\r\n"),
            INITIALIZE,
        );
        assert!(
            !status_line(&response).contains("200"),
            "{origin}: {response}"
        );
    }
}

#[test]
fn oversized_bodies_are_refused() {
    let harness = Harness::start(&[("c1", "tok", BOTH)]);
    let padding = "x".repeat(crate::mcp::transport::MAX_BODY_BYTES + 1024);
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"degenview_list_workspaces","arguments":{"pad": padding}}});
    let reply = post(&harness.url(), Some("tok"), &[PROTOCOL], &body.to_string());
    assert_eq!(reply.status, 413, "{}", reply.body);
    assert_eq!(
        rpc(&harness.url(), Some("tok"), "tools/list", json!({})).status,
        200
    );
}

#[test]
fn listens_on_loopback_only() {
    let harness = Harness::start(&[("c1", "tok", BOTH)]);
    // Binding the same port on a second address collides only if ours holds a wildcard. Which
    // second address works depends on the OS: Linux lets 127.0.0.2 sit beside a 127.0.0.1
    // listener but refuses 0.0.0.0 whenever anything holds the port; macOS has no 127.0.0.2 by
    // default but lets 0.0.0.0 sit beside a loopback listener.
    match std::net::TcpListener::bind(("127.0.0.2", harness.port)) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            panic!("the server must not hold the wildcard address: {error}")
        }
        Err(_) => {
            let wildcard = std::net::TcpListener::bind(("0.0.0.0", harness.port));
            assert!(
                wildcard.is_ok(),
                "the server must not hold the wildcard address"
            );
        }
    }
    // And a non-loopback address of this machine is not served.
    let lan = std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|socket| socket.connect("192.0.2.1:9").map(|()| socket))
        .and_then(|socket| socket.local_addr());
    if let Ok(address) = lan
        && !address.ip().is_loopback()
        && !address.ip().is_unspecified()
    {
        let refused = std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::new(address.ip(), harness.port),
            Duration::from_secs(2),
        );
        assert!(refused.is_err(), "reachable on {address}");
    }
}

#[test]
fn stopping_closes_the_port_at_once_and_it_can_be_reused() {
    let freed = port_is_freed(|| {
        let mut harness = Harness::start(&[("c1", "tok", BOTH)]);
        let port = harness.port;
        assert_eq!(
            rpc(&harness.url(), Some("tok"), "tools/list", json!({})).status,
            200
        );
        harness.stop_server();
        assert_eq!(
            harness.shared.status(),
            crate::mcp::state::McpStatus::Disabled
        );
        std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
    });
    assert!(freed, "a stopped server still holds its port");
}

#[test]
fn a_port_conflict_is_reported_not_swallowed() {
    let blocker = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = blocker.local_addr().unwrap().port();
    let shared = McpShared::new();
    let (bridge, _inbox) = bridge::channel(shared.clone(), Arc::new(|| {}));
    let error = McpServer::start(shared.clone(), bridge, port)
        .err()
        .expect("must fail");
    assert!(error.contains("already in use"), "{error}");
    assert!(
        matches!(shared.status(), crate::mcp::state::McpStatus::Failed(message) if message.contains("already in use"))
    );
}

/// The server's failure text is shown on the MCP settings page as it was written at the event, so
/// it has to be written in the language in use then (the pseudo-locale marks what is not).
#[test]
fn a_port_conflict_is_worded_in_the_language_in_use() {
    use crate::i18n::{Locale, with_locale};
    let blocker = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = blocker.local_addr().unwrap().port();
    with_locale(Locale::PSEUDO, || {
        let shared = McpShared::new();
        let (bridge, _inbox) = bridge::channel(shared.clone(), Arc::new(|| {}));
        let error = McpServer::start(shared.clone(), bridge, port)
            .err()
            .expect("must fail");
        assert!(!error.contains("already in use"), "{error}");
        assert!(error.contains(&port.to_string()), "{error}");
        assert!(
            matches!(shared.status(), crate::mcp::state::McpStatus::Failed(message) if message == error)
        );
    });
}

#[test]
fn a_refused_address_is_worded_in_the_language_in_use() {
    use crate::i18n::{Locale, with_locale};
    use crate::model::mcp::BindError;
    with_locale(Locale::PSEUDO, || {
        for error in [
            BindError::Unspecified,
            BindError::Multicast,
            BindError::Broadcast,
            BindError::LinkLocalV6,
        ] {
            assert_ne!(error.message(), error.to_string(), "{error}");
        }
    });
}

#[test]
fn indicator_catalog_is_readable_with_charts_read() {
    let harness = Harness::start(&[("c1", "tok", READ)]);
    let result = call(
        &harness.url(),
        "tok",
        "degenview_list_indicators",
        json!({}),
    );
    assert_eq!(result["isError"], json!(false), "{result}");
    let indicators = result["structuredContent"]["indicators"]
        .as_array()
        .unwrap();
    let ids: Vec<_> = indicators
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["volume", "rsi", "ema", "bollinger", "trend_flips"]);
    let ema = indicators.iter().find(|i| i["id"] == "ema").unwrap();
    assert_eq!(
        ema["parameters"][0]["allowed_values"],
        json!([9, 20, 50, 100, 200])
    );
}

#[test]
fn adding_an_indicator_needs_its_own_permission() {
    let harness = Harness::start(&[("rw", "rw-tok", BOTH), ("all", "all-tok", ALL)]);
    let url = harness.url();
    let args =
        json!({"workspace_id": "1", "chart_id": "2", "indicator": "ema", "inputs": {"period": 50}});

    // charts.create is not enough, and the tool is not even offered.
    assert!(!tool_names(&url, "rw-tok").contains(&"degenview_add_indicator".to_owned()));
    let denied = call(&url, "rw-tok", "degenview_add_indicator", args.clone());
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
    assert!(harness.indicators.lock().unwrap().is_empty());

    assert!(tool_names(&url, "all-tok").contains(&"degenview_add_indicator".to_owned()));
    let result = call(&url, "all-tok", "degenview_add_indicator", args);
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(result["structuredContent"]["indicators"]["ema_period"], 50);
    assert_eq!(
        harness.indicators.lock().unwrap().as_slice(),
        [(1, 2, "ema".to_owned(), Some(50))]
    );

    // The global cap wins over the client's own grant.
    harness.shared.replace(
        harness.shared.clients(),
        PermissionSet::of([Permission::ChartsRead]),
    );
    let denied = call(
        &url,
        "all-tok",
        "degenview_add_indicator",
        json!({"workspace_id": "1", "chart_id": "2", "indicator": "rsi"}),
    );
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
    assert_eq!(harness.indicators.lock().unwrap().len(), 1);
}

#[test]
fn bad_indicator_arguments_never_reach_the_app() {
    let harness = Harness::start(&[("c1", "tok", ALL)]);
    let url = harness.url();
    let cases = [
        json!({"workspace_id": "1", "chart_id": "2", "indicator": "ema", "inputs": {"period": 21}}),
        json!({"workspace_id": "1", "chart_id": "2", "indicator": "ema", "inputs": {"period": 0}}),
        json!({"workspace_id": "1", "chart_id": "2", "indicator": "ema", "inputs": {"period": -5}}),
        json!({"workspace_id": "1", "chart_id": "2", "indicator": "rsi", "inputs": {"period": 14}}),
        json!({"workspace_id": "1", "chart_id": "2", "indicator": "ema", "inputs": {"length": 20}}),
        json!({"workspace_id": "1", "chart_id": "2", "indicator": "macd"}),
        json!({"workspace_id": "1", "chart_id": "abc", "indicator": "rsi"}),
        json!({"workspace_id": "x", "chart_id": "2", "indicator": "rsi"}),
        json!({"workspace_id": "1", "indicator": "rsi"}),
        json!({"workspace_id": "1", "chart_id": "2", "indicator": "rsi", "extra": true}),
    ];
    for arguments in cases {
        let reply = rpc(
            &url,
            Some("tok"),
            "tools/call",
            json!({"name": "degenview_add_indicator", "arguments": arguments}),
        );
        let json = reply.json();
        let rejected = json.get("error").is_some() || json["result"]["isError"] == json!(true);
        assert!(rejected, "accepted {arguments}: {}", reply.body);
    }
    assert!(harness.indicators.lock().unwrap().is_empty());

    // A well-formed request for a chart that is not there is the app's NOT_FOUND.
    let missing = call(
        &url,
        "tok",
        "degenview_add_indicator",
        json!({"workspace_id": "1", "chart_id": "9", "indicator": "rsi"}),
    );
    assert_eq!(error_code(&missing), "NOT_FOUND");
}

const ALERT_ALL: &[Permission] = &[
    Permission::AlertsRead,
    Permission::AlertsCreate,
    Permission::AlertsEdit,
    Permission::AlertsPause,
    Permission::AlertsDelete,
];

/// The kind the stub reports for the way a request names.
fn kind_of(way: crate::model::alert::Way) -> AlertConditionKind {
    use crate::model::alert::Way;
    match way {
        Way::Up => AlertConditionKind::CrossesAbove,
        Way::Down => AlertConditionKind::CrossesBelow,
        Way::Both => AlertConditionKind::Crosses,
    }
}

fn create_args(target: &str) -> Value {
    json!({"source": "binance", "symbol": "btcusdt", "condition": "crosses_above", "target_price": target})
}

#[test]
fn alert_lifecycle_create_pause_resume_delete() {
    let harness = Harness::start(&[("c1", "tok", ALERT_ALL)]);
    let url = harness.url();

    let listed = call(&url, "tok", "degenview_list_price_alerts", json!({}));
    assert_eq!(listed["structuredContent"]["alerts"], json!([]));

    let created = call(
        &url,
        "tok",
        "degenview_create_price_alert",
        create_args("70000"),
    );
    assert_eq!(created["isError"], json!(false), "{created}");
    let alert = &created["structuredContent"]["alert"];
    assert_eq!(created["structuredContent"]["status"], "created");
    assert_eq!(alert["instrument"], "BINANCE:BTCUSDT");
    assert_eq!(alert["target_price"], "70000");
    assert_eq!(alert["status"], "active");
    let id = alert["alert_id"].as_str().unwrap().to_owned();

    // Retrying the same request returns the same alert, not a second one.
    let again = call(
        &url,
        "tok",
        "degenview_create_price_alert",
        create_args("70000"),
    );
    assert_eq!(again["structuredContent"]["status"], "already_exists");
    assert_eq!(again["structuredContent"]["alert"]["alert_id"], id.as_str());

    let by_id = json!({"alert_id": id});
    let paused = call(&url, "tok", "degenview_pause_price_alert", by_id.clone());
    assert_eq!(paused["structuredContent"]["status"], "paused");
    let again = call(&url, "tok", "degenview_pause_price_alert", by_id.clone());
    assert_eq!(again["structuredContent"]["status"], "already_paused");
    let resumed = call(&url, "tok", "degenview_resume_price_alert", by_id.clone());
    assert_eq!(resumed["structuredContent"]["status"], "active");
    let again = call(&url, "tok", "degenview_resume_price_alert", by_id.clone());
    assert_eq!(again["structuredContent"]["status"], "already_active");

    let deleted = call(&url, "tok", "degenview_delete_price_alert", by_id.clone());
    assert_eq!(deleted["structuredContent"]["status"], "deleted");
    let gone = call(&url, "tok", "degenview_delete_price_alert", by_id.clone());
    assert_eq!(error_code(&gone), "NOT_FOUND");
    let missing = call(&url, "tok", "degenview_pause_price_alert", by_id);
    assert_eq!(error_code(&missing), "NOT_FOUND");

    // The no-op retries never reached the runtime as changes.
    assert_eq!(
        harness.stub.alert_calls.lock().unwrap().as_slice(),
        ["create", "create", "pause", "resume", "delete"]
    );
}

#[test]
fn each_alert_permission_gates_only_its_own_tools() {
    let harness = Harness::start(&[
        ("read", "read-tok", &[Permission::AlertsRead]),
        ("create", "create-tok", &[Permission::AlertsCreate]),
        ("edit", "edit-tok", &[Permission::AlertsEdit]),
        ("pause", "pause-tok", &[Permission::AlertsPause]),
        ("delete", "delete-tok", &[Permission::AlertsDelete]),
        ("charts", "charts-tok", BOTH),
    ]);
    let url = harness.url();
    // Seed one alert through a client allowed to create.
    let created = call(
        &url,
        "create-tok",
        "degenview_create_price_alert",
        create_args("70000"),
    );
    assert_eq!(created["isError"], json!(false), "{created}");
    let id = created["structuredContent"]["alert"]["alert_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let by_id = json!({"alert_id": id});

    let tools = [
        ("degenview_list_price_alerts", json!({}), "read-tok"),
        (
            "degenview_create_price_alert",
            create_args("71000"),
            "create-tok",
        ),
        (
            "degenview_update_price_alert",
            json!({"alert_id": id, "note": "edited"}),
            "edit-tok",
        ),
        ("degenview_pause_price_alert", by_id.clone(), "pause-tok"),
        ("degenview_resume_price_alert", by_id.clone(), "pause-tok"),
        ("degenview_delete_price_alert", by_id.clone(), "delete-tok"),
    ];
    for (tool, args, owner) in &tools {
        // Every other client is refused, however much else it may do.
        for token in [
            "read-tok",
            "create-tok",
            "edit-tok",
            "pause-tok",
            "delete-tok",
            "charts-tok",
        ] {
            if token == *owner {
                continue;
            }
            let result = call(&url, token, tool, args.clone());
            assert_eq!(
                error_code(&result),
                "PERMISSION_DENIED",
                "{tool} as {token}"
            );
        }
    }
    // Nothing the denied calls attempted reached the app.
    assert_eq!(
        harness.stub.alert_calls.lock().unwrap().as_slice(),
        ["create"]
    );

    // Discovery shows each client exactly its own tools.
    assert_eq!(
        tool_names(&url, "read-tok"),
        ["degenview_list_price_alerts"]
    );
    assert_eq!(
        tool_names(&url, "pause-tok"),
        [
            "degenview_pause_price_alert",
            "degenview_resume_price_alert"
        ]
    );
    assert_eq!(
        tool_names(&url, "delete-tok"),
        ["degenview_delete_price_alert"]
    );

    // The owners can do their one thing.
    for (tool, args, owner) in &tools {
        let result = call(&url, owner, tool, args.clone());
        assert_eq!(result["isError"], json!(false), "{tool}: {result}");
    }
}

#[test]
fn global_cap_blocks_alert_deletion_even_if_the_client_was_granted_it() {
    let harness = Harness::start(&[("c1", "tok", ALERT_ALL)]);
    let url = harness.url();
    let created = call(
        &url,
        "tok",
        "degenview_create_price_alert",
        create_args("70000"),
    );
    let id = created["structuredContent"]["alert"]["alert_id"]
        .as_str()
        .unwrap()
        .to_owned();

    harness.shared.replace(
        harness.shared.clients(),
        PermissionSet::of([Permission::AlertsRead, Permission::AlertsPause]),
    );
    let denied = call(
        &url,
        "tok",
        "degenview_delete_price_alert",
        json!({"alert_id": id}),
    );
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
    let listed = call(&url, "tok", "degenview_list_price_alerts", json!({}));
    assert_eq!(
        listed["structuredContent"]["alerts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn bad_alert_arguments_never_reach_the_app() {
    let harness = Harness::start(&[("c1", "tok", ALERT_ALL)]);
    let url = harness.url();
    let bad_creates = [
        create_args("-5"),
        create_args("0"),
        create_args("abc"),
        create_args("1e3"),
        create_args("inf"),
        create_args("NaN"),
        create_args(".5"),
        create_args("5."),
        create_args("1.2.3"),
        create_args(""),
        create_args(&"9".repeat(40)),
        json!({"source": "binance", "symbol": "BTC-USD", "condition": "crosses_above", "target_price": "1"}),
        json!({"source": "polymarket", "symbol": "x", "condition": "crosses_above", "target_price": "1"}),
        json!({"source": "binance", "symbol": "BTCUSDT", "condition": "rises_by", "target_price": "1"}),
        json!({"source": "binance", "symbol": "BTCUSDT", "condition": "crosses_above", "target_price": "1", "currency": "XYZ"}),
        json!({"source": "binance", "symbol": "BTCUSDT", "condition": "crosses_above", "target_price": "1", "frequency": "daily"}),
        json!({"source": "binance", "symbol": "BTCUSDT", "condition": "crosses_above", "target_price": "1", "note": "a\nb"}),
        json!({"source": "binance", "symbol": "BTCUSDT", "condition": "crosses_above", "target_price": "1", "webhook": "x"}),
        json!({"source": "binance", "symbol": "BTCUSDT", "condition": "crosses_above"}),
    ];
    for arguments in bad_creates {
        let reply = rpc(
            &url,
            Some("tok"),
            "tools/call",
            json!({"name": "degenview_create_price_alert", "arguments": arguments}),
        );
        let json = reply.json();
        let rejected = json.get("error").is_some() || json["result"]["isError"] == json!(true);
        assert!(rejected, "accepted {arguments}: {}", reply.body);
    }
    for tool in [
        "degenview_pause_price_alert",
        "degenview_resume_price_alert",
        "degenview_delete_price_alert",
    ] {
        for id in ["abc", "-1", "1.5", "", "99999999999999999999999"] {
            let result = call(&url, "tok", tool, json!({"alert_id": id}));
            assert_eq!(result["isError"], json!(true), "{tool} {id:?}");
        }
    }
    assert!(harness.stub.alert_calls.lock().unwrap().is_empty());
}

#[test]
fn clean_price_text_accepts_only_plain_decimals() {
    use crate::mcp::alert::tools::clean_price_text;
    for good in ["70000", " 0.00000278 ", "1", "123456.789", "0", "-2.5"] {
        assert_eq!(
            clean_price_text(good).as_deref(),
            Some(good.trim()),
            "{good}"
        );
    }
    for bad in [
        "", " ", "-", "--1", "-.5", "+1", "1e5", "1E5", "inf", "NaN", ".5", "5.", "1.2.3", "1,000",
        "$5", "0x10",
    ] {
        assert_eq!(clean_price_text(bad), None, "{bad}");
    }
}

#[test]
fn alert_editing_changes_only_what_is_given() {
    let harness = Harness::start(&[("c1", "tok", ALERT_ALL)]);
    let url = harness.url();
    let created = call(
        &url,
        "tok",
        "degenview_create_price_alert",
        create_args("70000"),
    );
    let id = created["structuredContent"]["alert"]["alert_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let edited = call(
        &url,
        "tok",
        "degenview_update_price_alert",
        json!({"alert_id": id, "target_price": "72500.5", "note": " breakout "}),
    );
    assert_eq!(edited["isError"], json!(false), "{edited}");
    let alert = &edited["structuredContent"]["alert"];
    assert_eq!(edited["structuredContent"]["status"], "updated");
    assert_eq!(alert["target_price"], "72500.5");
    assert_eq!(alert["note"], "breakout");
    // Untouched settings stay.
    assert_eq!(alert["condition"], "crosses_above");
    assert_eq!(alert["currency"], "USD");
    assert_eq!(alert["alert_id"], id.as_str());

    let flipped = call(
        &url,
        "tok",
        "degenview_update_price_alert",
        json!({"alert_id": id, "condition": "crosses_below", "currency": "EUR", "frequency": "every_time"}),
    );
    let alert = &flipped["structuredContent"]["alert"];
    assert_eq!(
        (
            alert["condition"].as_str(),
            alert["currency"].as_str(),
            alert["frequency"].as_str(),
            alert["target_price"].as_str()
        ),
        (
            Some("crosses_below"),
            Some("EUR"),
            Some("every_time"),
            Some("72500.5")
        )
    );

    // Saying what is already true queues nothing; an empty note clears it.
    let same = call(
        &url,
        "tok",
        "degenview_update_price_alert",
        json!({"alert_id": id, "frequency": "every_time"}),
    );
    assert_eq!(same["structuredContent"]["status"], "unchanged");
    let cleared = call(
        &url,
        "tok",
        "degenview_update_price_alert",
        json!({"alert_id": id, "note": ""}),
    );
    assert_eq!(cleared["structuredContent"]["alert"]["note"], "");
    assert_eq!(
        harness.stub.alert_calls.lock().unwrap().as_slice(),
        ["create", "update", "update", "update"]
    );

    let missing = call(
        &url,
        "tok",
        "degenview_update_price_alert",
        json!({"alert_id": "123", "note": "x"}),
    );
    assert_eq!(error_code(&missing), "NOT_FOUND");
}

#[test]
fn bad_alert_edits_never_reach_the_app() {
    let harness = Harness::start(&[("c1", "tok", ALERT_ALL)]);
    let url = harness.url();
    let cases = [
        json!({"alert_id": "1"}),
        json!({"alert_id": "abc", "note": "x"}),
        json!({"alert_id": "1", "target_price": "-1"}),
        json!({"alert_id": "1", "target_price": "1e3"}),
        json!({"alert_id": "1", "target_price": ""}),
        json!({"alert_id": "1", "condition": "rises_by"}),
        json!({"alert_id": "1", "currency": "XYZ"}),
        json!({"alert_id": "1", "frequency": "hourly"}),
        json!({"alert_id": "1", "note": "a\u{7}b"}),
        json!({"alert_id": "1", "symbol": "ETHUSDT"}),
        json!({"alert_id": "1", "webhook_endpoint_ids": [1]}),
    ];
    for arguments in cases {
        let reply = rpc(
            &url,
            Some("tok"),
            "tools/call",
            json!({"name": "degenview_update_price_alert", "arguments": arguments}),
        );
        let json = reply.json();
        let rejected = json.get("error").is_some() || json["result"]["isError"] == json!(true);
        assert!(rejected, "accepted {arguments}: {}", reply.body);
    }
    assert!(harness.stub.alert_calls.lock().unwrap().is_empty());
}

#[test]
fn a_crossing_is_created_and_named_through_the_tools() {
    let harness = Harness::start(&[("c1", "tok", ALERT_ALL)]);
    let url = harness.url();
    // Both tools offer `crosses` beside the two one-sided conditions.
    for name in [
        "degenview_create_price_alert",
        "degenview_update_price_alert",
    ] {
        let tools = listed_tools(&url, "tok");
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        let schema = tool["inputSchema"].to_string();
        for condition in ["crosses", "crosses_above", "crosses_below"] {
            assert!(
                schema.contains(&format!("\"{condition}\"")),
                "{name}: {schema}"
            );
        }
    }
    let created = call(
        &url,
        "tok",
        "degenview_create_price_alert",
        json!({"source": "binance", "symbol": "btcusdt", "condition": "crosses", "target_price": "70000"}),
    );
    assert_eq!(created["isError"], json!(false), "{created}");
    assert_eq!(
        created["structuredContent"]["alert"]["condition"],
        "crosses"
    );
    let id = created["structuredContent"]["alert"]["alert_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Its direction can be changed, and back.
    let one_sided = call(
        &url,
        "tok",
        "degenview_update_price_alert",
        json!({"alert_id": id, "condition": "crosses_below"}),
    );
    assert_eq!(
        one_sided["structuredContent"]["alert"]["condition"],
        "crosses_below"
    );
}

#[test]
fn editing_is_not_implied_by_create_pause_or_delete() {
    let harness = Harness::start(&[(
        "c1",
        "tok",
        &[
            Permission::AlertsRead,
            Permission::AlertsCreate,
            Permission::AlertsPause,
            Permission::AlertsDelete,
        ],
    )]);
    let url = harness.url();
    let created = call(
        &url,
        "tok",
        "degenview_create_price_alert",
        create_args("70000"),
    );
    let id = created["structuredContent"]["alert"]["alert_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!tool_names(&url, "tok").contains(&"degenview_update_price_alert".to_owned()));
    let denied = call(
        &url,
        "tok",
        "degenview_update_price_alert",
        json!({"alert_id": id, "note": "x"}),
    );
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
    assert_eq!(
        harness.stub.alert_calls.lock().unwrap().as_slice(),
        ["create"]
    );
}

const PINE_ALL: &[Permission] = &[
    Permission::PineScriptsList,
    Permission::PineScriptsRead,
    Permission::PineDiagnosticsRead,
    Permission::PineInputsRead,
];

const GOOD_SCRIPT: &str = "//@version=6\nindicator(\"Good\", overlay=true)\nlen = input.int(20, \"Length\", minval=1)\nplot(ta.sma(close, len))\n";

fn seed_script(harness: &Harness, name: &str, source: &str) -> String {
    use crate::model::pine::script::ScriptType;
    let mut store = script_store_at(&harness.scripts_root);
    store
        .create(name, ScriptType::Indicator, Some(source), true)
        .unwrap()
        .id
}

#[test]
fn pine_scripts_can_be_listed_read_compiled_and_their_inputs_read() {
    let harness = Harness::start(&[("c1", "tok", PINE_ALL)]);
    let url = harness.url();
    let id = seed_script(&harness, "Good", GOOD_SCRIPT);

    // The name filter goes through the wire schema: a match, a miss, and an empty name refused.
    let hit = call(
        &url,
        "tok",
        "degenview_list_pine_scripts",
        json!({"name": "goo"}),
    );
    assert_eq!(hit["structuredContent"]["total"], json!(1), "{hit}");
    let miss = call(
        &url,
        "tok",
        "degenview_list_pine_scripts",
        json!({"name": "zzz"}),
    );
    assert_eq!(miss["structuredContent"]["total"], json!(0), "{miss}");
    let empty = call(
        &url,
        "tok",
        "degenview_list_pine_scripts",
        json!({"name": "  "}),
    );
    assert_eq!(error_code(&empty), "INVALID_ARGUMENT", "{empty}");

    let listed = call(&url, "tok", "degenview_list_pine_scripts", json!({}));
    assert_eq!(listed["isError"], json!(false), "{listed}");
    let scripts = listed["structuredContent"]["scripts"].as_array().unwrap();
    assert_eq!(scripts.len(), 1);
    assert_eq!(
        (
            scripts[0]["script_id"].as_str(),
            scripts[0]["script_type"].as_str()
        ),
        (Some(id.as_str()), Some("indicator"))
    );
    assert_eq!(scripts[0]["has_draft"], json!(false));

    let source = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "saved"}),
    );
    assert_eq!(source["structuredContent"]["source"], GOOD_SCRIPT);
    assert_eq!(source["structuredContent"]["version"], "saved");
    // `version` is optional and defaults to the saved text, as for compile and inputs: a client that
    // names only the script_id it was given must not be refused.
    let defaulted = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id}),
    );
    assert_eq!(defaulted["structuredContent"], source["structuredContent"]);
    assert_eq!(
        source["structuredContent"]["source_hash"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    let no_draft = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "draft"}),
    );
    assert_eq!(error_code(&no_draft), "NOT_FOUND");

    let compiled = call(
        &url,
        "tok",
        "degenview_compile_pine_script",
        json!({"script_id": id}),
    );
    assert_eq!(
        compiled["structuredContent"]["success"],
        json!(true),
        "{compiled}"
    );
    let broken = call(
        &url,
        "tok",
        "degenview_compile_pine_script",
        json!({"source": "//@version=6\nindicator(\"B\")\nplot(\n"}),
    );
    assert_eq!(broken["structuredContent"]["success"], json!(false));
    assert!(
        broken["structuredContent"]["diagnostics"][0]["line"]
            .as_u64()
            .unwrap()
            >= 1
    );

    let inputs = call(
        &url,
        "tok",
        "degenview_get_pine_inputs",
        json!({"script_id": id}),
    );
    let first = &inputs["structuredContent"]["inputs"][0];
    assert_eq!(
        (
            first["id"].as_str(),
            first["value_type"].as_str(),
            first["min"].as_f64()
        ),
        (Some("len"), Some("integer"), Some(1.0))
    );
    assert_eq!(first["default"], 20);
}

#[test]
fn each_pine_permission_gates_only_its_own_tool() {
    let harness = Harness::start(&[
        ("list", "list-tok", &[Permission::PineScriptsList]),
        ("read", "read-tok", &[Permission::PineScriptsRead]),
        ("diag", "diag-tok", &[Permission::PineDiagnosticsRead]),
        ("inputs", "inputs-tok", &[Permission::PineInputsRead]),
        ("charts", "charts-tok", BOTH),
    ]);
    let url = harness.url();
    let id = seed_script(&harness, "Good", GOOD_SCRIPT);
    let tools = [
        ("degenview_list_pine_scripts", json!({}), "list-tok"),
        (
            "degenview_get_pine_script",
            json!({"script_id": id, "version": "saved"}),
            "read-tok",
        ),
        (
            "degenview_compile_pine_script",
            json!({"script_id": id}),
            "diag-tok",
        ),
        (
            "degenview_get_pine_inputs",
            json!({"script_id": id}),
            "inputs-tok",
        ),
    ];
    for (tool, args, owner) in &tools {
        for token in [
            "list-tok",
            "read-tok",
            "diag-tok",
            "inputs-tok",
            "charts-tok",
        ] {
            let result = call(&url, token, tool, args.clone());
            if token == *owner {
                assert_eq!(result["isError"], json!(false), "{tool}: {result}");
            } else {
                assert_eq!(
                    error_code(&result),
                    "PERMISSION_DENIED",
                    "{tool} as {token}"
                );
            }
        }
    }
    assert_eq!(tool_names(&url, "read-tok"), ["degenview_get_pine_script"]);

    // Source is private: the global cap switches it off whatever the client was granted.
    harness.shared.replace(
        harness.shared.clients(),
        PermissionSet::of([Permission::PineScriptsList]),
    );
    let denied = call(
        &url,
        "read-tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "saved"}),
    );
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
}

#[test]
fn bad_pine_arguments_are_refused_and_paths_cannot_be_reached() {
    let harness = Harness::start(&[("c1", "tok", PINE_ALL)]);
    let url = harness.url();
    let id = seed_script(&harness, "Good", GOOD_SCRIPT);
    let cases = [
        (
            "degenview_get_pine_script",
            json!({"script_id": id, "version": "latest"}),
        ),
        (
            "degenview_get_pine_script",
            json!({"script_id": "../etc/passwd", "version": "saved"}),
        ),
        (
            "degenview_get_pine_script",
            json!({"script_id": "a/b", "version": "saved"}),
        ),
        (
            "degenview_get_pine_script",
            json!({"script_id": "", "version": "saved"}),
        ),
        (
            "degenview_get_pine_script",
            json!({"script_id": "x".repeat(65), "version": "saved"}),
        ),
        (
            "degenview_get_pine_script",
            json!({"script_id": id, "version": "saved", "path": "/etc/hosts"}),
        ),
        ("degenview_compile_pine_script", json!({})),
        (
            "degenview_compile_pine_script",
            json!({"script_id": id, "source": "plot(close)"}),
        ),
        (
            "degenview_compile_pine_script",
            json!({"source": "plot(close)", "version": "draft"}),
        ),
        (
            "degenview_compile_pine_script",
            json!({"source": "x".repeat(200_001)}),
        ),
        (
            "degenview_get_pine_inputs",
            json!({"script_id": id, "version": "other"}),
        ),
        (
            "degenview_get_pine_inputs",
            json!({"script_id": "..", "version": "saved"}),
        ),
    ];
    for (tool, arguments) in cases {
        let reply = rpc(
            &url,
            Some("tok"),
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
        );
        let json = reply.json();
        let rejected = json.get("error").is_some() || json["result"]["isError"] == json!(true);
        assert!(rejected, "accepted {tool} {arguments}: {}", reply.body);
    }
    let missing = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": "deadbeef", "version": "saved"}),
    );
    assert_eq!(error_code(&missing), "NOT_FOUND");
}

#[test]
fn script_errors_do_not_leak_file_system_paths() {
    let harness = Harness::start(&[("c1", "tok", PINE_ALL)]);
    let url = harness.url();
    let root = harness.scripts_root.to_string_lossy().into_owned();
    for (tool, args) in [
        (
            "degenview_get_pine_script",
            json!({"script_id": "nope", "version": "saved"}),
        ),
        ("degenview_list_pine_scripts", json!({})),
        (
            "degenview_compile_pine_script",
            json!({"script_id": "nope"}),
        ),
    ] {
        let reply = rpc(
            &url,
            Some("tok"),
            "tools/call",
            json!({"name": tool, "arguments": args}),
        );
        assert!(
            !reply.body.contains(&root),
            "{tool} leaked a path: {}",
            reply.body
        );
    }
}

const PINE_INSTANCE_ALL: &[Permission] = &[
    Permission::PineScriptsList,
    Permission::PineInputsRead,
    Permission::PineStylesRead,
    Permission::PineReportsRead,
    Permission::PineAlertsRead,
];

fn instance_args() -> Value {
    json!({"workspace_id": "1", "chart_id": "2", "instance_id": "1"})
}

#[test]
fn applied_pine_tools_reach_the_app_and_return_typed_results() {
    let harness = Harness::start(&[("c1", "tok", PINE_INSTANCE_ALL)]);
    let url = harness.url();
    let list = call(
        &url,
        "tok",
        "degenview_list_chart_pine_instances",
        json!({"workspace_id": "1", "chart_id": "2"}),
    );
    assert_eq!(list["isError"], json!(false), "{list}");
    assert_eq!(
        list["structuredContent"]["instances"][0]["script_name"],
        "Strat"
    );

    let detail = call(&url, "tok", "degenview_get_pine_instance", instance_args());
    assert_eq!(detail["structuredContent"]["bar_count"], 500);
    // With no script behind it, the instance is simply unlinked (filled in on the worker side).
    assert_eq!(detail["structuredContent"]["script_status"], "unlinked");

    let styles = call(&url, "tok", "degenview_get_pine_styles", instance_args());
    assert_eq!(styles["structuredContent"]["available"], json!(false));

    let mut report_args = instance_args();
    report_args["trades_limit"] = json!(10);
    report_args["include_equity"] = json!(true);
    let report = call(&url, "tok", "degenview_get_pine_report", report_args);
    assert_eq!(report["isError"], json!(false), "{report}");
    assert_eq!(report["structuredContent"]["available"], json!(false));
    assert_eq!(report["structuredContent"]["reason"], "No report yet");

    let alerts = call(&url, "tok", "degenview_list_pine_alerts", json!({}));
    assert_eq!(
        alerts["structuredContent"]["event_history_available"],
        json!(false)
    );

    let missing = call(
        &url,
        "tok",
        "degenview_get_pine_report",
        json!({"workspace_id": "1", "chart_id": "2", "instance_id": "9"}),
    );
    assert_eq!(error_code(&missing), "NOT_FOUND");
}

#[test]
fn each_applied_pine_permission_gates_only_its_own_tool() {
    let harness = Harness::start(&[
        ("list", "list-tok", &[Permission::PineScriptsList]),
        ("inputs", "inputs-tok", &[Permission::PineInputsRead]),
        ("styles", "styles-tok", &[Permission::PineStylesRead]),
        ("reports", "reports-tok", &[Permission::PineReportsRead]),
        ("alerts", "alerts-tok", &[Permission::PineAlertsRead]),
    ]);
    let url = harness.url();
    let tools = [
        (
            "degenview_list_chart_pine_instances",
            json!({"workspace_id": "1", "chart_id": "2"}),
            "list-tok",
        ),
        ("degenview_get_pine_instance", instance_args(), "inputs-tok"),
        ("degenview_get_pine_styles", instance_args(), "styles-tok"),
        ("degenview_get_pine_report", instance_args(), "reports-tok"),
        ("degenview_list_pine_alerts", json!({}), "alerts-tok"),
    ];
    for (tool, args, owner) in &tools {
        for token in [
            "list-tok",
            "inputs-tok",
            "styles-tok",
            "reports-tok",
            "alerts-tok",
        ] {
            let result = call(&url, token, tool, args.clone());
            if token == *owner {
                assert_eq!(result["isError"], json!(false), "{tool}: {result}");
            } else {
                assert_eq!(
                    error_code(&result),
                    "PERMISSION_DENIED",
                    "{tool} as {token}"
                );
            }
        }
    }
    // Each denied call stopped before the app: only the five owners' calls arrived.
    assert_eq!(harness.stub.pine_calls.lock().unwrap().len(), 5);
}

#[test]
fn bad_applied_pine_arguments_never_reach_the_app() {
    let harness = Harness::start(&[("c1", "tok", PINE_INSTANCE_ALL)]);
    let url = harness.url();
    let mut cases = vec![
        (
            "degenview_get_pine_instance",
            json!({"workspace_id": "1", "chart_id": "2"}),
        ),
        (
            "degenview_get_pine_instance",
            json!({"workspace_id": "1", "chart_id": "x", "instance_id": "1"}),
        ),
        (
            "degenview_get_pine_instance",
            json!({"workspace_id": "1", "chart_id": "2", "instance_id": "-1"}),
        ),
        (
            "degenview_get_pine_styles",
            json!({"workspace_id": "w", "chart_id": "2", "instance_id": "1"}),
        ),
        (
            "degenview_list_chart_pine_instances",
            json!({"workspace_id": "1"}),
        ),
        (
            "degenview_list_chart_pine_instances",
            json!({"workspace_id": "1", "chart_id": "2", "extra": 1}),
        ),
    ];
    for bad in [
        json!({"trades_limit": 0}),
        json!({"trades_limit": 5000}),
        json!({"trades_offset": -1}),
        json!({"include_equity": "yes"}),
        json!({"source": "x"}),
    ] {
        let mut args = instance_args();
        for (key, value) in bad.as_object().unwrap() {
            args[key] = value.clone();
        }
        cases.push(("degenview_get_pine_report", args));
    }
    for (tool, arguments) in cases {
        let reply = rpc(
            &url,
            Some("tok"),
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
        );
        let json = reply.json();
        let rejected = json.get("error").is_some() || json["result"]["isError"] == json!(true);
        assert!(rejected, "accepted {tool} {arguments}: {}", reply.body);
    }
    assert!(harness.stub.pine_calls.lock().unwrap().is_empty());
}

const EDIT_V1: &str = "//@version=6\nindicator(\"E\")\nplot(close)\n";
const EDIT_V2: &str = "//@version=6\nindicator(\"E\")\nplot(open)\n";
const EDIT_V3: &str = "//@version=6\nindicator(\"E\")\nplot(high)\n";

fn sha(text: &str) -> String {
    crate::store::scripts::hash_source(text)
}

#[test]
fn a_script_is_edited_as_a_draft_and_only_then_saved() {
    let harness = Harness::start(&[(
        "c1",
        "tok",
        &[
            Permission::PineScriptsRead,
            Permission::PineScriptsWrite,
            Permission::PineScriptsSave,
        ],
    )]);
    let url = harness.url();
    let id = seed_script(&harness, "Edit me", EDIT_V1);

    let draft = call(
        &url,
        "tok",
        "degenview_update_pine_script",
        json!({"script_id": id, "source": EDIT_V2, "expected_revision": sha(EDIT_V1)}),
    );
    assert_eq!(draft["isError"], json!(false), "{draft}");
    let result = &draft["structuredContent"];
    assert_eq!(
        (result["action"].as_str(), result["status"].as_str()),
        (Some("update_draft"), Some("updated"))
    );
    assert_eq!(result["previous_revision"], sha(EDIT_V1));
    assert_eq!(result["revision"], sha(EDIT_V2));
    assert_eq!(result["has_draft"], json!(true));
    // The draft's own diagnostics come back with it.
    assert_eq!(result["compile"]["success"], json!(true));
    assert_eq!(result["compile"]["version"], "draft");

    // Saved and draft are now different texts, and only the draft moved.
    let saved = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "saved"}),
    );
    let draft_read = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "draft"}),
    );
    assert_eq!(saved["structuredContent"]["source"], EDIT_V1);
    assert_eq!(draft_read["structuredContent"]["source"], EDIT_V2);

    // Saving needs the reviewed draft's revision.
    let wrong = call(
        &url,
        "tok",
        "degenview_save_pine_script",
        json!({"script_id": id, "expected_revision": sha(EDIT_V1)}),
    );
    assert_eq!(error_code(&wrong), "CONFLICT");
    let done = call(
        &url,
        "tok",
        "degenview_save_pine_script",
        json!({"script_id": id, "expected_revision": sha(EDIT_V2)}),
    );
    assert_eq!(done["isError"], json!(false), "{done}");
    assert_eq!(done["structuredContent"]["status"], "saved");
    assert!(done["structuredContent"]["saved_revision_id"].is_string());
    assert_eq!(done["structuredContent"]["compile"]["success"], json!(true));
    let saved = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "saved"}),
    );
    assert_eq!(saved["structuredContent"]["source"], EDIT_V2);
    let gone = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "draft"}),
    );
    assert_eq!(error_code(&gone), "NOT_FOUND");
}

#[test]
fn a_stale_edit_is_a_conflict_and_the_newer_text_survives() {
    let harness = Harness::start(&[(
        "c1",
        "tok",
        &[Permission::PineScriptsWrite, Permission::PineScriptsRead],
    )]);
    let url = harness.url();
    let id = seed_script(&harness, "Race", EDIT_V1);
    let edit = |source: &str, revision: &str| {
        call(
            &url,
            "tok",
            "degenview_update_pine_script",
            json!({"script_id": id, "source": source, "expected_revision": revision}),
        )
    };
    // Two clients read V1; the first wins, the second is told so.
    assert_eq!(edit(EDIT_V2, &sha(EDIT_V1))["isError"], json!(false));
    let lost = edit(EDIT_V3, &sha(EDIT_V1));
    assert_eq!(error_code(&lost), "CONFLICT");
    assert!(
        lost["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains(&sha(EDIT_V2))
    );
    let draft = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "draft"}),
    );
    assert_eq!(draft["structuredContent"]["source"], EDIT_V2);
    // Re-reading and retrying works.
    assert_eq!(edit(EDIT_V3, &sha(EDIT_V2))["isError"], json!(false));
}

#[test]
fn saving_a_draft_with_errors_is_refused_and_the_draft_is_kept() {
    let harness = Harness::start(&[(
        "c1",
        "tok",
        &[
            Permission::PineScriptsWrite,
            Permission::PineScriptsSave,
            Permission::PineScriptsRead,
        ],
    )]);
    let url = harness.url();
    let id = seed_script(&harness, "Broken", EDIT_V1);
    let broken = "//@version=6\nindicator(\"E\")\nplot(\n";
    let draft = call(
        &url,
        "tok",
        "degenview_update_pine_script",
        json!({"script_id": id, "source": broken, "expected_revision": sha(EDIT_V1)}),
    );
    // A broken draft is allowed (it is only a draft) and its problems are reported.
    assert_eq!(draft["isError"], json!(false));
    assert_eq!(
        draft["structuredContent"]["compile"]["success"],
        json!(false)
    );
    assert!(
        draft["structuredContent"]["compile"]["error_count"]
            .as_u64()
            .unwrap()
            > 0
    );

    let refused = call(
        &url,
        "tok",
        "degenview_save_pine_script",
        json!({"script_id": id, "expected_revision": sha(broken)}),
    );
    assert_eq!(error_code(&refused), "COMPILATION_FAILED");
    let saved = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "saved"}),
    );
    assert_eq!(saved["structuredContent"]["source"], EDIT_V1);
    let kept = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "draft"}),
    );
    assert_eq!(kept["structuredContent"]["source"], broken);
}

#[test]
fn editing_and_saving_are_separate_permissions_and_neither_is_implied_by_reading() {
    let harness = Harness::start(&[
        (
            "reader",
            "read-tok",
            &[
                Permission::PineScriptsRead,
                Permission::PineScriptsList,
                Permission::PineDiagnosticsRead,
            ],
        ),
        ("writer", "write-tok", &[Permission::PineScriptsWrite]),
        ("saver", "save-tok", &[Permission::PineScriptsSave]),
    ]);
    let url = harness.url();
    let id = seed_script(&harness, "Gate", EDIT_V1);
    let update = json!({"script_id": id, "source": EDIT_V2, "expected_revision": sha(EDIT_V1)});
    let save = json!({"script_id": id, "expected_revision": sha(EDIT_V1)});

    for token in ["read-tok", "save-tok"] {
        assert_eq!(
            error_code(&call(
                &url,
                token,
                "degenview_update_pine_script",
                update.clone()
            )),
            "PERMISSION_DENIED",
            "{token}"
        );
    }
    for token in ["read-tok", "write-tok"] {
        assert_eq!(
            error_code(&call(
                &url,
                token,
                "degenview_save_pine_script",
                save.clone()
            )),
            "PERMISSION_DENIED",
            "{token}"
        );
    }
    assert!(
        harness.stub.pine_calls.lock().unwrap().is_empty(),
        "no denied call reached the app"
    );
    assert!(!tool_names(&url, "read-tok").contains(&"degenview_update_pine_script".to_owned()));
    assert_eq!(
        tool_names(&url, "write-tok"),
        ["degenview_update_pine_script"]
    );
    assert_eq!(tool_names(&url, "save-tok"), ["degenview_save_pine_script"]);

    // The global cap overrides a grant: with writes capped off, even the writer is refused.
    harness.shared.replace(
        harness.shared.clients(),
        PermissionSet::of([Permission::PineScriptsRead]),
    );
    assert_eq!(
        error_code(&call(
            &url,
            "write-tok",
            "degenview_update_pine_script",
            update
        )),
        "PERMISSION_DENIED"
    );
    let read = call(
        &url,
        "read-tok",
        "degenview_get_pine_script",
        json!({"script_id": id, "version": "saved"}),
    );
    assert_eq!(
        read["structuredContent"]["source"], EDIT_V1,
        "nothing was written"
    );
}

#[test]
fn bad_edit_arguments_never_reach_the_app() {
    let harness = Harness::start(&[(
        "c1",
        "tok",
        &[Permission::PineScriptsWrite, Permission::PineScriptsSave],
    )]);
    let url = harness.url();
    let id = seed_script(&harness, "Args", EDIT_V1);
    let good = sha(EDIT_V1);
    let cases = [
        (
            "degenview_update_pine_script",
            json!({"script_id": id, "source": EDIT_V2}),
        ),
        (
            "degenview_update_pine_script",
            json!({"script_id": id, "source": EDIT_V2, "expected_revision": "abc"}),
        ),
        (
            "degenview_update_pine_script",
            json!({"script_id": id, "source": EDIT_V2, "expected_revision": good.to_uppercase()}),
        ),
        (
            "degenview_update_pine_script",
            json!({"script_id": id, "source": EDIT_V2, "expected_revision": "z".repeat(64)}),
        ),
        (
            "degenview_update_pine_script",
            json!({"script_id": "../x", "source": EDIT_V2, "expected_revision": good}),
        ),
        (
            "degenview_update_pine_script",
            json!({"script_id": id, "source": "x".repeat(200_001), "expected_revision": good}),
        ),
        (
            "degenview_update_pine_script",
            json!({"script_id": id, "source": EDIT_V2, "expected_revision": good, "path": "/tmp/x"}),
        ),
        (
            "degenview_update_pine_script",
            json!({"script_id": id, "source": 5, "expected_revision": good}),
        ),
        ("degenview_save_pine_script", json!({"script_id": id})),
        (
            "degenview_save_pine_script",
            json!({"script_id": id, "expected_revision": "nope"}),
        ),
        (
            "degenview_save_pine_script",
            json!({"script_id": id, "expected_revision": good, "source": EDIT_V2}),
        ),
    ];
    for (tool, arguments) in cases {
        let reply = rpc(
            &url,
            Some("tok"),
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
        );
        let json = reply.json();
        let rejected = json.get("error").is_some() || json["result"]["isError"] == json!(true);
        assert!(rejected, "accepted {tool} {arguments}: {}", reply.body);
    }
    assert!(harness.stub.pine_calls.lock().unwrap().is_empty());
}

// MARK: Applying scripts to charts

const APPLY_ONLY: &[Permission] = &[Permission::ChartsPineInstancesWrite];

fn apply_args(script_id: &str) -> Value {
    json!({"workspace_id": "1", "chart_id": "2", "script_id": script_id})
}

#[test]
fn applying_scripts_has_its_own_permission() {
    let harness = Harness::start(&[
        ("apply", "apply-tok", APPLY_ONLY),
        (
            "indicators",
            "ind-tok",
            &[Permission::ChartsIndicatorsWrite],
        ),
        (
            "scripts",
            "scripts-tok",
            &[
                Permission::PineScriptsWrite,
                Permission::PineScriptsSave,
                Permission::PineScriptsList,
            ],
        ),
    ]);
    let url = harness.url();
    let id = seed_script(&harness, "Good", GOOD_SCRIPT);
    let tools = [
        ("degenview_add_pine_script_to_chart", apply_args(&id)),
        (
            "degenview_update_pine_instance",
            json!({"workspace_id": "1", "chart_id": "2", "instance_id": "1", "visible": false}),
        ),
        ("degenview_remove_pine_instance", instance_args()),
    ];
    for (tool, args) in &tools {
        let allowed = call(&url, "apply-tok", tool, args.clone());
        assert_eq!(allowed["isError"], json!(false), "{tool}: {allowed}");
        for token in ["ind-tok", "scripts-tok"] {
            let denied = call(&url, token, tool, args.clone());
            assert_eq!(
                error_code(&denied),
                "PERMISSION_DENIED",
                "{tool} as {token}"
            );
        }
    }
    assert_eq!(
        tool_names(&url, "apply-tok"),
        [
            "degenview_add_pine_script_to_chart",
            "degenview_remove_pine_instance",
            "degenview_update_pine_instance",
        ]
    );
    assert!(
        !tool_names(&url, "ind-tok").contains(&"degenview_add_pine_script_to_chart".to_owned())
    );

    harness
        .shared
        .replace(harness.shared.clients(), PermissionSet::none());
    let denied = call(&url, "apply-tok", tools[0].0, tools[0].1.clone());
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
}

#[test]
fn a_saved_script_reaches_the_app_with_checked_inputs() {
    use degenview_pine::compiler::program::InputValue;
    let harness = Harness::start(&[("c1", "tok", APPLY_ONLY)]);
    let url = harness.url();
    let id = seed_script(&harness, "Good", GOOD_SCRIPT);

    let mut args = apply_args(&id);
    args["inputs"] = json!({"len": 50});
    args["visible"] = json!(false);
    let result = call(&url, "tok", "degenview_add_pine_script_to_chart", args);
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(result["structuredContent"]["status"], json!("added"));
    assert_eq!(result["structuredContent"]["instance_id"], json!("7"));

    // A value equal to the input's default is no override, as in the Inputs card.
    let mut at_default = apply_args(&id);
    at_default["inputs"] = json!({"len": 20.0});
    let result = call(
        &url,
        "tok",
        "degenview_add_pine_script_to_chart",
        at_default,
    );
    assert_eq!(result["isError"], json!(false), "{result}");

    let applied = harness.stub.applied.lock().unwrap();
    assert_eq!(applied.len(), 2);
    assert_eq!(applied[0].script_id, id);
    assert_eq!(applied[0].name, "Good");
    assert_eq!(applied[0].source, GOOD_SCRIPT);
    assert_eq!(applied[0].inputs.get("len"), Some(&InputValue::Int(50)));
    assert!(applied[1].inputs.is_empty());
}

#[test]
fn an_unusable_script_or_input_never_reaches_the_app() {
    use crate::model::pine::script::ScriptType;
    let harness = Harness::start(&[("c1", "tok", APPLY_ONLY)]);
    let url = harness.url();
    let good = seed_script(&harness, "Good", GOOD_SCRIPT);
    let broken = seed_script(
        &harness,
        "Broken",
        "//@version=6\nindicator(\"B\")\nplot(close\n",
    );
    let library = {
        let mut store = script_store_at(&harness.scripts_root);
        store
            .create("Lib", ScriptType::Library, None, true)
            .unwrap()
            .id
    };
    let with_inputs = |inputs: Value| {
        let mut args = apply_args(&good);
        args["inputs"] = inputs;
        args
    };
    let cases = [
        ("unknown script", apply_args("nope")),
        ("not an id", apply_args("../x")),
        ("library", apply_args(&library)),
        ("does not compile", apply_args(&broken)),
        ("unknown input", with_inputs(json!({"width": 3}))),
        ("wrong type", with_inputs(json!({"len": "ten"}))),
        ("below minimum", with_inputs(json!({"len": 0}))),
        ("fraction for int", with_inputs(json!({"len": 2.5}))),
        ("flag for number", with_inputs(json!({"len": true}))),
        (
            "null chart",
            json!({"workspace_id": "1", "chart_id": "x", "script_id": good}),
        ),
        ("extra field", {
            let mut args = apply_args(&good);
            args["color"] = json!("red");
            args
        }),
        ("visible not a flag", {
            let mut args = apply_args(&good);
            args["visible"] = json!("yes");
            args
        }),
    ];
    for (why, arguments) in cases {
        let reply = rpc(
            &url,
            Some("tok"),
            "tools/call",
            json!({"name": "degenview_add_pine_script_to_chart", "arguments": arguments}),
        );
        let json = reply.json();
        let rejected = json.get("error").is_some() || json["result"]["isError"] == json!(true);
        assert!(rejected, "accepted ({why}) {arguments}: {}", reply.body);
    }
    // Updates need something to change, and ids that are ids.
    for arguments in [
        json!({"workspace_id": "1", "chart_id": "2", "instance_id": "1"}),
        json!({"workspace_id": "1", "chart_id": "2", "instance_id": "1", "inputs": {}}),
        json!({"workspace_id": "1", "chart_id": "2", "instance_id": "x", "visible": true}),
    ] {
        let result = call(
            &url,
            "tok",
            "degenview_update_pine_instance",
            arguments.clone(),
        );
        assert_eq!(error_code(&result), "INVALID_ARGUMENT", "{arguments}");
    }
    assert!(harness.stub.pine_calls.lock().unwrap().is_empty());
    assert!(harness.stub.applied.lock().unwrap().is_empty());
}

#[test]
fn an_applied_script_can_be_changed_and_removed() {
    let harness = Harness::start(&[("c1", "tok", APPLY_ONLY)]);
    let url = harness.url();
    let result = call(
        &url,
        "tok",
        "degenview_update_pine_instance",
        json!({
            "workspace_id": "1", "chart_id": "2", "instance_id": "1",
            "inputs": {"len": 30, "unset": null}, "visible": false
        }),
    );
    assert_eq!(result["isError"], json!(false), "{result}");
    let result = call(
        &url,
        "tok",
        "degenview_remove_pine_instance",
        instance_args(),
    );
    assert_eq!(result["structuredContent"]["status"], json!("removed"));

    let updates = harness.stub.instance_updates.lock().unwrap();
    assert_eq!(updates.len(), 1);
    let (inputs, visible) = &updates[0];
    assert_eq!(*visible, Some(false));
    let inputs = inputs.as_ref().unwrap();
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs["unset"], None);
    assert!(inputs["len"].is_some());
    assert_eq!(
        *harness.stub.pine_calls.lock().unwrap(),
        ["update", "remove"]
    );
}

#[test]
fn a_strategys_properties_reach_the_app_checked() {
    use crate::model::pine::strategy_properties::BarMagnifier;
    use degenview_pine::strategy::QuantityType;
    let harness = Harness::start(&[("c1", "tok", APPLY_ONLY)]);
    let url = harness.url();
    let update = |properties: serde_json::Value| {
        call(
            &url,
            "tok",
            "degenview_update_pine_instance",
            json!({
                "workspace_id": "1", "chart_id": "2", "instance_id": "1",
                "properties": properties
            }),
        )
    };
    let result = update(json!({
        "initial_capital": 2500, "quantity_type": "cash", "quantity_value": 100,
        "commission_percent": 0.1, "pyramiding": 2, "bar_magnifier": "5m"
    }));
    assert_eq!(result["isError"], json!(false), "{result}");
    let result = update(json!({}));
    assert_eq!(result["isError"], json!(false), "{result}");
    for (bad, why) in [
        (json!({"quantity_type": "cash"}), "a size with no amount"),
        (json!({"commission_percent": 101}), "commission over 100%"),
        (json!({"initial_capital": -5}), "no capital"),
        (json!({"bar_magnifier": "soon"}), "not a timeframe"),
        (json!({"leverage": 3}), "not a property"),
        (json!({"pyramiding": 0}), "no entry at all"),
    ] {
        let result = update(bad.clone());
        assert_eq!(result["isError"], json!(true), "{why}: {bad} gave {result}");
        if bad.get("commission_percent").is_some() {
            assert!(
                result.to_string().contains("properties.commission_percent"),
                "errors name the argument given: {result}"
            );
        }
    }

    let updates = harness.stub.property_updates.lock().unwrap();
    assert_eq!(updates.len(), 2, "only the valid ones reach the app");
    let set = updates[0].as_ref().unwrap();
    assert_eq!(set.overrides.initial_capital, Some(2_500.0));
    assert_eq!(set.overrides.quantity, Some((QuantityType::Cash, 100.0)));
    assert_eq!(set.overrides.pyramiding, Some(2));
    assert_eq!(
        set.magnifier,
        BarMagnifier {
            enabled: true,
            timeframe: Some(degenview_market_core::Timeframe::parse("5m").unwrap()),
        }
    );
    assert!(
        updates[1].as_ref().unwrap().is_default(),
        "{{}} clears them"
    );
}

// MARK: Candles and drawings

const CANDLE_ONLY: &[Permission] = &[Permission::ChartsCandlesRead];
const DRAW_ALL: &[Permission] = &[
    Permission::ChartsCandlesRead,
    Permission::DrawingsRead,
    Permission::DrawingsWrite,
    Permission::DrawingsDelete,
];

fn chart_args() -> Value {
    json!({"workspace_id": "1", "chart_id": "2"})
}

fn with(mut base: Value, extra: Value) -> Value {
    for (key, value) in extra.as_object().unwrap() {
        base[key] = value.clone();
    }
    base
}

fn time_of_day(day: i64) -> String {
    crate::mcp::chart::data::iso(T0 + day * DAY)
}

#[test]
fn candles_and_drawings_have_their_own_permissions() {
    let harness = Harness::start(&[
        ("candles", "candles-tok", CANDLE_ONLY),
        ("read", "read-tok", &[Permission::DrawingsRead]),
        ("write", "write-tok", &[Permission::DrawingsWrite]),
        ("delete", "delete-tok", &[Permission::DrawingsDelete]),
        ("charts", "charts-tok", BOTH),
    ]);
    let url = harness.url();
    let tools = [
        ("degenview_get_candles", chart_args(), "candles-tok"),
        ("degenview_list_drawings", chart_args(), "read-tok"),
        (
            "degenview_add_drawings",
            with(
                chart_args(),
                json!({"drawings": [{
                    "tool": "trend_line",
                    "a": {"time": time_of_day(2), "price": 100.0},
                    "b": {"time": time_of_day(9), "price": 105.0}
                }]}),
            ),
            "write-tok",
        ),
        (
            "degenview_delete_drawings",
            with(chart_args(), json!({"drawing_ids": ["1"]})),
            "delete-tok",
        ),
    ];
    let tokens = [
        "candles-tok",
        "read-tok",
        "write-tok",
        "delete-tok",
        "charts-tok",
    ];
    // Run them in order so the delete has something to delete.
    for (tool, args, owner) in &tools {
        for token in tokens {
            let result = call(&url, token, tool, args.clone());
            if token == *owner {
                assert_eq!(result["isError"], json!(false), "{tool}: {result}");
            } else {
                assert_eq!(
                    error_code(&result),
                    "PERMISSION_DENIED",
                    "{tool} as {token}"
                );
            }
        }
    }
    assert_eq!(
        tool_names(&url, "candles-tok"),
        [
            "degenview_get_candles",
            "degenview_get_indicator_values",
            "degenview_get_session_stats"
        ]
    );
    assert_eq!(tool_names(&url, "read-tok"), ["degenview_list_drawings"]);
    assert_eq!(
        tool_names(&url, "write-tok"),
        ["degenview_add_drawings", "degenview_update_drawing"]
    );
    assert_eq!(
        tool_names(&url, "delete-tok"),
        ["degenview_delete_drawings"]
    );
    // Neither seeing the chart nor creating charts implies reading its candles or drawing on it.
    assert!(
        !tool_names(&url, "charts-tok")
            .iter()
            .any(|name| name.contains("candles") || name.contains("drawing"))
    );
    harness
        .shared
        .replace(harness.shared.clients(), PermissionSet::none());
    let denied = call(&url, "candles-tok", "degenview_get_candles", chart_args());
    assert_eq!(error_code(&denied), "PERMISSION_DENIED");
}

#[test]
fn candles_arrive_as_named_columns_and_page_back_without_overlap() {
    let harness = Harness::start(&[("c1", "tok", CANDLE_ONLY)]);
    let url = harness.url();
    let page = |extra: Value| {
        let result = call(
            &url,
            "tok",
            "degenview_get_candles",
            with(chart_args(), extra),
        );
        assert_eq!(result["isError"], json!(false), "{result}");
        result["structuredContent"].clone()
    };
    let newest = page(json!({"limit": 10}));
    assert_eq!(
        newest["columns"],
        json!(["time", "open", "high", "low", "close", "volume"])
    );
    assert_eq!(newest["count"], json!(10));
    assert_eq!(newest["loaded_bars"], json!(30));
    assert_eq!(newest["instrument"], json!("BINANCE:BTCUSDT"));
    assert_eq!(newest["timeframe"], json!("1D"));
    assert_eq!(newest["bars"][9][0], json!(time_of_day(29)));
    assert_eq!(newest["range"]["from"], json!(time_of_day(20)));
    assert_eq!(newest["has_older_loaded"], json!(true));
    assert_eq!(newest["last_bar_forming"], json!(true));
    let high = newest["summary"]["high"].as_f64().unwrap();
    let highest_row = newest["bars"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[2].as_f64().unwrap())
        .fold(f64::MIN, f64::max);
    assert_eq!(high, highest_row);

    // `before` takes the `from` of the last page, in the form it was written.
    let older = page(json!({"limit": 10, "before": newest["range"]["from"]}));
    assert_eq!(older["bars"][9][0], json!(time_of_day(19)));
    assert_eq!(older["bars"][0][0], json!(time_of_day(10)));
    assert_eq!(older["last_bar_forming"], json!(false));
    let oldest = page(json!({"limit": 50, "before": older["range"]["from"]}));
    assert_eq!(oldest["count"], json!(10));
    assert_eq!(oldest["has_older_loaded"], json!(false));
    // The default is a generous page, not everything.
    assert_eq!(page(json!({}))["count"], json!(30));
}

#[test]
fn bad_candle_and_drawing_arguments_never_reach_the_app() {
    let harness = Harness::start(&[("c1", "tok", DRAW_ALL)]);
    let url = harness.url();
    let line = |extra: Value| {
        with(
            json!({
                "tool": "trend_line",
                "a": {"time": time_of_day(2), "price": 100.0},
                "b": {"time": time_of_day(9), "price": 105.0}
            }),
            extra,
        )
    };
    let add = |drawing: Value| with(chart_args(), json!({"drawings": [drawing]}));
    let cases = [
        (
            "degenview_get_candles",
            with(chart_args(), json!({"limit": 0})),
        ),
        (
            "degenview_get_candles",
            with(chart_args(), json!({"limit": 5000})),
        ),
        (
            "degenview_get_candles",
            with(chart_args(), json!({"before": "tomorrow"})),
        ),
        (
            "degenview_get_candles",
            with(chart_args(), json!({"extra": 1})),
        ),
        (
            "degenview_get_candles",
            json!({"workspace_id": "x", "chart_id": "2"}),
        ),
        ("degenview_list_drawings", json!({"workspace_id": "1"})),
        (
            "degenview_add_drawings",
            with(chart_args(), json!({"drawings": []})),
        ),
        (
            "degenview_add_drawings",
            with(chart_args(), json!({"drawings": vec![line(json!({})); 26]})),
        ),
        ("degenview_add_drawings", add(line(json!({"color": "red"})))),
        ("degenview_add_drawings", add(line(json!({"width": 0})))),
        ("degenview_add_drawings", add(line(json!({"dash": "wavy"})))),
        ("degenview_add_drawings", add(line(json!({"tool": "fib"})))),
        (
            "degenview_add_drawings",
            add(line(json!({"text": "label"}))),
        ),
        (
            "degenview_add_drawings",
            add(line(json!({"fill_color": "#112233"}))),
        ),
        (
            "degenview_add_drawings",
            add(line(json!({"stroke": "blue"}))),
        ),
        (
            "degenview_add_drawings",
            add(line(json!({"a": {"time": "soon", "price": 1.0}}))),
        ),
        (
            "degenview_add_drawings",
            add(line(json!({"a": {"time": time_of_day(2)}}))),
        ),
        (
            "degenview_add_drawings",
            add(line(
                json!({"a": {"time": time_of_day(2), "price": 1, "price_from": "low"}}),
            )),
        ),
        (
            "degenview_add_drawings",
            add(line(
                json!({"a": {"time": time_of_day(2), "price_from": "mid"}}),
            )),
        ),
        (
            "degenview_update_drawing",
            with(chart_args(), json!({"drawing_id": "1"})),
        ),
        (
            "degenview_update_drawing",
            with(chart_args(), json!({"drawing_id": "0", "hidden": true})),
        ),
        (
            "degenview_update_drawing",
            with(chart_args(), json!({"drawing_id": "x", "hidden": true})),
        ),
        (
            "degenview_update_drawing",
            with(chart_args(), json!({"drawing_id": "1", "color": "nope"})),
        ),
        (
            "degenview_delete_drawings",
            with(chart_args(), json!({"drawing_ids": []})),
        ),
        (
            "degenview_delete_drawings",
            with(chart_args(), json!({"drawing_ids": ["a"]})),
        ),
        (
            "degenview_delete_drawings",
            with(chart_args(), json!({"drawing_ids": vec!["1"; 51]})),
        ),
    ];
    for (tool, arguments) in cases {
        let reply = rpc(
            &url,
            Some("tok"),
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
        );
        let json = reply.json();
        let rejected = json.get("error").is_some() || json["result"]["isError"] == json!(true);
        assert!(rejected, "accepted {tool} {arguments}: {}", reply.body);
    }
    assert!(harness.stub.draw_calls.lock().unwrap().is_empty());
}

#[test]
fn an_agent_reads_the_candles_and_draws_a_support_line_through_the_lows() {
    let harness = Harness::start(&[("c1", "tok", DRAW_ALL)]);
    let url = harness.url();

    // Read the bars and find the three swing lows, as an agent would.
    let result = call(
        &url,
        "tok",
        "degenview_get_candles",
        with(chart_args(), json!({"limit": 100})),
    );
    let bars = result["structuredContent"]["bars"]
        .as_array()
        .unwrap()
        .clone();
    let lows: Vec<&Value> = bars
        .iter()
        .filter(|row| {
            let index = bars.iter().position(|other| other[0] == row[0]).unwrap();
            index > 0
                && index + 1 < bars.len()
                && row[3].as_f64() < bars[index - 1][3].as_f64()
                && row[3].as_f64() < bars[index + 1][3].as_f64()
        })
        .collect();
    assert_eq!(lows.len(), 5, "{lows:?}");
    let (first, middle, last) = (lows[0], lows[2], lows[4]);

    // Draw through the first and last, running on to the right; mark the middle one with a zone.
    let drawn = call(
        &url,
        "tok",
        "degenview_add_drawings",
        with(
            chart_args(),
            json!({"drawings": [
                {
                    "tool": "trend_line",
                    "a": {"time": first[0], "price_from": "low"},
                    "b": {"time": last[0], "price_from": "low"},
                    "color": "#FFC107", "dash": "dashed", "extend_right": true
                },
                {
                    "tool": "rectangle",
                    "a": {"time": middle[0], "price": 108.0},
                    "b": {"time": time_of_day(40), "price": 104.0},
                    "color": "#2962FF", "text": "Demand"
                }
            ]}),
        ),
    );
    assert_eq!(drawn["isError"], json!(false), "{drawn}");
    let added = &drawn["structuredContent"];
    assert_eq!(added["status"], json!("added"));
    assert_eq!(added["drawing_ids"], json!(["1", "2"]));
    assert_eq!(added["total_drawings"], json!(2));
    let line = &added["drawings"][0];
    assert_eq!(line["tool"], json!("trend_line"));
    assert_eq!(line["anchors"][0]["time"], first[0]);
    // price_from read the bar's low, not a number the agent typed.
    assert_eq!(line["anchors"][0]["price"], first[3]);
    assert_eq!(line["anchors"][1]["price"], last[3]);
    assert_eq!(line["style"]["color"], json!("#FFC107FF"));
    assert_eq!(line["style"]["dash"], json!("dashed"));
    assert_eq!(line["style"]["extend_right"], json!(true));
    assert_eq!(added["drawings"][1]["text"], json!("Demand"));
    // The zone's right edge is in the future; it is kept, not snapped.
    assert_eq!(
        added["drawings"][1]["anchors"][1]["time"],
        json!(time_of_day(40))
    );

    // The listing agrees with what was returned.
    let listed = call(&url, "tok", "degenview_list_drawings", chart_args());
    assert_eq!(listed["structuredContent"]["total"], json!(2));
    assert_eq!(
        listed["structuredContent"]["drawings"][0],
        added["drawings"][0]
    );

    // Nudge the line and recolour it; the zone is left alone.
    let moved = call(
        &url,
        "tok",
        "degenview_update_drawing",
        with(
            chart_args(),
            json!({"drawing_id": "1", "color": "#00C853", "b": {"time": last[0], "price": 108.0}}),
        ),
    );
    assert_eq!(moved["isError"], json!(false), "{moved}");
    assert_eq!(moved["structuredContent"]["status"], json!("updated"));
    assert_eq!(
        moved["structuredContent"]["drawings"][0]["anchors"][1]["price"],
        json!(108.0)
    );
    assert_eq!(
        moved["structuredContent"]["drawings"][0]["style"]["color"],
        json!("#00C853FF")
    );
    let again = call(
        &url,
        "tok",
        "degenview_update_drawing",
        with(chart_args(), json!({"drawing_id": "1", "color": "#00C853"})),
    );
    assert_eq!(again["structuredContent"]["status"], json!("unchanged"));

    let gone = call(
        &url,
        "tok",
        "degenview_delete_drawings",
        with(chart_args(), json!({"drawing_ids": ["1", "2"]})),
    );
    assert_eq!(gone["structuredContent"]["status"], json!("removed"));
    assert_eq!(gone["structuredContent"]["total_drawings"], json!(0));
    assert!(harness.stub.chart.lock().unwrap().drawings.is_empty());
}

#[test]
fn one_bad_drawing_refuses_the_batch_and_a_locked_one_is_left_alone() {
    let harness = Harness::start(&[("c1", "tok", DRAW_ALL)]);
    let url = harness.url();
    let good = json!({
        "tool": "trend_line",
        "a": {"time": time_of_day(2), "price": 100.0},
        "b": {"time": time_of_day(9), "price": 105.0}
    });
    let outside = json!({
        "tool": "trend_line",
        "a": {"time": time_of_day(-50), "price_from": "high"},
        "b": {"time": time_of_day(9), "price": 105.0}
    });
    let refused = call(
        &url,
        "tok",
        "degenview_add_drawings",
        with(chart_args(), json!({"drawings": [good.clone(), outside]})),
    );
    let message = refused["structuredContent"]["message"].as_str().unwrap();
    assert_eq!(error_code(&refused), "INVALID_ARGUMENT");
    assert!(
        message.contains("Drawing 2") && message.contains("loaded candles"),
        "{message}"
    );
    assert!(harness.stub.chart.lock().unwrap().drawings.is_empty());

    let made = call(
        &url,
        "tok",
        "degenview_add_drawings",
        with(chart_args(), json!({"drawings": [good.clone(), good]})),
    );
    assert_eq!(made["structuredContent"]["drawing_ids"], json!(["1", "2"]));
    // The person locks one in the app.
    harness.stub.chart.lock().unwrap().drawings[0].set_locked(true);
    let listed = call(&url, "tok", "degenview_list_drawings", chart_args());
    assert_eq!(
        listed["structuredContent"]["drawings"][0]["editable"],
        json!(false)
    );
    let edit = call(
        &url,
        "tok",
        "degenview_update_drawing",
        with(chart_args(), json!({"drawing_id": "1", "hidden": true})),
    );
    assert_eq!(error_code(&edit), "CONFLICT");
    // Deleting both is refused as a whole: the unlocked one stays too.
    let delete = call(
        &url,
        "tok",
        "degenview_delete_drawings",
        with(chart_args(), json!({"drawing_ids": ["2", "1"]})),
    );
    assert_eq!(error_code(&delete), "CONFLICT");
    assert_eq!(harness.stub.chart.lock().unwrap().drawings.len(), 2);
    let unknown = call(
        &url,
        "tok",
        "degenview_update_drawing",
        with(chart_args(), json!({"drawing_id": "77", "hidden": true})),
    );
    assert_eq!(error_code(&unknown), "NOT_FOUND");
    let elsewhere = call(
        &url,
        "tok",
        "degenview_list_drawings",
        json!({"workspace_id": "1", "chart_id": "99"}),
    );
    assert_eq!(error_code(&elsewhere), "NOT_FOUND");
}

#[test]
fn tool_schemas_use_only_standard_formats() {
    let harness = Harness::start(&[("c1", "tok", ALL)]);
    let reply = rpc(&harness.url(), Some("tok"), "tools/list", json!({}));
    assert_eq!(reply.status, 200, "{}", reply.body);
    fn formats(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if let Some(format) = map.get("format").and_then(Value::as_str) {
                    found.push(format.to_owned());
                }
                map.values().for_each(|v| formats(v, found));
            }
            Value::Array(items) => items.iter().for_each(|v| formats(v, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    formats(&reply.json()["result"]["tools"], &mut found);
    assert!(
        found.iter().all(|f| !f.starts_with("uint")),
        "non-standard formats left: {found:?}"
    );
    // Unsigned integers still say they are non-negative.
    assert!(reply.body.contains("\"minimum\":0"), "{}", reply.body);
}

/// A formula is a symbol, so a client must not be told to cut one off short of what is read.
#[test]
fn a_symbol_may_be_as_long_as_a_formula() {
    let harness = Harness::start(&[("c1", "tok", ALL)]);
    let reply = rpc(&harness.url(), Some("tok"), "tools/list", json!({}));
    let tools = reply.json()["result"]["tools"].clone();
    let tools = tools.as_array().expect("tools");
    for name in [
        "degenview_add_chart",
        "degenview_create_price_alert",
        "degenview_get_market_candles",
    ] {
        let tool = tools.iter().find(|tool| tool["name"] == name).expect(name);
        assert_eq!(
            tool["inputSchema"]["properties"]["symbol"]["maxLength"],
            degenview_market_core::market::formula::MAX_BYTES,
            "{name}"
        );
    }
}

mod audit;
mod backtest;
mod calendar;
mod chart_control;
mod confirmation;
mod create_script;
mod data;
mod doji_tools;
mod drawing_tools;
mod fundamentals;
mod hardening;
mod in_app;
mod indicator;
mod market;
mod paper;
mod portfolio;
mod replay;
mod session_stats;
mod snapshot;
mod tls;
mod tool_proxy;
