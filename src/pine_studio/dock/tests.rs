use super::*;
use crate::model::ChartType;
use crate::model::pine::instance::PineInstance;
use crate::pine_studio::ExitReason;
use crate::pine_studio::debug::StartMode;
use crate::pine_studio::run_bars::ChartBars;
use crate::store::Store;
use crate::store::scripts::ScriptStore;
use crate::ui::PickKind;
use crate::ui::pine::logs_view::LogsAction;
use crate::ui::render_tests::{Clicker, Screen};
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, Timeframe};
use degenview_pine::compiler::program::{ChartTheme, InputValue};
use eframe::egui::vec2;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Rig {
    shared: SharedStore,
    root: PathBuf,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("degenview-dock-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let shared: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        Self { shared, root }
    }

    /// An editor over the rig's store, its scripts read: a tab opened, or the app started again.
    fn editor(&self, id: u64) -> PineStudio {
        let store = ScriptStore::new(self.root.join("Scripts"), self.root.join("ScriptMetadata"));
        let mut studio = PineStudio::with_script_store(id, self.shared.clone(), Some(store));
        studio.ensure_loaded();
        studio
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn frame(studio: &mut PineStudio, screen: &mut Screen) -> Vec<PineStudioAction> {
    let mut actions = Vec::new();
    screen.run(Vec::new(), |ui| {
        actions.extend(studio.dock_ui(ui, None, None));
    });
    actions
}

/// A frame of `studio` on a screen that can be clicked.
fn settle(studio: &mut PineStudio, clicker: &mut Clicker) {
    clicker.frame(Vec::new(), &mut |ui: &mut egui::Ui| {
        studio.dock_ui(ui, None, None);
    });
}

fn type_into(studio: &mut PineStudio, text: &str) {
    studio.open.as_mut().unwrap().editor.source.push_str(text);
}

#[test]
fn the_editor_starts_on_the_script_the_studio_tab_had_and_then_keeps_its_own() {
    let rig = Rig::new("prefs");
    let studio = rig.editor(1);
    let (first, second) = (studio.scripts[0].id.clone(), studio.scripts[1].id.clone());
    drop(studio);
    rig.shared
        .lock()
        .unwrap()
        .set_setting(
            "pineStudio.layout",
            &serde_json::json!({ "selectedScriptId": second }),
        )
        .unwrap();

    let mut docked = rig.editor(2);
    docked.fill_empty_panel();
    assert_eq!(docked.open_script_id(), Some(second.as_str()));
    docked.open_script(&first);
    frame(&mut docked, &mut Screen::new(vec2(500.0, 700.0)));

    let mut again = rig.editor(3);
    again.fill_empty_panel();
    assert_eq!(again.open_script_id(), Some(first.as_str()));
}

#[test]
fn closing_a_chart_tab_asks_only_about_the_script_in_its_editor() {
    let rig = Rig::new("exit");
    let mut docked = rig.editor(1);
    let (first, second) = (docked.scripts[0].id.clone(), docked.scripts[1].id.clone());
    // The draft of the first script is not this tab's to ask about.
    let draft = crate::model::pine::script::ScriptDraft {
        script_id: first,
        source: "// kept as a draft\n".into(),
        modified_at_ms: 0,
        based_on_revision_id: None,
    };
    docked.with_store(|store| store.save_draft(&draft));
    docked.open_script(&second);
    assert!(!docked.begin_exit(ExitReason::CloseTab));
    assert!(
        docked.begin_exit(ExitReason::Quit),
        "a quit asks about every draft"
    );
}

#[test]
fn adding_to_the_chart_saves_the_typing_first() {
    let rig = Rig::new("add");
    let mut docked = rig.editor(1);
    let id = docked.scripts[0].id.clone();
    docked.open_script(&id);
    type_into(&mut docked, "// on the chart\n");

    docked.add_open_to_chart(false);
    docked.apply_cmds(&egui::Context::default());

    assert!(!docked.open.as_ref().unwrap().editor.is_dirty());
    assert!(matches!(
        docked.actions.as_slice(),
        [PineStudioAction::AddToChart { source, .. }] if source.ends_with("// on the chart\n")
    ));
}

#[test]
fn a_script_on_the_chart_is_only_saved() {
    let rig = Rig::new("update");
    let mut docked = rig.editor(1);
    let id = docked.scripts[0].id.clone();
    docked.open_script(&id);
    type_into(&mut docked, "// updated\n");

    docked.add_open_to_chart(true);
    docked.apply_cmds(&egui::Context::default());

    assert!(!docked.open.as_ref().unwrap().editor.is_dirty());
    assert!(docked.actions.is_empty());
}

#[test]
fn a_panel_with_nothing_to_show_starts_a_script_and_comes_back_to_it() {
    let rig = Rig::new("untitled");
    let mut docked = rig.editor(1);
    docked.fill_empty_panel();
    let id = docked.open_script_id().unwrap().to_owned();
    assert_eq!(docked.script_named(&id).unwrap().name, "Untitled script");
    let scripts = docked.scripts.len();

    docked.open = None;
    docked.panel_closed();
    docked.fill_empty_panel();

    assert_eq!(docked.open_script_id(), Some(id.as_str()));
    assert_eq!(docked.scripts.len(), scripts);
}

#[test]
fn the_console_button_opens_the_console_and_closes_it() {
    let rig = Rig::new("console");
    let mut docked = rig.editor(1);
    let mut clicker = Clicker::new(vec2(600.0, 500.0));
    settle(&mut docked, &mut clicker);
    settle(&mut docked, &mut clicker);
    assert!(!docked.prefs.console_open);
    for open in [true, false] {
        clicker.click("Console", &mut |ui: &mut egui::Ui| {
            docked.dock_ui(ui, None, None);
        });
        assert_eq!(docked.prefs.console_open, open);
    }
}

#[test]
fn a_console_button_with_a_warning_opens_the_problems() {
    let rig = Rig::new("alert");
    let mut docked = rig.editor(1);
    docked.fill_empty_panel();
    docked.prefs.console_tab = ConsoleTab::Logs;
    type_into(&mut docked, "plot(missing)\n");
    docked.open.as_mut().unwrap().editor.request_compile();
    let mut clicker = Clicker::new(vec2(600.0, 500.0));
    settle(&mut docked, &mut clicker);
    let deadline = Instant::now() + Duration::from_secs(15);
    while docked.open.as_ref().unwrap().editor.diagnostics.is_empty() {
        assert!(Instant::now() < deadline, "the script was not checked");
        std::thread::sleep(Duration::from_millis(5));
        settle(&mut docked, &mut clicker);
    }
    // The check runs at a frame's end: the next one shows it.
    settle(&mut docked, &mut clicker);
    clicker.click("Console, 1 error", &mut |ui: &mut egui::Ui| {
        docked.dock_ui(ui, None, None);
    });
    assert!(docked.prefs.console_open);
    assert_eq!(docked.prefs.console_tab, ConsoleTab::Problems);
}

fn bar(open_time: i64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + 59_999,
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close: 1.5,
        volume: 10.0,
    }
}

fn chart_bars(candles: &[Kline]) -> ChartBars<'_> {
    ChartBars {
        ticker: "BTCUSDT",
        source: DataSource::Binance,
        timeframe: Timeframe::MINUTE_1,
        chart_type: ChartType::Candles,
        session: SessionMode::Regular,
        candles,
        visible_range: None,
        theme: ChartTheme::DARK,
        replay: None,
        construction: None,
        first: candles.first(),
    }
}

#[test]
fn the_debugger_and_the_profiler_run_over_the_charts_bars() {
    let rig = Rig::new("run-bars");
    let mut docked = rig.editor(1);
    docked.fill_empty_panel();
    docked.prefs.debug_open = true;
    assert!(docked.wants_chart_bars());
    assert!(
        docked.run_bars().is_none(),
        "nothing before the tab hands them over"
    );

    let candles = [bar(60_000), bar(120_000)];
    docked.set_chart_bars(Some(chart_bars(&candles)), &[]);

    let feed = docked.run_bars().unwrap().feed(180_000).unwrap();
    assert_eq!(feed.bars.len(), 2);
    assert_eq!(feed.label, "BTCUSDT · 1m");
    // The script runs with the inputs of its first instance on the chart, the one the panel's
    // errors and logs come from.
    let script = docked.open_script_id().unwrap().to_owned();
    let instances: Vec<PineInstance> = [(1, 5), (2, 9)]
        .into_iter()
        .map(|(id, length)| {
            let mut instance = PineInstance::new(id, Some(script.clone()), "S", "");
            instance.set_input_values(&std::collections::HashMap::from([(
                "Length".to_owned(),
                InputValue::Int(length),
            )]));
            instance
        })
        .collect();
    docked.set_chart_bars(Some(chart_bars(&candles)), &instances);
    let feed = docked.run_bars().unwrap().feed(180_000).unwrap();
    assert_eq!(feed.inputs.get("Length"), Some(&InputValue::Int(5)));

    docked.begin_bar_pick();
    docked.pick_bar(120_000);
    assert!(!docked.is_picking_bar());
    assert_eq!(docked.take_picked_bar(), Some(120_000));
}

#[test]
fn a_debugging_sessions_messages_are_read_in_the_panel() {
    let rig = Rig::new("debug-logs");
    let mut docked = rig.editor(1);
    docked.fill_empty_panel();
    let open = docked.open.as_mut().unwrap();
    open.editor.replace_source(
        "//@version=6\nindicator(\"L\")\nlog.info(\"bar {0}\", bar_index)\n",
        true,
    );
    docked.prefs.debug_open = true;
    docked.prefs.console_open = true;
    let candles = [bar(60_000), bar(120_000)];
    docked.set_chart_bars(Some(chart_bars(&candles)), &[]);

    let mut clicker = Clicker::new(vec2(600.0, 700.0));
    settle(&mut docked, &mut clicker);
    settle(&mut docked, &mut clicker);

    docked.debug_start(StartMode::Run, &clicker.context());
    let deadline = Instant::now() + Duration::from_secs(15);
    while docked.debug.logs.buffer().is_empty() {
        assert!(Instant::now() < deadline, "the script wrote nothing");
        std::thread::sleep(Duration::from_millis(5));
        settle(&mut docked, &mut clicker);
    }
    clicker.click_text("Logs", &mut |ui: &mut egui::Ui| {
        docked.dock_ui(ui, None, None);
    });
    assert_eq!(docked.console_tab(), Some(ConsoleTab::Logs));

    // "Scroll to bar" is for the chart beside the panel, once.
    let written = docked.debug.logs.buffer().iter().next().unwrap();
    let bar_time = written.bar_time_ms;
    docked.cmds.push(Cmd::LogScroll(bar_time));
    settle(&mut docked, &mut clicker);
    assert_eq!(docked.take_chart_scroll(), Some(bar_time));
    assert_eq!(docked.take_chart_scroll(), None);

    // So is the range of bars: picked there, marked there while the list is open.
    docked.apply_logs_action(LogsAction::PickRange);
    assert_eq!(docked.chart_pick(), Some(PickKind::LogsRange));
    docked.pick_range((60_000, 120_000));
    settle(&mut docked, &mut clicker);
    assert_eq!(docked.chart_pick(), None);
    assert_eq!(docked.logs_band(), Some((60_000, 120_000)));
    docked.prefs.console_open = false;
    assert_eq!(docked.logs_band(), None);
}
