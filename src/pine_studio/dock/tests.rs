use super::*;
use crate::model::ChartType;
use crate::pine_studio::ExitReason;
use crate::pine_studio::debug::StartMode;
use crate::pine_studio::library::prefs::DrawerTab;
use crate::pine_studio::run_bars::ChartBars;
use crate::store::Store;
use crate::ui::PickKind;
use crate::ui::pine::logs_view::LogsAction;
use crate::ui::render_tests::{Clicker, Screen};
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, Timeframe};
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

    fn store(&self) -> ScriptStore {
        ScriptStore::new(self.root.join("Scripts"), self.root.join("ScriptMetadata"))
    }

    fn docked(&self, id: u64) -> PineStudio {
        let mut studio = PineStudio::docked_with_store(
            id,
            self.shared.clone(),
            EditorThemeHost::default(),
            Some(self.store()),
        );
        studio.ensure_loaded();
        studio
    }

    fn tab(&self, id: u64) -> PineStudio {
        let mut studio = PineStudio::with_script_store(id, self.shared.clone(), Some(self.store()));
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
    screen.run(Vec::new(), |ui| actions.extend(studio.dock_ui(ui, None)));
    actions
}

fn type_into(studio: &mut PineStudio, text: &str) {
    studio.open.as_mut().unwrap().editor.source.push_str(text);
}

#[test]
fn the_docked_editor_keeps_the_pine_studios_layout_as_it_was() {
    let rig = Rig::new("prefs");
    let mut tab = rig.tab(1);
    let (first, second) = (tab.scripts[0].id.clone(), tab.scripts[1].id.clone());
    tab.open_script(&first);
    tab.save_prefs();
    let saved = LayoutPrefs::load(&rig.shared);

    let mut docked = rig.docked(2);
    assert_eq!(
        docked.open_script_id(),
        Some(first.as_str()),
        "starts where the tab was"
    );
    docked.open_script(&second);
    frame(&mut docked, &mut Screen::new(vec2(500.0, 700.0)));

    assert_eq!(LayoutPrefs::load(&rig.shared), saved);
    assert_eq!(rig.docked(3).open_script_id(), Some(second.as_str()));
}

#[test]
fn closing_a_chart_tab_asks_only_about_the_script_in_its_editor() {
    let rig = Rig::new("exit");
    let mut docked = rig.docked(1);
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
fn a_moved_script_keeps_its_unsaved_typing() {
    let rig = Rig::new("move");
    let mut docked = rig.docked(1);
    let id = docked.scripts[0].id.clone();
    docked.open_script(&id);
    type_into(&mut docked, "// typed beside the chart\n");

    let mut tab = rig.tab(2);
    let other = tab.scripts[1].id.clone();
    tab.open_script(&other);
    let ctx = egui::Context::default();
    tab.adopt_open(&ctx, docked.take_open().unwrap());

    let open = tab.open.as_ref().unwrap();
    assert_eq!(open.id, id);
    assert!(open.editor.is_dirty());
    assert!(open.editor.source.ends_with("// typed beside the chart\n"));
    assert!(docked.open.is_none());
}

#[test]
fn the_editor_itself_moves_even_when_the_tab_had_loaded_the_same_draft() {
    let rig = Rig::new("same-draft");
    let mut docked = rig.docked(1);
    let id = docked.scripts[0].id.clone();
    docked.open_script(&id);
    type_into(&mut docked, "// typed\n");
    let mut tab = rig.tab(2);
    tab.open_script(&id);
    let text = docked.open_text(&id).unwrap();
    tab.open
        .as_mut()
        .unwrap()
        .editor
        .replace_source(&text, false);
    docked
        .open
        .as_mut()
        .unwrap()
        .editor
        .set_notice("carried over");

    tab.adopt_open(&egui::Context::default(), docked.take_open().unwrap());

    assert_eq!(
        tab.open.as_ref().unwrap().editor.notice(),
        Some("carried over")
    );
}

#[test]
fn a_script_already_open_in_the_tab_takes_the_moved_text() {
    let rig = Rig::new("merge");
    let mut docked = rig.docked(1);
    let id = docked.scripts[0].id.clone();
    docked.open_script(&id);
    let mut tab = rig.tab(2);
    tab.open_script(&id);
    type_into(&mut docked, "// newer\n");

    tab.adopt_open(&egui::Context::default(), docked.take_open().unwrap());

    let open = tab.open.as_ref().unwrap();
    assert!(open.editor.source.ends_with("// newer\n"));
    assert!(open.editor.is_dirty());
}

#[test]
fn adding_to_the_chart_saves_the_typing_first() {
    let rig = Rig::new("add");
    let mut docked = rig.docked(1);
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
    let mut docked = rig.docked(1);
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
    let mut docked = rig.docked(1);
    docked.fill_empty_panel();
    let id = docked.open_script_id().unwrap().to_owned();
    assert_eq!(docked.script_named(&id).unwrap().name, "Untitled script");
    let scripts = docked.scripts.len();

    docked.take_open();
    docked.panel_closed();
    docked.fill_empty_panel();

    assert_eq!(docked.open_script_id(), Some(id.as_str()));
    assert_eq!(docked.scripts.len(), scripts);
}

#[test]
fn clicking_the_problems_chip_opens_the_list() {
    let rig = Rig::new("chip");
    let mut docked = rig.docked(1);
    let mut clicker = Clicker::new(vec2(600.0, 500.0));
    let mut body = |ui: &mut egui::Ui| {
        docked.dock_ui(ui, None);
    };
    clicker.frame(Vec::new(), &mut body);
    clicker.frame(Vec::new(), &mut body);
    clicker.click_text("No problems", &mut body);
    assert!(docked.prefs.drawer_open);
    assert_eq!(docked.prefs.drawer_tab, DrawerTab::Problems);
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

#[test]
fn the_debugger_and_the_profiler_run_over_the_charts_bars() {
    let rig = Rig::new("run-bars");
    let mut docked = rig.docked(1);
    docked.fill_empty_panel();
    docked.prefs.debug_open = true;
    assert!(docked.wants_chart_bars());
    assert!(
        docked.run_bars().is_none(),
        "nothing before the tab hands them over"
    );

    let candles = [bar(60_000), bar(120_000)];
    let bars = ChartBars {
        ticker: "BTCUSDT",
        source: DataSource::Binance,
        timeframe: Timeframe::MINUTE_1,
        chart_type: ChartType::Candles,
        session: SessionMode::Regular,
        candles: &candles,
        visible_range: None,
        theme: docked.preview.run_bars().theme,
    };
    docked.set_chart_bars(Some(bars), &[]);

    let feed = docked.run_bars().unwrap().feed(180_000).unwrap();
    assert_eq!(feed.bars.len(), 2);
    assert_eq!(feed.label, "BTCUSDT · 1m");
    docked.begin_bar_pick();
    docked.pick_bar(120_000);
    assert!(!docked.is_picking_bar());
    assert_eq!(docked.take_picked_bar(), Some(120_000));
}

#[test]
fn a_debugging_sessions_messages_are_read_in_the_panel() {
    let rig = Rig::new("debug-logs");
    let mut docked = rig.docked(1);
    docked.fill_empty_panel();
    let open = docked.open.as_mut().unwrap();
    open.editor.replace_source(
        "//@version=6\nindicator(\"L\")\nlog.info(\"bar {0}\", bar_index)\n",
        true,
    );
    docked.prefs.debug_open = true;
    let candles = [bar(60_000), bar(120_000)];
    let theme = docked.preview.run_bars().theme;
    let bars = ChartBars {
        ticker: "BTCUSDT",
        source: DataSource::Binance,
        timeframe: Timeframe::MINUTE_1,
        chart_type: ChartType::Candles,
        session: SessionMode::Regular,
        candles: &candles,
        visible_range: None,
        theme,
    };
    docked.set_chart_bars(Some(bars), &[]);

    let mut clicker = Clicker::new(vec2(600.0, 700.0));
    let body = |docked: &mut PineStudio, clicker: &mut Clicker| {
        clicker.frame(Vec::new(), &mut |ui: &mut egui::Ui| {
            docked.dock_ui(ui, None);
        });
    };
    body(&mut docked, &mut clicker);
    body(&mut docked, &mut clicker);
    assert!(clicker.rects_of("Logs").is_empty(), "no session, no logs");

    docked.debug_start(StartMode::Run, &clicker.context());
    let deadline = Instant::now() + Duration::from_secs(15);
    while docked.debug.logs.buffer().is_empty() {
        assert!(Instant::now() < deadline, "the script wrote nothing");
        std::thread::sleep(Duration::from_millis(5));
        body(&mut docked, &mut clicker);
    }
    clicker.click_text("Logs", &mut |ui: &mut egui::Ui| {
        docked.dock_ui(ui, None);
    });
    assert_eq!(docked.dock_drawer(), Some(DrawerTab::Logs));

    // "Scroll to bar" is for the chart beside the panel, once.
    let written = docked.debug.logs.buffer().iter().next().unwrap();
    let (sequence, bar_time) = (written.sequence, written.bar_time_ms);
    docked.apply_logs_action(LogsAction::ScrollToBar(sequence));
    assert_eq!(docked.take_chart_scroll(), Some(bar_time));
    assert_eq!(docked.take_chart_scroll(), None);

    // So is the range of bars: picked there, marked there while the list is open.
    docked.apply_logs_action(LogsAction::PickRange);
    assert_eq!(docked.chart_pick(), Some(PickKind::LogsRange));
    docked.pick_range((60_000, 120_000));
    body(&mut docked, &mut clicker);
    assert_eq!(docked.chart_pick(), None);
    assert_eq!(docked.logs_band(), Some((60_000, 120_000)));
    docked.prefs.drawer_open = false;
    assert_eq!(docked.logs_band(), None);
}
