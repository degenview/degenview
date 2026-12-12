use super::*;
use crate::model::alert::pine::PineAlertState;
use crate::pine::builtins::alert::call::call_sites;
use crate::pine::compiler::{self, NoLibraries};
use degenview_market::error::ErrorKind;
use degenview_market_core::{DataSource, Kline};
use std::sync::Arc;

const SYMBOL: &str = "BINANCE:BTCUSDT";
const TF: Timeframe = Timeframe::HOUR_1;
const HOUR: i64 = 3_600_000;
const NOW: i64 = 4 * HOUR + 100;
const CALL: &str = "//@version=6\nindicator(\"S\")\nalert(\"any\", alert.freq_all)";
const MIXED: &str = "//@version=6\nindicator(\"S\")\nalertcondition(close > 100, \"Buy\", \"first\")\n\
    alertcondition(close > 100, \"Buy\", \"second\")\nalert(\"any\", alert.freq_all)";

fn row(id: u64, source: &str) -> PineAlertSubscription {
    PineAlertSubscription {
        id,
        workspace_id: None,
        chart_id: 0,
        instance_id: None,
        script_id: None,
        script_name: "S".into(),
        source: source.into(),
        inputs: HashMap::new(),
        symbol_key: SYMBOL.into(),
        timeframe: TF.interval().into(),
        source_hash: crate::store::scripts::hash_source(source),
        note: String::new(),
        state: PineAlertState::Active,
        created_at_ms: 0,
        webhook_endpoint_ids: Vec::new(),
        snapshot: Some(PineAlertSnapshot::default()),
    }
}

fn select(row: &mut PineAlertSubscription, condition: usize, frequency: PineAlertFrequency) {
    let source = compiler::compile(&row.source, Limits::default(), &NoLibraries);
    assert!(source.is_valid(), "{:?}", source.diagnostics);
    let site = call_sites(&source.statements)
        .into_iter()
        .filter(|site| site.is_condition)
        .nth(condition)
        .expect("condition");
    let snapshot = row.snapshot.as_mut().expect("snapshot");
    snapshot.selector = PineAlertSelector::Condition(site.site);
    snapshot.frequency = frequency;
}

fn setup(rows: &[PineAlertSubscription]) -> (Store, PineSubscriptionHost) {
    let store = Store::open_in_memory().expect("open");
    store.replace_pine_subscriptions(rows).expect("write");
    let host = PineSubscriptionHost::load(&store);
    (store, host)
}

fn market() -> MarketSnapshot {
    MarketSnapshot {
        bars: Arc::new(
            (0..5)
                .map(|index| Kline {
                    open_time: index * HOUR,
                    close_time: (index + 1) * HOUR,
                    open: 100.0,
                    high: 105.0,
                    low: 99.0,
                    close: 101.0,
                    volume: 1.0,
                })
                .collect(),
        ),
        restated: 0,
        error: None,
    }
}

fn update(
    host: &mut PineSubscriptionHost,
    data: &MarketSnapshot,
    time: i64,
) -> Vec<(PineAlertSubscription, AlertEvent)> {
    host.prepare(time);
    host.evaluate(|_| Some(data), time)
}

fn tick(data: &mut MarketSnapshot) {
    Arc::make_mut(&mut data.bars)[4].close += 0.1;
}

#[test]
fn group_fans_out_selected_calls_and_conditions_without_replaying_history() {
    let (mut first, mut second) = (row(1, MIXED), row(2, MIXED));
    select(&mut first, 0, PineAlertFrequency::OncePerBarClose);
    first.snapshot.as_mut().unwrap().message = Some("confirmed {{close}}".into());
    select(&mut second, 1, PineAlertFrequency::All);
    let (_, mut host) = setup(&[first, second, row(3, MIXED)]);
    let mut data = market();
    assert!(update(&mut host, &data, NOW).is_empty());
    assert_eq!(host.running.len(), 1);
    tick(&mut data);
    let fired = update(&mut host, &data, NOW + 1);
    assert_eq!(
        fired
            .iter()
            .map(|(row, event)| (row.id, event.message.as_str()))
            .collect::<Vec<_>>(),
        [(2, "second"), (3, "any")]
    );
    let fired = update(&mut host, &data, 5 * HOUR + 30_000);
    let (_, close) = fired
        .iter()
        .find(|(row, _)| row.id == 1)
        .expect("selected close");
    assert_eq!(close.message, "confirmed 101.1");
    assert_eq!(close.frequency, AlertFrequency::OncePerBarClose);
    assert!(close.is_confirmed);
}

#[test]
fn identical_configurations_with_many_deliveries_only_have_one_run() {
    let rows = (1..=100)
        .map(|id| {
            let mut row = row(id, CALL);
            let snapshot = row.snapshot.as_mut().unwrap();
            snapshot.name = format!("Alert {id}");
            snapshot.revision = id;
            row
        })
        .collect::<Vec<_>>();
    let (_, mut host) = setup(&rows);
    let mut data = market();
    assert!(update(&mut host, &data, NOW).is_empty());
    assert_eq!(host.running.len(), 1);
    tick(&mut data);
    assert_eq!(update(&mut host, &data, NOW + 1).len(), rows.len());
}

#[test]
fn delivery_edits_keep_execution_state_and_pause_discards_it() {
    let (store, mut host) = setup(&[row(1, CALL)]);
    let mut data = market();
    assert!(update(&mut host, &data, NOW).is_empty());
    let mut edited = row(1, CALL);
    edited.note = "Desk".into();
    edited.snapshot.as_mut().unwrap().revision = 2;
    store.replace_pine_subscriptions(&[edited.clone()]).unwrap();
    host.reload(&store);
    tick(&mut data);
    let fired = update(&mut host, &data, NOW + 1);
    assert_eq!(fired[0].0, edited);
    let mut paused = edited.clone();
    paused.state = PineAlertState::Paused;
    store.replace_pine_subscriptions(&[paused]).unwrap();
    host.reload(&store);
    tick(&mut data);
    assert!(update(&mut host, &data, NOW + 2).is_empty());
    assert!(host.running.is_empty());
    assert_eq!(host.data_status(1), None);

    store.replace_pine_subscriptions(&[edited]).unwrap();
    host.reload(&store);
    assert!(update(&mut host, &data, NOW + 3).is_empty());
    tick(&mut data);
    assert_eq!(update(&mut host, &data, NOW + 4).len(), 1);
}

#[test]
fn expiration_stops_dispatch_and_owner_handoff_warms_up_again() {
    let mut expired = row(1, CALL);
    expired.snapshot.as_mut().unwrap().expires_at_ms = Some(NOW + 1);
    let (_, mut host) = setup(&[expired, row(2, CALL)]);
    let mut data = market();
    assert!(update(&mut host, &data, NOW).is_empty());
    tick(&mut data);
    let fired = update(&mut host, &data, NOW + 1);
    assert_eq!(fired.iter().map(|(row, _)| row.id).collect::<Vec<_>>(), [2]);
    assert_eq!(host.data_status(1), None);
    host.suspend();
    assert!(host.running.is_empty());
    assert_eq!(host.data_status(2), None);
    tick(&mut data);
    assert!(update(&mut host, &data, NOW + 2).is_empty());
    tick(&mut data);
    assert_eq!(update(&mut host, &data, NOW + 3).len(), 1);
}

#[test]
fn restatement_and_reconnection_rebuild_silently() {
    let (_, mut host) = setup(&[row(1, CALL)]);
    let mut data = market();
    assert!(update(&mut host, &data, NOW).is_empty());
    tick(&mut data);
    data.restated += 1;
    assert!(update(&mut host, &data, NOW + 1).is_empty());
    tick(&mut data);
    assert_eq!(update(&mut host, &data, NOW + 2).len(), 1);
    let error = ProviderError::new(DataSource::Binance, ErrorKind::Interrupted);
    data.error = Some(error.clone());
    tick(&mut data);
    assert!(update(&mut host, &data, NOW + 3).is_empty());
    assert_eq!(host.data_status(1), Some(PineAlertDataStatus::Stale(error)));
    data.error = None;
    assert!(update(&mut host, &data, NOW + 4).is_empty());
    tick(&mut data);
    assert_eq!(update(&mut host, &data, NOW + 5).len(), 1);
}

#[test]
fn distinct_inputs_markets_or_construction_keep_separate_controllers() {
    let source = "//@version=6\nindicator(\"S\")\namount = input.int(1)\nalert(str.tostring(amount), alert.freq_all)";
    let mut inputs = row(2, source);
    inputs.inputs.insert("amount".into(), StoredInput::Int(7));
    let mut symbol = row(3, source);
    symbol.symbol_key = "BINANCE:ETHUSDT".into();
    let mut synthetic = row(4, source);
    synthetic.snapshot.as_mut().unwrap().construction = Some(synthetic::Construction::HeikinAshi);
    let (_, mut host) = setup(&[row(1, source), inputs, symbol, synthetic]);
    assert!(update(&mut host, &market(), NOW).is_empty());
    assert_eq!(host.running.len(), 4);
}

#[test]
fn legacy_rows_wait_for_review_unless_one_chart_verifies_the_old_attachment() {
    let mut legacy = row(1, CALL);
    legacy.snapshot = None;
    legacy.chart_id = 10;
    legacy.workspace_id = Some(2);
    legacy.instance_id = Some(4);
    let (_, mut host) = setup(&[legacy.clone()]);
    assert!(update(&mut host, &market(), NOW).is_empty());
    assert!(host.running.is_empty());
    let chart = |workspace_id| ChartFeed {
        on: ChartKey {
            workspace_id,
            chart_id: 10,
        },
        symbol_key: SYMBOL.to_owned(),
        timeframe: TF.interval().to_owned(),
        construction: None,
        instances: vec![PineInstance::new(4, None, "S", CALL)],
    };
    assert_eq!(
        confirmed_legacy(&[legacy.clone()], &[chart(1), chart(2)]),
        [1]
    );
    assert!(confirmed_legacy(&[legacy.clone()], &[chart(1), chart(3)]).is_empty());
    let mut duplicate = legacy.clone();
    duplicate.id = 2;
    assert!(confirmed_legacy(&[legacy, duplicate], &[chart(2)]).is_empty());
}

#[test]
fn stopped_script_recovers_on_a_successful_restatement_and_status_is_mirrored() {
    let source = "//@version=6\nindicator(\"S\")\nif barstate.isrealtime and close > 102\n    runtime.error(\"late\")\nalert(\"hi\", alert.freq_all)";
    let (store, mut host) = setup(&[row(1, source)]);
    let mut view = PineSubscriptionHost::load(&store);
    let mut data = market();
    assert!(update(&mut host, &data, NOW).is_empty());
    Arc::make_mut(&mut data.bars)[4].close = 103.0;
    assert!(update(&mut host, &data, NOW + 1).is_empty());
    host.publish_status(&mut view);
    let Some(ScriptFailure::Runtime(diagnostic)) = view.failure(1) else {
        panic!("runtime error is visible without accessing the controller");
    };
    assert_eq!(diagnostic.message, "late");
    Arc::make_mut(&mut data.bars)[4].close = 101.0;
    assert!(update(&mut host, &data, NOW + 2).is_empty());
    assert!(host.failure(1).is_some());
    data.restated += 1;
    assert!(update(&mut host, &data, NOW + 3).is_empty());
    assert_eq!(host.failure(1), None);
    tick(&mut data);
    assert_eq!(update(&mut host, &data, NOW + 4).len(), 1);
}
