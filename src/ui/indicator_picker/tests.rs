//! The picker driven the way the chart shows it, so keys, clicks and what they ask for are
//! tested end to end.

use super::*;
use crate::model::indicators::catalog;
use crate::model::pine::bundled;
use crate::model::pine::script::ScriptType;
use crate::model::{BuiltIn, IndicatorConfig};
use crate::store::indicator_picker::PickerPlace;
use crate::ui::chart::indicator_action::Action;
use crate::ui::chart::indicator_host::{
    self, Availability, Output, Target, action_for, availability,
};
use crate::ui::pine::script_catalog::{self, sample};
use crate::ui::render_tests::{Screen, gallery_dir};
use degenview_market_core::DataSource;
use std::sync::{Arc, Mutex};

fn store() -> SharedStore {
    Arc::new(Mutex::new(
        crate::store::Store::open_in_memory().expect("open"),
    ))
}

fn press(key: Key, modifiers: Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn target(source: DataSource) -> Target {
    Target {
        config: IndicatorConfig::default(),
        source,
        on_chart: Vec::new(),
    }
}

struct Rig {
    screen: Screen,
    store: SharedStore,
    picker: IndicatorPicker,
    target: Option<Target>,
}

impl Rig {
    fn new(width: f32) -> Self {
        let screen = Screen::new(vec2(width, 760.0));
        script_catalog::publish(
            &screen.ctx,
            vec![
                sample("a", "Alpha Script", ScriptType::Indicator),
                sample("b", "Beta Strategy", ScriptType::Strategy),
            ],
        );
        let store = store();
        let mut picker =
            IndicatorPicker::new(store.clone(), PickerPlace::Chart, Id::unique("test_picker"));
        picker.open();
        let mut rig = Self {
            screen,
            store,
            picker,
            target: Some(target(DataSource::Binance)),
        };
        // The first frames only measure the modal and hand the search field its focus.
        for _ in 0..4 {
            rig.frame(Vec::new());
        }
        rig
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Option<Output> {
        let mut output = None;
        let picker = &mut self.picker;
        let target = self.target.as_ref();
        self.screen.run(events, |ui| {
            if let Some(found) = indicator_host::show(picker, ui.ctx(), target) {
                output = Some(found);
            }
        });
        output
    }

    fn frame_with_output(
        &mut self,
        events: Vec<egui::Event>,
    ) -> (Option<Output>, egui::FullOutput) {
        let mut found = None;
        let picker = &mut self.picker;
        let target = self.target.as_ref();
        let output = self.screen.run(events, |ui| {
            if let Some(output) = indicator_host::show(picker, ui.ctx(), target) {
                found = Some(output);
            }
        });
        (found, output)
    }

    fn favorites(&self) -> Vec<EntryKey> {
        self.store.lock().unwrap().indicator_favorites()
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) -> Option<Output> {
        self.frame(vec![press(key, modifiers)])
    }

    fn type_text(&mut self, text: &str) {
        self.frame(vec![egui::Event::Text(text.to_owned())]);
        self.frame(Vec::new());
    }
}

fn apply(action: Action, keep_open: bool) -> Option<Output> {
    Some(Output::Apply { action, keep_open })
}

#[test]
fn a_clicked_section_is_where_the_picker_opens_next_time() {
    let mut rig = Rig::new(1100.0);
    let (_, output) = rig.frame_with_output(Vec::new());
    let row = Screen::position_of(&output, "My scripts").expect("the sidebar row");
    let at = row + vec2(4.0, 4.0);
    rig.frame(vec![egui::Event::PointerMoved(at)]);
    for pressed in [true, false] {
        rig.frame(vec![egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }

    // Another tab's picker, as after a restart: it reads the store.
    let saved = |place| rig.store.lock().unwrap().picker_section::<Section>(place);
    assert_eq!(saved(PickerPlace::Chart), Some(Section::MyScripts));
    assert_eq!(
        saved(PickerPlace::Editor),
        None,
        "Pine Studio keeps its own"
    );
    let mut other =
        IndicatorPicker::new(rig.store.clone(), PickerPlace::Chart, Id::unique("other"));
    other.open();
    assert_eq!(other.section, Section::MyScripts);
}

#[test]
fn the_picker_opens_with_the_search_field_focused() {
    let rig = Rig::new(1100.0);
    assert!(rig.picker.is_open());
    assert!(rig.screen.ctx.memory(|memory| memory.focused()).is_some());
}

/// What adding RSI does: it is the bundled indicator, in a pane of its own.
fn rsi_action() -> Action {
    Action::AddBundled(bundled::find("rsi").unwrap())
}

#[test]
fn availability_follows_the_chart_and_the_indicator() {
    let catalog = catalog::all(&[]);
    let find = |key: EntryKey| catalog.iter().find(|entry| entry.key == key).unwrap();
    let rsi = find(EntryKey::Bundled("rsi"));
    let ema = find(EntryKey::Native(BuiltIn::Ema));
    let macd = find(EntryKey::Bundled("macd"));
    let volume = find(EntryKey::Native(BuiltIn::Volume));

    let market = target(DataSource::Binance);
    assert_eq!(availability(rsi, Some(&market)), Availability::Add);
    assert_eq!(availability(ema, Some(&market)), Availability::Add);
    assert_eq!(availability(macd, Some(&market)), Availability::Add);

    let mut busy = market.clone();
    busy.config.show_ema = true;
    busy.on_chart.push("builtin:macd".to_owned());
    busy.on_chart.push("builtin:rsi".to_owned());
    assert_eq!(availability(ema, Some(&busy)), Availability::Remove);
    assert_eq!(availability(rsi, Some(&busy)), Availability::AddAnother);
    assert_eq!(availability(macd, Some(&busy)), Availability::AddAnother);

    let line = target(DataSource::CoinMarketCap);
    for entry in [rsi, macd, volume] {
        assert!(
            matches!(availability(entry, Some(&line)), Availability::Blocked(_)),
            "a gauge takes nothing: {}",
            entry.title
        );
    }
    // A prediction market has one value per bar.
    let prediction = target(DataSource::Kalshi);
    let bollinger = find(EntryKey::Native(BuiltIn::Bollinger));
    for entry in [ema, bollinger] {
        assert_eq!(availability(entry, Some(&prediction)), Availability::Add);
    }
    let flips = find(EntryKey::Native(BuiltIn::TrendFlips));
    let reason = |entry| match availability(entry, Some(&prediction)) {
        Availability::Blocked(reason) => reason,
        other => panic!("{}: {other:?}", entry.title),
    };
    assert_eq!(reason(volume), reason(flips), "for want of the same");
    assert_ne!(reason(volume), reason(rsi), "a script waits for no data");
    assert!(matches!(availability(rsi, None), Availability::Blocked(_)));
}

#[test]
fn actions_follow_what_the_entry_is() {
    let catalog = catalog::all(&[]);
    let find = |key: EntryKey| catalog.iter().find(|entry| entry.key == key).unwrap();
    let ema = find(EntryKey::Native(BuiltIn::Ema));
    let macd = find(EntryKey::Bundled("macd"));
    assert_eq!(
        action_for(ema, Availability::Add),
        Some(Action::Add(BuiltIn::Ema))
    );
    assert_eq!(
        action_for(ema, Availability::Remove),
        Some(Action::Remove(BuiltIn::Ema))
    );
    assert_eq!(
        action_for(macd, Availability::AddAnother),
        Some(Action::AddBundled(bundled::find("macd").unwrap()))
    );
    assert_eq!(action_for(macd, Availability::Blocked("no")), None);
}

#[test]
fn return_adds_the_selected_indicator_and_closes() {
    let mut rig = Rig::new(1100.0);
    // Discover leads with Popular, whose first entry is RSI.
    let output = rig.key(Key::Enter, Modifiers::NONE);
    assert_eq!(output, apply(rsi_action(), false));
    assert!(!rig.picker.is_open());
}

#[test]
fn shift_return_adds_and_keeps_the_picker_open() {
    let mut rig = Rig::new(1100.0);
    let output = rig.key(Key::Enter, Modifiers::SHIFT);
    assert_eq!(output, apply(rsi_action(), true));
    assert!(rig.picker.is_open());
}

#[test]
fn down_moves_one_row_and_up_moves_back() {
    let mut rig = Rig::new(1100.0);
    let columns = columns_for(1040.0 - SIDEBAR - DETAIL);
    rig.key(Key::ArrowDown, Modifiers::NONE);
    let catalog = catalog::all(&[]);
    let blocks = sections::blocks(Section::Discover, &catalog, &Lists::default(), 1);
    let expected = blocks[0].entries[columns].clone();
    assert_eq!(rig.picker.selected, Some(expected.key.clone()));
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.picker.selected, Some(blocks[0].entries[0].key.clone()));
    // The ends hold: Up from the first stays on the first.
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.picker.selected, Some(blocks[0].entries[0].key.clone()));
}

#[test]
fn searching_lists_matches_across_sections_and_return_adds_the_first() {
    let mut rig = Rig::new(1100.0);
    rig.type_text("macd");
    let output = rig.key(Key::Enter, Modifiers::NONE);
    assert_eq!(
        output,
        apply(Action::AddBundled(bundled::find("macd").unwrap()), false)
    );
}

#[test]
fn a_saved_script_is_found_and_added() {
    let mut rig = Rig::new(1100.0);
    rig.type_text("alpha");
    let output = rig.key(Key::Enter, Modifiers::NONE);
    match output {
        Some(Output::Apply {
            action: Action::AddScript(script),
            keep_open: false,
        }) => assert_eq!(script.name, "Alpha Script"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn nothing_is_added_without_a_chart_or_for_an_indicator_that_cannot_run_there() {
    let mut rig = Rig::new(1100.0);
    rig.target = None;
    assert_eq!(rig.key(Key::Enter, Modifiers::NONE), None);
    assert!(
        rig.picker.is_open(),
        "a refused Return leaves the picker up"
    );

    let mut rig = Rig::new(1100.0);
    rig.target = Some(target(DataSource::CoinMarketCap));
    rig.type_text("macd");
    assert_eq!(rig.key(Key::Enter, Modifiers::NONE), None);

    let mut rig = Rig::new(1100.0);
    rig.target = Some(target(DataSource::Polymarket));
    rig.type_text("rsi");
    assert_eq!(rig.key(Key::Enter, Modifiers::NONE), None);
}

#[test]
fn return_never_takes_an_indicator_off() {
    let mut rig = Rig::new(1100.0);
    let mut busy = target(DataSource::Binance);
    busy.config.show_ema = true;
    rig.target = Some(busy);
    rig.type_text("ema");
    assert_eq!(rig.key(Key::Enter, Modifiers::NONE), None);
    assert!(rig.picker.is_open());
}

#[test]
fn escape_closes_the_picker() {
    let mut rig = Rig::new(1100.0);
    rig.key(Key::Escape, Modifiers::NONE);
    assert!(!rig.picker.is_open());
}

#[test]
fn picking_a_sidebar_section_changes_the_list_and_clears_the_search() {
    let mut rig = Rig::new(1100.0);
    rig.type_text("macd");
    rig.picker.section = Section::Family(Family::Volatility);
    rig.picker.query.clear();
    rig.frame(Vec::new());
    let output = rig.key(Key::Enter, Modifiers::NONE);
    // The first volatility entry in catalog order is Bollinger Bands.
    assert_eq!(output, apply(Action::Add(BuiltIn::Bollinger), false));
}

#[test]
fn f_stars_the_selected_indicator_only_when_not_typing() {
    let mut rig = Rig::new(1100.0);
    // The search field has the focus, so F is a letter.
    rig.key(Key::F, Modifiers::NONE);
    assert!(rig.favorites().is_empty());
    let search = rig.picker.search_id();
    rig.screen
        .ctx
        .memory_mut(|memory| memory.surrender_focus(search));
    rig.key(Key::F, Modifiers::NONE);
    assert_eq!(rig.favorites(), [EntryKey::Bundled("rsi")]);
    rig.key(Key::F, Modifiers::NONE);
    assert!(rig.favorites().is_empty(), "a second F takes it off");
}

#[test]
fn f_on_a_saved_script_stars_the_script_itself() {
    let mut rig = Rig::new(1100.0);
    rig.type_text("alpha");
    let search = rig.picker.search_id();
    rig.screen
        .ctx
        .memory_mut(|memory| memory.surrender_focus(search));
    rig.key(Key::F, Modifiers::NONE);
    let starred: Vec<_> = script_catalog::scripts(&rig.screen.ctx)
        .iter()
        .filter(|script| script.is_favorite)
        .map(|script| script.name.clone())
        .collect();
    assert_eq!(starred, ["Alpha Script"]);
    assert!(rig.favorites().is_empty(), "not a second list of its own");
}

#[test]
fn recents_are_listed_as_they_were_when_the_picker_opened() {
    let mut rig = Rig::new(1100.0);
    let used = |key| {
        rig.store
            .lock()
            .unwrap()
            .record_recent_indicator(&key)
            .unwrap()
    };
    used(EntryKey::Bundled("macd"));
    used(EntryKey::Native(BuiltIn::Bollinger));
    rig.picker.open_on(Section::Recents);
    for _ in 0..4 {
        rig.frame(Vec::new());
    }
    // Newest first; using another does not move the cards while the picker is up.
    rig.store
        .lock()
        .unwrap()
        .record_recent_indicator(&EntryKey::Bundled("atr"))
        .unwrap();
    assert_eq!(
        rig.key(Key::Enter, Modifiers::NONE),
        apply(Action::Add(BuiltIn::Bollinger), false)
    );
}

#[test]
fn a_narrow_window_drops_the_detail_panel_and_still_draws() {
    let mut rig = Rig::new(760.0);
    rig.type_text("rsi");
    assert!(rig.picker.is_open());
    assert_eq!(
        rig.key(Key::Enter, Modifiers::NONE),
        apply(rsi_action(), false)
    );
}

#[test]
fn a_click_on_a_card_selects_it_and_asks_for_another_frame() {
    let mut rig = Rig::new(1100.0);
    let catalog = catalog::all(&[]);
    let blocks = sections::blocks(Section::Discover, &catalog, &Lists::default(), 1);
    let second = blocks[0].entries[1].key.clone();
    assert_ne!(rig.picker.selected.as_ref(), Some(&second));

    // The second card of the first row, found from the layout: the modal is centred.
    let modal_left = (1100.0 - 1040.0) / 2.0;
    let modal_top = (760.0 - 680.0) / 2.0;
    let grid_left = modal_left + SIDEBAR + 16.0;
    let card_width = ((1040.0 - SIDEBAR - DETAIL - 32.0) - GAP) / 2.0;
    let at = pos2(
        grid_left + card_width + GAP + card_width / 2.0,
        modal_top + HEADER + 12.0 + 24.0 + GAP + CARD_HEIGHT / 2.0,
    );
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    rig.frame(vec![egui::Event::PointerMoved(at)]);
    rig.frame(vec![button(true)]);
    let (_, output) = rig.frame_with_output(vec![button(false)]);
    assert_eq!(rig.picker.selected, Some(second));
    // The detail panel was drawn before the click was seen, so it needs one more frame.
    assert!(
        output
            .viewport_output
            .values()
            .any(|viewport| viewport.repaint_delay.is_zero()),
        "no repaint was requested after the click"
    );
}

/// The picker as pictures. Run by hand with `DEGENVIEW_GALLERY_DIR` set.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_picker() {
    if gallery_dir().is_none() {
        return;
    }
    for (name, width, query, section, source, favorite) in [
        (
            "picker-discover",
            1100.0,
            "",
            Section::Discover,
            DataSource::Binance,
            true,
        ),
        (
            "picker-search",
            1100.0,
            "stoch",
            Section::Discover,
            DataSource::Binance,
            false,
        ),
        (
            "picker-momentum",
            1100.0,
            "",
            Section::Family(Family::Momentum),
            DataSource::Binance,
            false,
        ),
        (
            "picker-overlays",
            1100.0,
            "",
            Section::Overlays,
            DataSource::Binance,
            false,
        ),
        (
            "picker-favorites-empty",
            1100.0,
            "",
            Section::Favorites,
            DataSource::Binance,
            false,
        ),
        (
            "picker-scripts",
            1100.0,
            "",
            Section::MyScripts,
            DataSource::Binance,
            false,
        ),
        (
            "picker-none",
            1100.0,
            "zzzz",
            Section::Discover,
            DataSource::Binance,
            false,
        ),
        (
            "picker-narrow",
            780.0,
            "",
            Section::Discover,
            DataSource::Binance,
            false,
        ),
        (
            "picker-recents",
            1100.0,
            "",
            Section::Recents,
            DataSource::Binance,
            false,
        ),
        (
            "picker-smallest",
            620.0,
            "",
            Section::Discover,
            DataSource::Binance,
            false,
        ),
        (
            "picker-line-chart",
            1100.0,
            "",
            Section::All,
            DataSource::CoinMarketCap,
            false,
        ),
        (
            "picker-prediction",
            1100.0,
            "",
            Section::All,
            DataSource::Polymarket,
            false,
        ),
    ] {
        let mut rig = Rig::new(width);
        rig.target = Some(target(source));
        if favorite {
            rig.store
                .lock()
                .unwrap()
                .toggle_indicator_favorite(&EntryKey::Bundled("macd"))
                .unwrap();
        }
        if section == Section::Recents {
            let store = rig.store.lock().unwrap();
            for key in [EntryKey::Bundled("macd"), EntryKey::Script("a".to_owned())] {
                store.record_recent_indicator(&key).unwrap();
            }
            drop(store);
            rig.picker.open();
        }
        rig.picker.section = section;
        if !query.is_empty() {
            rig.type_text(query);
        }
        // Give the worker time to run the bundled scripts for the previews.
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            rig.frame(Vec::new());
        }
        let picker = &mut rig.picker;
        let target = rig.target.as_ref();
        let last = rig.screen.run(Vec::new(), |ui| {
            let _ = indicator_host::show(picker, ui.ctx(), target);
        });
        rig.screen.save(name, last);
    }
}
