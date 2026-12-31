use super::content::insertion_index;
use super::header::list_selector;
use super::menus::{MENU_WIDTH, SUBMENU_WIDTH};
use super::modals::import_window;
use super::*;
use crate::model::watchlist::layout::Flags;
use crate::model::watchlist::quote::WatchlistQuote;
use crate::model::watchlist::{EntryId, Watchlist, WatchlistInstrument};
use crate::service::image::icon;
use crate::ui::kit;
use degenview_market_core::market::trend::DayVolume;
use degenview_market_core::{DataSource, InstrumentId};
use eframe::egui::{self, Id, Pos2, Rect};

/// What each menu's rows need, measured with the real font: the constants above must not be
/// narrower (a label would be cut) or more than a few points wider (blank space).
#[test]
fn menu_widths_fit_their_rows() {
    let ctx = egui::Context::default();
    crate::ui::theme::install_offscreen(&ctx);
    let rows = |labels: &[&'static str]| -> Vec<(&'static str, Option<&'static str>)> {
        labels.iter().map(|label| (*label, None)).collect()
    };
    let mut measured = Vec::new();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        measured.push(kit::menu_width_for_rows(
            ui,
            &rows(&[
                "Add Section\u{2026}",
                "Sort By",
                "Columns",
                "Symbol Display",
                "Filter by Flag",
                "Show Details",
                "Import Symbols\u{2026}",
                "Export to File\u{2026}",
                "Copy as Text",
                "Open in Focused Chart",
                "Add as New Chart",
                "Open in New Tab",
                "Move to Section",
                "Set Flag",
                "Add to Watchlist",
                "Create Price Alert\u{2026}",
                "Copy Symbol",
                "Copy Qualified Symbol",
                "Remove from Watchlist",
            ]),
            0.0,
        ));
        measured.push(kit::menu_width_for_rows(
            ui,
            &rows(&[
                "Collapse Section",
                "Rename Section\u{2026}",
                "Add Section\u{2026}",
                "Delete Section",
                "Show Symbol Subtitle",
                "Show 1M Chart",
                "Descending",
                "Clear Flag",
                "New Watchlist\u{2026}",
            ]),
            0.0,
        ));
    });
    output.textures_delta.clear();
    eprintln!("measured menu widths: {measured:?}");
    for (name, have, need) in [
        ("options and row menus", MENU_WIDTH, measured[0]),
        ("submenus", SUBMENU_WIDTH, measured[1]),
    ] {
        assert!(have >= need - 1.0, "{name}: {have} is narrower than {need}");
        assert!(
            have <= need + 12.0,
            "{name}: {have} is more than 12 pt wider than the {need} the rows need"
        );
    }
}

/// The sheet's height once it has settled, with `text` pasted in, and where its Import button
/// ended up relative to the sheet.
fn import_sheet_height(text: String) -> f32 {
    let ctx = egui::Context::default();
    crate::ui::theme::install_offscreen(&ctx);
    let lists = lists();
    let mut state = WatchlistSidebarState {
        import_text: Some(text),
        ..Default::default()
    };
    let flags = Flags::default();
    let quote = |_: &InstrumentId| None;
    let input = WatchlistSidebarInput {
        volume: &|_| None,
        fundamentals: &|_| None,
        today: crate::model::chart::events::new_york(0).0,
        lists: &lists,
        flags: &flags,
        quote: &quote,
        trends: &HashMap::new(),
        focused_market: None,
        load_failed: false,
        error: None,
        import_report: None,
        arrows_nudge_a_drawing: false,
    };
    let mut actions = Vec::new();
    for _ in 0..8 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(900.0, 700.0),
                )),
                ..Default::default()
            },
            |ui| import_window(ui.ctx(), &mut state, &input, Some(&lists[0]), &mut actions),
        );
        output.textures_delta.clear();
    }
    ctx.memory(|memory| {
        memory
            .area_rect(Id::unique("watchlist-import"))
            .map_or(0.0, |rect| rect.height())
    })
}

#[test]
fn a_long_pasted_list_does_not_push_the_buttons_out_of_the_import_sheet() {
    let empty = import_sheet_height(String::new());
    assert!(empty > 200.0, "the sheet laid out: {empty}");
    let long: String = (0..4000)
        .map(|n| format!("BINANCE:COIN{n}USDT.P\n"))
        .collect();
    let pasted = import_sheet_height(long);
    assert!(
        (pasted - empty).abs() < 0.5,
        "the sheet is {pasted} high with a long list and {empty} with none: the Import and \
         Cancel buttons leave the sheet"
    );
}

#[test]
fn the_import_box_takes_a_click_below_its_text_and_typing() {
    let ctx = egui::Context::default();
    crate::ui::theme::install_offscreen(&ctx);
    let lists = lists();
    let mut state = WatchlistSidebarState {
        import_text: Some("BINANCE:BTCUSDT\n".into()),
        ..Default::default()
    };
    let flags = Flags::default();
    let quote = |_: &InstrumentId| None;
    let input = WatchlistSidebarInput {
        volume: &|_| None,
        fundamentals: &|_| None,
        today: crate::model::chart::events::new_york(0).0,
        lists: &lists,
        flags: &flags,
        quote: &quote,
        trends: &HashMap::new(),
        focused_market: None,
        load_failed: false,
        error: None,
        import_report: None,
        arrows_nudge_a_drawing: false,
    };
    let mut actions = Vec::new();
    let mut frame = |state: &mut WatchlistSidebarState, events: Vec<egui::Event>| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(900.0, 700.0),
                )),
                events,
                ..Default::default()
            },
            |ui| import_window(ui.ctx(), state, &input, Some(&lists[0]), &mut actions),
        );
        output.textures_delta.clear();
    };
    for _ in 0..4 {
        frame(&mut state, Vec::new());
    }
    let sheet = ctx
        .memory(|memory| memory.area_rect(Id::unique("watchlist-import")))
        .unwrap();
    // Well under the one line of text, inside the 155 pt box (it spans about 140 to 280).
    let at = Pos2::new(sheet.center().x, sheet.top() + 250.0);
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut state, vec![egui::Event::PointerMoved(at)]);
    frame(&mut state, vec![button(true)]);
    frame(&mut state, vec![button(false)]);
    frame(
        &mut state,
        vec![egui::Event::Text("COINBASE:ETH-USD".into())],
    );
    frame(&mut state, Vec::new());
    let text = state.import_text.as_deref().unwrap_or_default();
    assert!(
        text.contains("COINBASE:ETH-USD"),
        "a click in the box, below its text, focuses it for typing; the box holds {text:?}"
    );
}

fn lists() -> Vec<Watchlist> {
    let mut favorites = Watchlist::new("Favorites");
    favorites.is_favorites = true;
    vec![Watchlist::new("Crypto"), favorites]
}

fn item(symbol: &str) -> WatchlistInstrument {
    WatchlistInstrument::new(
        InstrumentId::new(DataSource::Binance, symbol),
        symbol,
        symbol,
    )
}

#[test]
fn the_window_shows_its_pick_else_favorites_else_the_first() {
    let lists = lists();
    let mut state = WatchlistSidebarState::default();
    assert_eq!(state.shown_list(&lists).unwrap().name, "Favorites");
    state.select_list(lists[0].id);
    assert_eq!(state.shown_list(&lists).unwrap().name, "Crypto");
    state.select_list(999);
    assert_eq!(state.shown_list(&lists).unwrap().name, "Favorites");
    assert!(state.shown_list(&[]).is_none());
    let only_one = vec![Watchlist::new("Solo")];
    assert_eq!(state.shown_list(&only_one).unwrap().name, "Solo");
}

#[test]
fn a_picked_list_that_is_away_for_a_while_is_shown_again() {
    let lists = lists();
    let without_pick = &lists[1..];
    let mut state = WatchlistSidebarState::default();
    state.restore_selected_list(Some(lists[0].id));
    let ctx = egui::Context::default();
    crate::ui::theme::install_offscreen(&ctx);
    let flags = Flags::default();
    // Unreadable, deleted elsewhere or not yet synced: drawing must not take the fallback
    // for the person's pick.
    for load_failed in [true, false] {
        let input = WatchlistSidebarInput {
            volume: &|_| None,
            fundamentals: &|_| None,
            today: crate::model::chart::events::new_york(0).0,
            lists: without_pick,
            flags: &flags,
            quote: &|_| None,
            trends: &HashMap::new(),
            focused_market: None,
            load_failed,
            error: None,
            import_report: None,
            arrows_nudge_a_drawing: false,
        };
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            show(ui, &mut state, &input);
        });
        output.textures_delta.clear();
        assert_eq!(state.selected_list_id(), Some(lists[0].id));
    }
    assert_eq!(state.shown_list(&lists).unwrap().id, lists[0].id);
}

#[test]
fn highlight_follows_the_focused_chart_and_only_resyncs_on_change() {
    let mut list = Watchlist::new("L");
    let btc = item("BTCUSDT");
    let eth = item("ETHUSDT");
    let (btc_id, eth_id) = (btc.id, eth.id);
    list.add(btc, None).unwrap();
    list.add(eth, None).unwrap();

    let mut state = WatchlistSidebarState::default();
    let focused = InstrumentId::new(DataSource::Binance, "ethusdt");
    state.sync_selection(&list, Some(&focused));
    assert_eq!(state.selected_entry, Some(eth_id));

    // A click selects BTC; with the same focus the next frame must not undo it.
    state.selected_entry = Some(btc_id);
    state.sync_selection(&list, Some(&focused));
    assert_eq!(state.selected_entry, Some(btc_id));

    // Focus moves to a market not in the list: nothing is highlighted.
    let elsewhere = InstrumentId::new(DataSource::Coinbase, "BTC-USD");
    state.sync_selection(&list, Some(&elsewhere));
    assert_eq!(state.selected_entry, None);
    state.sync_selection(&list, None);
    assert_eq!(state.selected_entry, None);
}

#[test]
fn insertion_follows_row_middles() {
    let rect = |top: f32| Rect::from_min_size(Pos2::new(0.0, top), egui::Vec2::new(100.0, 40.0));
    let rects = [rect(0.0), rect(40.0), rect(80.0)];
    assert_eq!(insertion_index(&rects, -10.0), 0);
    assert_eq!(insertion_index(&rects, 19.0), 0);
    assert_eq!(insertion_index(&rects, 21.0), 1);
    assert_eq!(insertion_index(&rects, 95.0), 2);
    assert_eq!(insertion_index(&rects, 105.0), 3);
    assert_eq!(insertion_index(&[], 5.0), 0);
}

#[test]
fn prompts_describe_themselves() {
    assert_eq!(PromptKind::NewList.confirm(), "Create");
    assert_eq!(PromptKind::RenameList(1).confirm(), "Rename");
    assert_eq!(PromptKind::CopyList(1).title(), "Make a Copy");
    assert_eq!(
        PromptKind::RenameSection {
            list: 1,
            section: 2
        }
        .message(),
        "Enter a new name."
    );
}

#[test]
fn new_list_prompt_can_carry_a_market() {
    let mut state = WatchlistSidebarState::default();
    state.prompt_new_list_with(item("SOLUSDT"));
    assert!(matches!(state.prompt, Some(PromptKind::NewListWith(_))));
    assert_eq!(
        state.prompt.as_ref().unwrap().message(),
        "Name the new watchlist. SOLUSDT will be added to it."
    );
    assert!(state.prompt_text.is_empty());
}

/// The header's list selector, driven by pointer events.
struct SelectorRig {
    ctx: egui::Context,
    state: WatchlistSidebarState,
    lists: Vec<Watchlist>,
    time: f64,
}

impl SelectorRig {
    const RECT: Rect = Rect::from_min_max(Pos2::new(8.0, 8.0), Pos2::new(160.0, 34.0));

    fn new(lists: Vec<Watchlist>) -> Self {
        Self {
            ctx: egui::Context::default(),
            state: WatchlistSidebarState::default(),
            lists,
            time: 0.0,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(600.0, 600.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let flags = Flags::default();
        let quote = |_: &InstrumentId| None;
        let input = WatchlistSidebarInput {
            volume: &|_| None,
            fundamentals: &|_| None,
            today: crate::model::chart::events::new_york(0).0,
            lists: &self.lists,
            flags: &flags,
            quote: &quote,
            trends: &HashMap::new(),
            focused_market: None,
            load_failed: false,
            error: None,
            import_report: None,
            arrows_nudge_a_drawing: false,
        };
        let state = &mut self.state;
        let mut output = self.ctx.run_ui(raw, |ui| {
            let list = state.shown_list(input.lists);
            list_selector(ui, state, &input, list, Self::RECT);
        });
        output.textures_delta.clear();
    }

    fn click(&mut self, at: Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        for _ in 0..3 {
            self.frame(Vec::new());
        }
    }

    fn open(&self) -> bool {
        egui::Popup::is_any_open(&self.ctx)
    }

    fn open_menu(&mut self) {
        self.frame(Vec::new());
        self.click(Self::RECT.left_center() + egui::vec2(10.0, 0.0));
        assert!(self.open(), "the selector opens its menu");
    }

    /// A point in row `index` of the list rows: under the selector, the frame's margin and
    /// the heading.
    fn list_row(&self, index: usize) -> Pos2 {
        Pos2::new(
            40.0,
            Self::RECT.center().y + 14.0 + 6.0 + 24.0 + 12.0 + 24.0 * index as f32,
        )
    }
}

#[test]
fn the_list_menu_opens_from_the_title_and_a_click_picks_a_list() {
    let mut rig = SelectorRig::new(lists());
    let crypto = rig.lists[0].id;
    assert_ne!(rig.state.shown_list(&rig.lists).map(|l| l.id), Some(crypto));
    rig.open_menu();
    rig.click(rig.list_row(0));
    assert_eq!(rig.state.selected_list_id(), Some(crypto));
    assert!(!rig.open(), "picking a list closes the menu");
}

#[test]
fn clicking_outside_the_list_menu_closes_it_and_changes_nothing() {
    let mut rig = SelectorRig::new(lists());
    let before = rig.state.shown_list(&rig.lists).map(|l| l.id);
    rig.open_menu();
    rig.click(Pos2::new(560.0, 560.0));
    assert!(!rig.open());
    assert_eq!(rig.state.shown_list(&rig.lists).map(|l| l.id), before);
}

#[test]
fn the_list_menu_asks_for_a_name_before_creating_a_list() {
    let mut rig = SelectorRig::new(lists());
    rig.open_menu();
    // Two lists, then the separator: the create row is the first row below them.
    let create = rig.list_row(2) + egui::vec2(0.0, 9.0);
    rig.click(create);
    assert!(matches!(rig.state.prompt, Some(PromptKind::NewList)));
}

/// The whole sidebar for one frame, with `events`; returns what it asked for.
fn show_frame(
    ctx: &egui::Context,
    state: &mut WatchlistSidebarState,
    lists: &[Watchlist],
    events: Vec<egui::Event>,
) -> Vec<WatchlistAction> {
    show_frame_following(ctx, state, lists, None, events)
}

/// One frame of the sidebar while the focused chart shows `focused_market`.
fn show_frame_following(
    ctx: &egui::Context,
    state: &mut WatchlistSidebarState,
    lists: &[Watchlist],
    focused_market: Option<&InstrumentId>,
    events: Vec<egui::Event>,
) -> Vec<WatchlistAction> {
    let flags = Flags::default();
    let quote = |_: &InstrumentId| None;
    let input = WatchlistSidebarInput {
        volume: &|_| None,
        fundamentals: &|_| None,
        today: crate::model::chart::events::new_york(0).0,
        lists,
        flags: &flags,
        quote: &quote,
        trends: &HashMap::new(),
        focused_market,
        load_failed: false,
        error: None,
        import_report: None,
        arrows_nudge_a_drawing: false,
    };
    let mut actions = Vec::new();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(320.0, 600.0))),
            events,
            ..Default::default()
        },
        |ui| actions = show(ui, state, &input),
    );
    output.textures_delta.clear();
    actions
}

/// A sidebar that has drawn once on `list` (the first frame resets the highlight to the
/// focused chart's row), then has `selected` highlighted.
fn primed(ctx: &egui::Context, lists: &[Watchlist], selected: EntryId) -> WatchlistSidebarState {
    let mut state = WatchlistSidebarState::default();
    state.select_list(lists[0].id);
    show_frame(ctx, &mut state, lists, Vec::new());
    state.select_entry(selected);
    state
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]
}

/// BTC and ETH at the root, then a section holding SOL.
fn sample_list() -> (Watchlist, [EntryId; 3], EntryId) {
    let mut list = Watchlist::new("Majors");
    let (btc, eth, sol) = (item("BTCUSDT"), item("ETHUSDT"), item("SOLUSDT"));
    let ids = [btc.id, eth.id, sol.id];
    list.add(btc, None).unwrap();
    list.add(eth, None).unwrap();
    let section = list.add_section("Alts", None).unwrap().id;
    list.add(sol, Some(section)).unwrap();
    (list, ids, section)
}

#[test]
fn only_drawn_market_rows_ask_for_quotes() {
    use crate::model::portfolio::card::{CardKind, PortfolioCard};
    let (mut shown, _, section) = sample_list();
    shown
        .add(
            WatchlistInstrument::for_card(PortfolioCard::new(CardKind::TopPerformers, None), "All"),
            None,
        )
        .unwrap();
    let mut other = Watchlist::new("Library");
    for symbol in ["LTCUSDT", "XRPUSDT", "DOGEUSDT"] {
        other.add(item(symbol), None).unwrap();
    }
    let lists = vec![shown, other];
    let ctx = egui::Context::default();
    let mut state = WatchlistSidebarState::default();
    state.select_list(lists[0].id);
    let demanded = |state: &WatchlistSidebarState| -> Vec<String> {
        state
            .quote_demand()
            .iter()
            .map(|id| id.symbol.clone())
            .collect()
    };

    show_frame(&ctx, &mut state, &lists, Vec::new());
    // The other list and the card do not ask; the open section's SOL does.
    assert_eq!(demanded(&state), ["BTCUSDT", "ETHUSDT", "SOLUSDT"]);

    let mut collapsed = lists.clone();
    collapsed[0].set_section_collapsed(section, true).unwrap();
    show_frame(&ctx, &mut state, &collapsed, Vec::new());
    assert_eq!(demanded(&state), ["BTCUSDT", "ETHUSDT"]);

    state.filter.text = "eth".to_owned();
    show_frame(&ctx, &mut state, &collapsed, Vec::new());
    assert_eq!(demanded(&state), ["ETHUSDT"]);

    state.filter.text = "nothing".to_owned();
    show_frame(&ctx, &mut state, &collapsed, Vec::new());
    assert!(demanded(&state).is_empty());
}

/// The row lit because the focused chart shows its market was not picked in the list: Delete
/// pressed over the chart (to remove a drawing) must not drop the symbol from the list.
#[test]
fn keys_never_reach_a_row_that_only_follows_the_chart() {
    let (list, [btc, ..], _) = sample_list();
    let lists = vec![list.clone()];
    let focused = list.instruments().next().unwrap().instrument.clone();
    for pressed in [egui::Key::Delete, egui::Key::Backspace, egui::Key::Enter] {
        let ctx = egui::Context::default();
        let mut state = WatchlistSidebarState::default();
        state.select_list(lists[0].id);
        show_frame_following(&ctx, &mut state, &lists, Some(&focused), Vec::new());
        assert_eq!(state.selected_entry, Some(btc));
        let actions = show_frame_following(&ctx, &mut state, &lists, Some(&focused), key(pressed));
        assert!(
            !actions.iter().any(|action| matches!(
                action,
                WatchlistAction::Open(_) | WatchlistAction::RemoveEntry { .. }
            )),
            "{pressed:?} acted on a row that only follows the chart"
        );
    }
}

/// A row the person picked loses the keys once the chart takes another market, or a press lands
/// outside the sidebar.
#[test]
fn a_picked_row_gives_the_keys_back() {
    let (list, [btc, ..], _) = sample_list();
    let lists = vec![list.clone()];
    let elsewhere = list.instruments().nth(1).unwrap().instrument.clone();
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    show_frame_following(&ctx, &mut state, &lists, Some(&elsewhere), Vec::new());
    assert_ne!(state.selected_entry, Some(btc));
    let actions = show_frame_following(
        &ctx,
        &mut state,
        &lists,
        Some(&elsewhere),
        key(egui::Key::Delete),
    );
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, WatchlistAction::RemoveEntry { .. }))
    );

    let mut state = primed(&ctx, &lists, btc);
    let press = |pos| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    // The sidebar frame is 320 wide: a press at x = 500 is on the chart.
    show_frame(&ctx, &mut state, &lists, press(Pos2::new(500.0, 300.0)));
    let actions = show_frame(&ctx, &mut state, &lists, key(egui::Key::Delete));
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, WatchlistAction::RemoveEntry { .. }))
    );
}

#[test]
fn keys_never_reach_a_row_a_filter_hides() {
    let (list, [btc, eth, _], _) = sample_list();
    let lists = vec![list.clone()];
    for hidden_key in [egui::Key::Delete, egui::Key::Backspace, egui::Key::Enter] {
        let ctx = egui::Context::default();
        let mut state = primed(&ctx, &lists, btc);
        state.filter.text = "eth".to_owned();
        let actions = show_frame(&ctx, &mut state, &lists, key(hidden_key));
        assert!(
            !actions.iter().any(|action| matches!(
                action,
                WatchlistAction::Open(_) | WatchlistAction::RemoveEntry { .. }
            )),
            "{hidden_key:?} acted on a hidden row"
        );
        assert_eq!(state.selected_entry, None, "a hidden row stays selected");
    }

    // The same key on a drawn row still works.
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, eth);
    state.filter.text = "eth".to_owned();
    let actions = show_frame(&ctx, &mut state, &lists, key(egui::Key::Delete));
    assert!(actions.iter().any(
        |action| matches!(action, WatchlistAction::RemoveEntry { entry, .. } if *entry == eth)
    ));
}

#[test]
fn keys_reach_a_selected_row_that_is_drawn() {
    let (list, [btc, ..], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    let actions = show_frame(&ctx, &mut state, &lists, key(egui::Key::Enter));
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, WatchlistAction::Open(item) if item.id == btc))
    );
}

#[test]
fn arrow_keys_walk_the_drawn_symbol_rows() {
    let (list, [btc, eth, sol], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    let actions = show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowDown));
    assert!(actions.is_empty(), "a move opens nothing");
    assert_eq!(state.selected_entry, Some(eth));
    // The section header between ETH and SOL is not a stop.
    show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowDown));
    assert_eq!(state.selected_entry, Some(sol));
    show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowUp));
    assert_eq!(state.selected_entry, Some(eth));
}

#[test]
fn arrow_keys_stop_at_the_first_and_last_row() {
    let (list, [btc, _, sol], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowUp));
    assert_eq!(state.selected_entry, Some(btc));
    let mut state = primed(&ctx, &lists, sol);
    show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowDown));
    assert_eq!(state.selected_entry, Some(sol));
}

#[test]
fn arrow_keys_pick_a_row_when_none_is_selected() {
    let (list, [btc, _, sol], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = WatchlistSidebarState::default();
    state.select_list(lists[0].id);
    show_frame(&ctx, &mut state, &lists, Vec::new());
    show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowDown));
    assert_eq!(state.selected_entry, Some(btc));
    state.selected_entry = None;
    show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowUp));
    assert_eq!(state.selected_entry, Some(sol));
}

#[test]
fn enter_opens_the_row_the_arrows_landed_on() {
    let (list, [btc, eth, _], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowDown));
    assert_eq!(state.selected_entry, Some(eth));
    let actions = show_frame(&ctx, &mut state, &lists, key(egui::Key::Enter));
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, WatchlistAction::Open(item) if item.id == eth))
    );
}

#[test]
fn arrow_keys_never_reach_a_row_under_a_dialog() {
    let (list, [btc, ..], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    show_under_modal(&ctx, &mut state, &lists, Vec::new());
    show_under_modal(&ctx, &mut state, &lists, key(egui::Key::ArrowDown));
    assert_eq!(state.selected_entry, Some(btc));
}

#[test]
fn arrow_keys_walk_only_the_rows_the_filter_leaves_drawn() {
    let (list, [btc, _, sol], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    state.filter.text = "sol".to_owned();
    show_frame(&ctx, &mut state, &lists, Vec::new());
    assert_eq!(state.selected_entry, None, "the hidden row is dropped");
    show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowDown));
    assert_eq!(state.selected_entry, Some(sol));
}

#[test]
fn arrow_keys_move_nothing_over_a_list_of_no_symbols() {
    let mut list = Watchlist::new("Empty");
    list.add_section("Alts", None).unwrap();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = WatchlistSidebarState::default();
    state.select_list(lists[0].id);
    show_frame(&ctx, &mut state, &lists, Vec::new());
    show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowDown));
    assert_eq!(state.selected_entry, None);
}

#[test]
fn a_held_modifier_keeps_the_arrows_off_the_rows() {
    let (list, [btc, ..], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    let alt_arrow = vec![egui::Event::Key {
        key: egui::Key::ArrowDown,
        physical_key: Some(egui::Key::ArrowDown),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::ALT,
    }];
    show_frame(&ctx, &mut state, &lists, alt_arrow);
    assert_eq!(state.selected_entry, Some(btc));
}

/// The arrows nudge a drawing selected on a chart, so they must not also walk the rows.
#[test]
fn the_arrows_leave_the_rows_alone_while_they_nudge_a_drawing() {
    let (list, [btc, ..], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    let flags = Flags::default();
    let quote = |_: &InstrumentId| None;
    let input = WatchlistSidebarInput {
        volume: &|_| None,
        fundamentals: &|_| None,
        today: crate::model::chart::events::new_york(0).0,
        lists: &lists,
        flags: &flags,
        quote: &quote,
        trends: &HashMap::new(),
        focused_market: None,
        load_failed: false,
        error: None,
        import_report: None,
        arrows_nudge_a_drawing: true,
    };
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(320.0, 600.0))),
            events: key(egui::Key::ArrowDown),
            ..Default::default()
        },
        |ui| {
            show(ui, &mut state, &input);
        },
    );
    output.textures_delta.clear();
    assert_eq!(state.selected_entry, Some(btc));
}

#[test]
fn arrow_keys_stay_in_the_filter_box() {
    let (list, [_, ..], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = WatchlistSidebarState {
        filter_visible: true,
        focus_filter: true,
        ..Default::default()
    };
    state.select_list(lists[0].id);
    show_frame(&ctx, &mut state, &lists, Vec::new());
    show_frame(&ctx, &mut state, &lists, Vec::new());
    assert!(
        ctx.memory(|memory| memory.focused()).is_some(),
        "the filter box holds the focus"
    );
    show_frame(&ctx, &mut state, &lists, key(egui::Key::ArrowDown));
    assert_eq!(
        state.selected_entry, None,
        "the arrow moved the caret, not the highlight"
    );
}

/// One frame of the sidebar with a dialog over it.
fn show_under_modal(
    ctx: &egui::Context,
    state: &mut WatchlistSidebarState,
    lists: &[Watchlist],
    events: Vec<egui::Event>,
) -> Vec<WatchlistAction> {
    let flags = Flags::default();
    let quote = |_: &InstrumentId| None;
    let input = WatchlistSidebarInput {
        volume: &|_| None,
        fundamentals: &|_| None,
        today: crate::model::chart::events::new_york(0).0,
        lists,
        flags: &flags,
        quote: &quote,
        trends: &HashMap::new(),
        focused_market: None,
        load_failed: false,
        error: None,
        import_report: None,
        arrows_nudge_a_drawing: false,
    };
    let mut actions = Vec::new();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(320.0, 600.0))),
            events,
            ..Default::default()
        },
        |ui| {
            actions = show(ui, state, &input);
            egui::Modal::new(egui::Id::unique("over-the-sidebar")).show(ui.ctx(), |ui| {
                ui.label("A dialog");
            });
        },
    );
    output.textures_delta.clear();
    actions
}

#[test]
fn keys_never_reach_a_row_under_a_dialog() {
    let (list, [btc, ..], _) = sample_list();
    let lists = vec![list.clone()];
    for under in [egui::Key::Delete, egui::Key::Backspace, egui::Key::Enter] {
        let ctx = egui::Context::default();
        let mut state = primed(&ctx, &lists, btc);
        show_under_modal(&ctx, &mut state, &lists, Vec::new());
        let actions = show_under_modal(&ctx, &mut state, &lists, key(under));
        assert!(
            !actions.iter().any(|action| matches!(
                action,
                WatchlistAction::Open(_) | WatchlistAction::RemoveEntry { .. }
            )),
            "{under:?} reached the list: {actions:?}"
        );
    }
}

#[test]
fn keys_never_reach_a_row_inside_a_collapsed_section() {
    let (mut list, [_, _, sol], section) = sample_list();
    list.set_section_collapsed(section, true).unwrap();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, sol);
    let actions = show_frame(&ctx, &mut state, &lists, key(egui::Key::Delete));
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, WatchlistAction::RemoveEntry { .. }))
    );
    assert_eq!(state.selected_entry, None);
}

#[test]
fn a_filter_with_no_matches_leaves_nothing_selected() {
    let (list, [btc, ..], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    state.filter.text = "nothing".to_owned();
    let actions = show_frame(&ctx, &mut state, &lists, key(egui::Key::Delete));
    assert!(actions.is_empty());
    assert_eq!(state.selected_entry, None);
}

#[test]
fn a_selected_row_names_the_market_a_focused_socket_follows() {
    let (list, [btc, eth, _], _) = sample_list();
    let lists = vec![list.clone()];
    let ctx = egui::Context::default();
    let mut state = primed(&ctx, &lists, btc);
    assert_eq!(
        state.selected_instrument(&list),
        Some(InstrumentId::new(DataSource::Binance, "BTCUSDT"))
    );
    state.select_entry(eth);
    assert_eq!(
        state.selected_instrument(&list),
        Some(InstrumentId::new(DataSource::Binance, "ETHUSDT"))
    );

    // A filter that hides the selected row reconciles the selection away, and no market is
    // followed: a socket must not stream a row the person cannot see.
    state.filter.text = "nothing".to_owned();
    show_frame(&ctx, &mut state, &lists, Vec::new());
    assert_eq!(state.selected_entry, None);
    assert_eq!(state.selected_instrument(&list), None);
}
/// The words the sidebar paints with `symbol` of `source` highlighted and fundamentals on offer
/// for stocks only.
fn words_with_highlight(source: DataSource, symbol: &str) -> Vec<String> {
    let mut list = Watchlist::new("L");
    let mut row = item(symbol);
    row.instrument = InstrumentId::new(source, symbol);
    list.add(row, None).unwrap();
    let lists = vec![list];
    let flags = Flags::default();
    let quote = |_: &InstrumentId| {
        let mut quote = WatchlistQuote::unsupported(None);
        quote.last = Some(358.54);
        quote.timestamp_ms = Some(1_795_816_740_000);
        Some(quote)
    };
    let volume = |_: &InstrumentId| {
        Some(DayVolume {
            latest: 22_680_000.0,
            average: 47_480_000.0,
        })
    };
    let fundamentals = |id: &InstrumentId| {
        (id.source == DataSource::Alpaca).then(crate::ui::fundamentals::sample::snapshot)
    };
    let input = WatchlistSidebarInput {
        volume: &volume,
        fundamentals: &fundamentals,
        today: "2026-02-02".parse().expect("a date"),
        lists: &lists,
        flags: &flags,
        quote: &quote,
        trends: &HashMap::new(),
        focused_market: Some(&InstrumentId::new(source, symbol)),
        load_failed: false,
        error: None,
        import_report: None,
        arrows_nudge_a_drawing: false,
    };
    let mut screen = crate::ui::render_tests::Screen::new(egui::vec2(300.0, 900.0));
    let mut state = WatchlistSidebarState::default();
    screen.run(Vec::new(), |ui| {
        show(ui, &mut state, &input);
    });
    let output = screen.run(Vec::new(), |ui| {
        show(ui, &mut state, &input);
    });
    let words = crate::ui::render_tests::Screen::words(&output);
    if crate::ui::render_tests::gallery_dir().is_some() {
        screen.save(&format!("watchlist-summary-{symbol}"), output);
    }
    words
}

#[test]
fn only_a_stock_has_fundamentals_under_its_card() {
    let says = |words: &[String], wanted: &str| words.iter().any(|word| word == wanted);
    let stock = words_with_highlight(DataSource::Alpaca, "AAPL");
    assert!(says(&stock, "Key stats"));
    // The card: the industry under the name, volume against its average, no list chips.
    for expected in [
        "Electronic Computers",
        "22.68 M",
        "47.48 M",
        "Avg. volume (30D)",
    ] {
        assert!(says(&stock, expected), "{expected}");
    }
    assert!(!says(&stock, "IN LISTS"));
    let crypto = words_with_highlight(DataSource::Binance, "BTCUSDT");
    assert!(!says(&crypto, "Key stats"));
}

#[test]
fn escape_in_the_filter_closes_and_clears_it() {
    use crate::ui::kit::focus::testing::{key, type_into};
    let ctx = egui::Context::default();
    let mut state = WatchlistSidebarState {
        filter_visible: true,
        ..Default::default()
    };
    // The field takes an id of its own from egui: read it off the focus it asks for.
    let mut frame = |events: Vec<egui::Event>| {
        let raw = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut left_over = false;
        let mut output = ctx.run_ui(raw, |ui| {
            if state.filter_visible {
                super::header::filter_field(ui, &mut state);
            }
            left_over = ui.input(|input| input.key_pressed(egui::Key::Escape));
        });
        output.textures_delta.clear();
        (state.filter_visible, state.filter.text.clone(), left_over)
    };
    let press = |pressed| vec![key(pressed, egui::Modifiers::NONE)];
    frame(Vec::new());
    frame(press(egui::Key::Tab));
    frame(Vec::new());
    let edit = ctx.memory(|memory| memory.focused()).expect("the filter");
    type_into(&ctx, edit, Some("btc"), |events| {
        frame(events);
    });
    assert_eq!(
        frame(press(egui::Key::Escape)),
        (false, String::new(), false)
    );
}

/// Where the widget `id` was drawn last frame.
fn drawn_at(ctx: &egui::Context, id: Id) -> Option<Pos2> {
    ctx.read_response(id).map(|response| response.rect.center())
}

/// A click at `at`, over as many frames as egui needs to see one; returns what was asked for.
fn click_sidebar(
    ctx: &egui::Context,
    state: &mut WatchlistSidebarState,
    lists: &[Watchlist],
    at: Pos2,
) -> Vec<WatchlistAction> {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut actions = show_frame(ctx, state, lists, vec![egui::Event::PointerMoved(at)]);
    actions.extend(show_frame(ctx, state, lists, vec![button(true)]));
    actions.extend(show_frame(ctx, state, lists, vec![button(false)]));
    actions
}

#[test]
fn the_header_button_swaps_the_rows_for_tiles_that_open_their_market() {
    let (list, [btc, eth, sol], section) = sample_list();
    let mut lists = vec![list];
    let ctx = egui::Context::default();
    crate::ui::theme::install_offscreen(&ctx);
    let mut state = WatchlistSidebarState::default();
    state.select_list(lists[0].id);
    let tile = |id: EntryId| Id::unique(("watchlist-tile", id));
    show_frame(&ctx, &mut state, &lists, Vec::new());
    assert!(!state.shows_heatmap());
    assert!(drawn_at(&ctx, tile(btc)).is_none());

    let button = drawn_at(&ctx, Id::unique("watchlist-view")).expect("the view button");
    click_sidebar(&ctx, &mut state, &lists, button);
    assert!(state.shows_heatmap());
    show_frame(&ctx, &mut state, &lists, Vec::new());
    // Every market asks for its price, and none for a month of closes no tile draws.
    assert_eq!(state.quote_demand().len(), 3);
    assert!(state.trend_demand().is_empty());

    let at = drawn_at(&ctx, tile(eth)).expect("ETH's tile");
    let actions = click_sidebar(&ctx, &mut state, &lists, at);
    assert!(
        matches!(actions.as_slice(), [WatchlistAction::Open(item)] if item.id == eth),
        "{actions:?}"
    );
    assert_eq!(state.selected_entry, Some(eth));

    // A tile has the row's right-click menu.
    assert!(!egui::Popup::is_any_open(&ctx));
    for pressed in [true, false] {
        let button = egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        show_frame(&ctx, &mut state, &lists, vec![button]);
    }
    show_frame(&ctx, &mut state, &lists, Vec::new());
    assert!(egui::Popup::is_any_open(&ctx));
    show_frame(&ctx, &mut state, &lists, key(egui::Key::Escape));
    show_frame(&ctx, &mut state, &lists, Vec::new());

    // A folded section hides its tiles.
    assert!(drawn_at(&ctx, tile(sol)).is_some());
    lists[0].set_section_collapsed(section, true).unwrap();
    show_frame(&ctx, &mut state, &lists, Vec::new());
    show_frame(&ctx, &mut state, &lists, Vec::new());
    assert_eq!(state.quote_demand().len(), 2);
    assert!(drawn_at(&ctx, tile(sol)).is_none());
}

/// A list holds thousands of markets: only the rows on screen look for their logos.
#[test]
fn a_market_out_of_sight_asks_for_no_logo() {
    let mut list = Watchlist::new("Long");
    for n in 0..200 {
        list.push_unchecked(item(&format!("SIGHT{n}USDT")));
    }
    let lists = vec![list];
    let ctx = egui::Context::default();
    crate::ui::theme::install_offscreen(&ctx);
    let mut state = WatchlistSidebarState::default();
    state.select_list(lists[0].id);
    show_frame(&ctx, &mut state, &lists, Vec::new());
    show_frame(&ctx, &mut state, &lists, Vec::new());

    let asked = |n: usize| icon::was_asked_for(DataSource::Binance, &format!("SIGHT{n}USDT"));
    assert!(asked(0), "the first market is on screen");
    assert!(!asked(199), "the last one is far below it");
}

/// A heading's click asks to fold its section once, over rows and over tiles.
#[test]
fn a_section_heading_asks_to_fold_once() {
    for heatmap in [false, true] {
        let (list, [_, _, sol], section) = sample_list();
        let lists = vec![list];
        let ctx = egui::Context::default();
        crate::ui::theme::install_offscreen(&ctx);
        let mut state = WatchlistSidebarState::default();
        state.set_shows_heatmap(heatmap);
        state.select_list(lists[0].id);
        show_frame(&ctx, &mut state, &lists, Vec::new());
        show_frame(&ctx, &mut state, &lists, Vec::new());

        // The heading ends where the section's first market starts.
        let first = if heatmap {
            Id::unique(("watchlist-tile", sol))
        } else {
            Id::unique(("watchlist-row-more", sol))
        };
        let market = drawn_at(&ctx, first).expect("SOL is drawn");
        let above = if heatmap { 24.0 } else { 23.0 };
        let heading = market - egui::vec2(0.0, above + 9.0);
        let actions = click_sidebar(&ctx, &mut state, &lists, heading);
        assert!(
            matches!(
                actions.as_slice(),
                [WatchlistAction::SetSectionCollapsed { section: asked, collapsed: true, .. }]
                    if *asked == section
            ),
            "heatmap {heatmap}: {actions:?}"
        );
    }
}
