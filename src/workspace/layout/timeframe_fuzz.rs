//! Random sequences of what a person can do to a tab whose charts are on different timeframes,
//! checking after each step what must always hold. Deterministic: a failure names its seed.
//!
//! The markets are Tiingo's, which without a key fail before any request: nothing here reaches the
//! network, and the candles are planted, each marked with the timeframe it was planted for.

use crate::model::portfolio::card::{CardKind, PortfolioCard};
use crate::model::tab::link::{LinkColor, LinkSignal};
use crate::model::{ReplayCommand, ReplayStart};
use crate::workspace::test_support::{candle, empty_workspace};
use crate::workspace::{ChartWorkspace, PersistedWorkspace};
use degenview_market_core::{DataSource, InstrumentId, Timeframe};
use eframe::egui;
use std::collections::BTreeMap;

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % sides
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        (!items.is_empty()).then(|| &items[self.roll(items.len())])
    }
}

fn timeframes() -> [Timeframe; 5] {
    [
        Timeframe::MINUTE_1,
        Timeframe::HOUR_1,
        Timeframe::HOUR_4,
        Timeframe::DAY_1,
        Timeframe::WEEK_1,
    ]
}

fn market(n: usize) -> InstrumentId {
    InstrumentId::new(DataSource::Tiingo, format!("m{n}"))
}

/// Candles that say which timeframe they were planted for.
fn plant(workspace: &mut ChartWorkspace) {
    let shared = workspace.shared_timeframe;
    for chart in workspace
        .charts
        .iter_mut()
        .filter(|chart| chart.is_market())
    {
        let timeframe = chart.timeframe_in(shared);
        let step = timeframe.nominal_ms();
        chart.candles = (0..30)
            .map(|n| candle(n * step, timeframe.nominal_ms() as f64))
            .collect();
    }
}

fn effective(workspace: &ChartWorkspace) -> BTreeMap<u64, Timeframe> {
    workspace
        .charts
        .iter()
        .filter(|chart| chart.is_market())
        .map(|chart| (chart.id, chart.timeframe_in(workspace.shared_timeframe)))
        .collect()
}

fn check(workspace: &ChartWorkspace, context: &str) {
    let shared = workspace.shared_timeframe;
    for chart in &workspace.charts {
        if workspace.sync.timeframe {
            assert_eq!(
                chart.own_timeframe, None,
                "linked, yet a chart has its own. {context}"
            );
        }
        assert_ne!(
            chart.own_timeframe,
            Some(shared),
            "an own timeframe equal to the shared one. {context}"
        );
        // Candles left from another timeframe would be drawn and read as this one's.
        if chart.is_market()
            && let Some(first) = chart.candles.first()
        {
            assert_eq!(
                first.close as i64,
                chart.timeframe_in(shared).nominal_ms(),
                "candles of another timeframe. {context}"
            );
        }
    }
    let focused = workspace
        .resolved_focused_id()
        .and_then(|id| workspace.charts.iter().find(|chart| chart.id == id))
        .filter(|chart| chart.is_market())
        .or_else(|| workspace.charts.iter().find(|chart| chart.is_market()));
    assert_eq!(
        workspace.timeframe(),
        focused.map_or(shared, |chart| chart.timeframe_in(shared)),
        "the tab speaks of another chart. {context}"
    );
    let mut ids: Vec<u64> = workspace.charts.iter().map(|chart| chart.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), workspace.charts.len(), "ids repeat. {context}");
}

/// Quitting and launching again changes nothing the person set.
fn relaunched(workspace: &ChartWorkspace, ctx: &egui::Context) -> ChartWorkspace {
    let json = serde_json::to_string(&workspace.persisted()).expect("encode");
    let saved: PersistedWorkspace = serde_json::from_str(&json).expect("decode");
    ChartWorkspace::restored(
        saved,
        workspace.watchlist.clone(),
        workspace.quote_book.clone(),
        workspace.quote_coordinator.clone(),
        workspace.store.clone(),
        ctx,
    )
}

fn step(
    workspace: &mut ChartWorkspace,
    dice: &mut Dice,
    next_market: &mut usize,
    ctx: &egui::Context,
) -> String {
    let ids: Vec<u64> = workspace.charts.iter().map(|chart| chart.id).collect();
    let market_ids: Vec<u64> = effective(workspace).keys().copied().collect();
    let timeframe = *dice.pick(&timeframes()).expect("timeframes");
    match dice.roll(18) {
        0 | 1 => {
            let before = effective(workspace);
            let focused = workspace.focused_market_chart().map(|chart| chart.id);
            let (linked, can) = (workspace.sync.timeframe, workspace.can_pick_timeframe());
            workspace.pick_timeframe(timeframe, ctx);
            let after = effective(workspace);
            for (id, was) in before {
                let reached = can && (linked || focused == Some(id));
                assert_eq!(
                    after[&id],
                    if reached { timeframe } else { was },
                    "a pick reached the wrong charts (linked {linked}, focused {focused:?})"
                );
            }
            format!("pick {}", timeframe.label())
        }
        2 => {
            if let Some(id) = dice.pick(&ids) {
                workspace.focus_chart(*id);
            }
            "focus".into()
        }
        3 => {
            let mut sync = workspace.sync;
            sync.timeframe = !sync.timeframe;
            let spoke_of = workspace.timeframe();
            workspace.set_sync(sync, ctx);
            if sync.timeframe {
                assert!(
                    effective(workspace).values().all(|each| *each == spoke_of),
                    "linking left a chart behind"
                );
            }
            format!("link timeframes {}", sync.timeframe)
        }
        4 => {
            if workspace.charts.len() < 6 {
                let before = effective(workspace);
                let spoke_of = workspace.timeframe();
                *next_market += 1;
                let added = workspace.add_chart_for(&market(*next_market), ctx).chart_id;
                let after = effective(workspace);
                assert_eq!(after[&added], spoke_of, "a new chart on another timeframe");
                for (id, was) in before {
                    assert_eq!(after[&id], was, "adding a chart moved another");
                }
            }
            "add chart".into()
        }
        5 => {
            workspace.add_card(PortfolioCard::new(CardKind::Allocation, None));
            "add card".into()
        }
        6 => {
            if workspace.charts.len() > 1
                && let Some(id) = dice.pick(&ids)
            {
                let before = effective(workspace);
                workspace.remove_chart(*id);
                for (other, now) in effective(workspace) {
                    assert_eq!(before[&other], now, "removing a chart moved another");
                }
            }
            "remove chart".into()
        }
        7 => {
            if let Some(id) = dice.pick(&market_ids) {
                let before = effective(workspace);
                *next_market += 1;
                let item = crate::model::watchlist::WatchlistInstrument::new(
                    market(*next_market),
                    "m",
                    "m",
                );
                workspace.switch_chart_for_fuzz(*id, &item, ctx);
                assert_eq!(
                    effective(workspace),
                    before,
                    "a new market moved a timeframe"
                );
            }
            "switch market".into()
        }
        8 => {
            let before = effective(workspace);
            workspace.undo(ctx);
            assert_eq!(effective(workspace), before, "undo moved a timeframe");
            "undo".into()
        }
        9 => {
            if let Some(id) = dice.pick(&market_ids) {
                let before = effective(workspace);
                *next_market += 1;
                workspace.add_overlay(*id, market(*next_market), None);
                workspace.tick_overlays(ctx);
                assert_eq!(effective(workspace), before);
            }
            "compare".into()
        }
        10 => {
            workspace.set_timeframe_for_mcp(timeframe, ctx);
            assert!(effective(workspace).values().all(|each| *each == timeframe));
            "agent sets timeframe".into()
        }
        11 => {
            let before = effective(workspace);
            let focused = workspace.focused_market_chart().map(|chart| chart.id);
            let linked = workspace.sync.timeframe;
            let signal = LinkSignal::Timeframe(timeframe);
            let sequence = workspace.link_state.next_for_fuzz();
            if workspace.apply_link(sequence, &signal, ctx) {
                for (id, now) in effective(workspace) {
                    let reached = linked || focused == Some(id);
                    assert_eq!(now, if reached { timeframe } else { before[&id] });
                }
            }
            "linked tab picks".into()
        }
        12 => {
            if let Some(id) = dice.pick(&market_ids) {
                let _ = workspace.replay_command(ReplayCommand::Start {
                    chart_id: Some(*id),
                    at: ReplayStart::At(dice.roll(30) as i64 * timeframe.nominal_ms()),
                });
            }
            "replay start".into()
        }
        13 => {
            let _ = workspace.replay_command(ReplayCommand::StepForward(1));
            workspace.tick_replay();
            "replay step".into()
        }
        14 => {
            let _ = workspace.replay_command(ReplayCommand::Stop);
            "replay stop".into()
        }
        15 => {
            // A tab with no chart focused speaks of the first, which is what a relaunch focuses.
            let state =
                |w: &ChartWorkspace| (effective(w), w.sync, w.resolved_focused_id(), w.timeframe());
            let before = state(workspace);
            let again = relaunched(workspace, ctx);
            assert_eq!(state(&again), before, "a relaunch changed the tab");
            let mut written = workspace.persisted();
            written.focused = again.persisted().focused;
            assert_eq!(again.persisted(), written);
            *workspace = again;
            "relaunch".into()
        }
        16 => {
            let name = format!("layout {}", dice.roll(3));
            let saved = (effective(workspace), workspace.sync);
            let known = workspace
                .load_saved_views()
                .into_iter()
                .find(|view| view.name == name);
            if known.is_none() && !workspace.charts.is_empty() {
                assert!(workspace.save_named(name, None));
                assert!(!workspace.is_dirty(), "dirty straight after saving");
                let id = workspace.active_view().expect("saved").id;
                workspace.request_open_saved_view(id, ctx);
                assert_eq!(
                    (effective(workspace), workspace.sync),
                    saved,
                    "the layout opened otherwise than it was saved"
                );
            }
            "save layout".into()
        }
        _ => {
            let views = workspace.load_saved_views();
            if let Some(view) = dice.pick(&views) {
                workspace.apply_saved_view(view, ctx);
                assert!(!workspace.is_dirty(), "dirty straight after opening");
                for chart in &view.charts {
                    if chart.card.is_none() {
                        assert_eq!(
                            effective(workspace)[&chart.id],
                            chart.timeframe.unwrap_or(view.timeframe)
                        );
                    }
                }
            }
            "open layout".into()
        }
    }
}

fn run(seeds: std::ops::Range<u64>, steps: usize) {
    let ctx = egui::Context::default();
    for seed in seeds {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut workspace = empty_workspace(1);
        workspace.link = Some(LinkColor::ALL[0]);
        let mut next_market = 0;
        for _ in 0..2 {
            next_market += 1;
            workspace.add_chart_for(&market(next_market), &ctx);
        }
        let mut history = Vec::new();
        for number in 0..steps {
            plant(&mut workspace);
            history.push(format!("{number}"));
            let did = step(&mut workspace, &mut dice, &mut next_market, &ctx);
            *history.last_mut().expect("pushed") = did;
            let recent = &history[history.len().saturating_sub(8)..];
            check(
                &workspace,
                &format!("seed {seed} step {number}: {recent:?}"),
            );
        }
    }
}

#[test]
fn random_use_keeps_timeframes_consistent() {
    run(0..60, 60);
}

#[test]
#[ignore = "the long run: cargo test -p degenview --lib timeframe_fuzz -- --ignored"]
fn random_use_keeps_timeframes_consistent_at_length() {
    run(60..4_000, 120);
}
