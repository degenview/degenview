use super::sheet::Step;
use super::*;
use crate::model::custom::{
    AuthKind, Draft, DxFeedLength, DxFeedMarket, EngineKind, Form, PageKind, Secret,
};
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::settings::window::{SettingsSection, WINDOW_SIZE, page_shell};
use crate::ui::theme::AppTheme;
use degenview_data::decode::Format;
use degenview_data::detect::detect;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data::metatrader::{ServerClock, Survey, TerminalSymbol};
use degenview_data_core::{DataKind, SymbolCode, Values};

const CSV: &str = "Date,Open,High,Low,Close,Volume\n\
    2024-03-04,61200.5,62950,60800,62400,1200\n\
    2024-03-05,62400,69000,59005,63800,2900\n\
    2024-03-06,63800,67600,62800,66100,1700\n";

fn row(name: &str, state: ConnectionState, detail: Option<&str>, rejected: u64) -> SourceRow {
    // One symbol each, named after the source: no two series can share a name.
    let stem: String = name
        .split('.')
        .next()
        .unwrap_or(name)
        .chars()
        .take(32)
        .collect();
    let code = SymbolCode::parse(&stem.replace(['-', ' '], "_")).unwrap();
    SourceRow {
        source: SourceDefinition {
            id: name.to_owned(),
            name: name.to_owned(),
            enabled: state != ConnectionState::Disabled,
            connector: Connector::File {
                path: format!("/Users/someone/Documents/research/exports/{name}"),
                format: Format::Ndjson,
                watch: true,
            },
            mapping: Mapping::new("t", ValueColumns::Ticks { price: "p".into() }),
            aliases: Default::default(),
        },
        series: vec![SymbolDefinition::new(code, name, DataKind::Candles)],
        status: SourceStatus {
            state,
            last_success_ms: Some(1_000_000),
            detail: detail.map(str::to_owned),
            ..SourceStatus::default()
        },
        refusal: None,
        history_failure: None,
        rejected,
        observations: 12_480,
        covers: Some((1_600_000_000_000, 1_709_700_000_000)),
        push: None,
        max_bars: None,
    }
}

/// The sheet with a terminal's answer, its Market Watch picked.
fn terminal_sheet() -> MetaTraderSheet {
    let symbol = |name: &str, description: &str, in_market_watch| TerminalSymbol {
        name: name.to_owned(),
        description: description.to_owned(),
        path: format!("Forex\\{name}"),
        digits: 5,
        tick_size: 0.00001,
        currency: "USD".to_owned(),
        in_market_watch,
    };
    let mut sheet = MetaTraderSheet::default();
    sheet.form.picked = ["EURUSD".to_owned(), "XAUUSD".to_owned()].into();
    sheet.read(Survey {
        symbols: vec![
            symbol("EURUSD", "Euro vs US Dollar", true),
            symbol("GBPUSD", "Great Britain Pound vs US Dollar", true),
            symbol("XAUUSD", "Gold vs US Dollar, one troy ounce, spot", true),
            symbol("#AAPL", "Apple Inc", false),
        ],
        clocks: vec![ServerClock::NEW_YORK_CLOSE],
    });
    sheet
}

/// A source that reads a terminal, with more history asked for than the terminal keeps.
fn terminal_row() -> SourceRow {
    let mut row = row("MetaTrader 5", ConnectionState::Connected, None, 0);
    row.source.connector = Connector::MetaTrader {
        terminal: degenview_data::metatrader::MetaTraderSettings {
            clock: ServerClock::UTC,
            history_bars: None,
            real_volume: false,
            terminal: String::new(),
        },
    };
    row.max_bars = Some(100_000);
    row
}

/// A push source the bridge sends to, holding one of the symbols picked and one not.
fn bridge_row() -> SourceRow {
    let mut row = push_row();
    row.source.name = "MetaTrader 5".to_owned();
    row.series = ["MT5_EURUSD", "MT5_US30"]
        .map(|code| {
            SymbolDefinition::new(SymbolCode::parse(code).unwrap(), code, DataKind::Candles)
        })
        .to_vec();
    row
}

fn push_row() -> SourceRow {
    let mut row = row("My trading bot", ConnectionState::Connected, None, 0);
    row.source.connector = Connector::Push {
        token_sha256: String::new(),
        register: true,
        delete: false,
    };
    row.push = Some(PushRow {
        port: 8766,
        refused: Some((
            1_100_000,
            "nothing was stored: some observations are not valid (observation 0: time is missing)"
                .to_owned(),
        )),
    });
    row
}

/// The sheet that shows a token just made.
fn token_sheet() -> PushSheet {
    PushSheet {
        name: "My trading bot".to_owned(),
        port: "8766".to_owned(),
        token: Some(crate::model::custom::Secret(format!(
            "dvpush_{}",
            "0123456789abcdef".repeat(4)
        ))),
        ..PushSheet::default()
    }
}

fn rows() -> Vec<SourceRow> {
    vec![
        row("fund-nav.csv", ConnectionState::Connected, None, 0),
        row("sentiment.ndjson", ConnectionState::Connected, None, 3),
        row(
            "a-very-long-file-name-from-a-research-notebook-final-v2.csv",
            ConnectionState::ConfigurationInvalid,
            Some("row 1: Date is missing"),
            0,
        ),
    ]
}

fn sheet(step: Step) -> Sheet {
    let found = detect(CSV.as_bytes(), true).unwrap();
    let mut sheet = Sheet {
        step,
        path: "/Users/someone/fund.csv".to_owned(),
        ..Sheet::default()
    };
    let connector = Connector::File {
        path: sheet.path.clone(),
        format: Format::Ndjson,
        watch: false,
    };
    sheet.draft = Some(Draft::new(connector, found, Default::default()));
    sheet
}

/// The first step for a web API, filled in; `advanced` with its less used options open.
fn web_sheet(advanced: bool) -> Sheet {
    let mut sheet = Sheet::web();
    let Some(Form::Web(form)) = &mut sheet.form else {
        panic!("a web sheet");
    };
    form.url = "https://api.example.com/v1/funding?since={since}".to_owned();
    form.auth = AuthKind::Header;
    form.auth_name = "X-API-Key".to_owned();
    form.secret.0 = "not-a-real-key".to_owned();
    if advanced {
        sheet.advanced = true;
        form.method = degenview_data::rest::Method::Post;
        form.headers = vec![("Accept".to_owned(), "text/csv".to_owned())];
        form.pages = PageKind::Cursor;
        form.pointer = "/meta/next".to_owned();
    }
    sheet.fail("The server refused the sign-in (HTTP 401).".to_owned());
    sheet
}

/// The first step for a stream with its less used options open.
fn stream_sheet() -> Sheet {
    let mut sheet = Sheet::stream();
    let Some(Form::Web(form)) = &mut sheet.form else {
        panic!("a stream sheet");
    };
    form.url = "ws://stream.example.com/ws".to_owned();
    form.auth = AuthKind::Message;
    form.secret.0 = "not-a-real-key".to_owned();
    let fields = form.stream.as_mut().expect("a stream form");
    fields.send = "{\"op\":\"auth\",\"key\":\"{secret}\"}\n{\"op\":\"subscribe\"}".to_owned();
    fields.history = "https://api.example.com/v1/history?from={since_ms}".to_owned();
    fields.heartbeat = r#"{"type":"KEEPALIVE"}"#.to_owned();
    sheet.advanced = true;
    sheet
}

/// The first step for a database on a server.
fn database_sheet() -> Sheet {
    let mut sheet = Sheet::database();
    let Some(Form::Database(form)) = &mut sheet.form else {
        panic!("a database sheet");
    };
    form.engine = EngineKind::Postgres;
    form.host = "db.example.com".to_owned();
    form.database = "markets".to_owned();
    form.user = "reader".to_owned();
    form.password.0 = "not-a-real-password".to_owned();
    form.query =
        "SELECT time, price FROM trades\nWHERE time >= {since_iso}\nORDER BY time".to_owned();
    sheet
}

fn web_row() -> SourceRow {
    let mut row = row("api.example.com", ConnectionState::RateLimited, None, 0);
    row.source.connector = Connector::Rest {
        request: degenview_data::rest::RestSettings {
            url: "https://api.example.com/v1/funding?since={since}".to_owned(),
            every_secs: 60,
            ..Default::default()
        },
        format: Format::Ndjson,
    };
    row.refusal = Some("The server asks to slow down.".to_owned());
    row
}

/// Draws a view's page until it settles and returns what it asked for and the last frame.
fn draw_view(
    name: &str,
    screen: &mut Screen,
    state: &mut State,
    input: &Input,
) -> (Vec<Action>, egui::FullOutput) {
    if !name.starts_with("metatrader") {
        return draw(screen, state, input);
    }
    let mut actions = Vec::new();
    let mut last = None;
    for _ in 0..4 {
        last = Some(screen.run(Vec::new(), |ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, crate::ui::theme::background());
            let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
            page_shell(
                &mut page,
                SettingsSection::MetaTrader,
                "Live prices and history from MetaTrader 5 on this computer.",
                |ui| metatrader_body(ui, state, input, &mut actions),
            );
        }));
    }
    (actions, last.expect("a frame"))
}

/// Draws the Data Sources page until it settles.
fn draw(screen: &mut Screen, state: &mut State, input: &Input) -> (Vec<Action>, egui::FullOutput) {
    let mut actions = Vec::new();
    let mut last = None;
    for _ in 0..4 {
        last = Some(screen.run(Vec::new(), |ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, crate::ui::theme::background());
            let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
            page_shell(
                &mut page,
                SettingsSection::DataSources,
                "Chart your own data. Each series is a symbol like CUSTOM:NAME.",
                |ui| body(ui, state, input, &mut actions),
            );
        }));
    }
    (actions, last.expect("a frame"))
}

/// The page after the open sheet's options were scrolled into view.
fn scroll_sheet(
    screen: &mut Screen,
    state: &mut State,
    input: &Input,
    size: egui::Vec2,
) -> egui::FullOutput {
    let mut last = None;
    for step in 0..6 {
        let events = if step < 3 {
            vec![
                egui::Event::PointerMoved(egui::pos2(size.x / 2.0, size.y * 0.6)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -500.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                    source: egui::MouseWheelSource::Unknown,
                },
            ]
        } else {
            Vec::new()
        };
        last = Some(screen.run(events, |ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, crate::ui::theme::background());
            let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
            page_shell(
                &mut page,
                SettingsSection::DataSources,
                "Chart your own data. Each series is a symbol like CUSTOM:NAME.",
                |ui| body(ui, state, input, &mut Vec::new()),
            );
        }));
    }
    last.expect("a frame")
}

fn looking_into() -> State {
    State {
        detail: Some(DetailView {
            id: "fund-nav.csv".to_owned(),
            series: 0,
        }),
        ..State::default()
    }
}

fn detail_input() -> Input {
    let day = 86_400_000;
    let at = 1_709_510_400_000;
    let observations: Vec<Observation> = [0, 1, 2, 5, 6]
        .iter()
        .map(|n| {
            Observation::at(
                at + n * day,
                Values::Bar {
                    open: 61_200.5,
                    high: 62_950.0,
                    low: 60_800.0,
                    close: 62_400.0,
                    volume: Some(1_200.0),
                },
            )
        })
        .collect();
    let code = SymbolCode::parse("MY_FUND").unwrap();
    let mut definition = SymbolDefinition::new(code, "fund-nav.csv", DataKind::Candles);
    definition.resolution = Some(degenview_market_core::Timeframe::DAY_1);
    let inspection = degenview_data_core::inspect(&observations, &definition);
    Input {
        rows: rows(),
        detail: Some(DetailInput {
            gaps: None,
            history: false,
            refused_requests: Vec::new(),
            name: "fund-nav.csv".to_owned(),
            codes: vec!["MY_FUND".to_owned(), "MY_BENCHMARK".to_owned()],
            count: 5,
            covers: Some((at, at + 6 * day)),
            last_arrived_ms: Some(at + 7 * day),
            examined: 5,
            inspection,
            latest: observations.into_iter().rev().collect(),
            refused: vec![(
                7,
                RowError::Missing {
                    column: "Close".into(),
                },
            )],
            unknown: vec!["OTHER_FUND".to_owned()],
            web: false,
            start: CSV.lines().map(str::to_owned).collect(),
            now_ms: at + 8 * day,
        }),
        now_ms: at + 8 * day,
    }
}

fn views() -> Vec<(&'static str, State, Input)> {
    let input = |rows| Input {
        rows,
        detail: None,
        now_ms: 1_200_000,
    };
    let state = |sheet| State {
        sheet,
        ..State::default()
    };
    vec![
        ("empty", state(None), input(Vec::new())),
        ("metatrader-empty", state(None), input(Vec::new())),
        ("metatrader-list", state(None), input(vec![terminal_row()])),
        ("list", state(None), input(rows())),
        ("file", state(Some(sheet(Step::File))), input(Vec::new())),
        (
            "columns",
            state(Some(sheet(Step::Columns))),
            input(Vec::new()),
        ),
        (
            "series",
            state(Some(sheet(Step::Series))),
            input(Vec::new()),
        ),
        ("detail", looking_into(), detail_input()),
        ("web-list", state(None), input(vec![web_row()])),
        ("request", state(Some(web_sheet(false))), input(Vec::new())),
        ("stream", state(Some(stream_sheet())), input(Vec::new())),
        (
            "stream-options",
            state(Some(stream_sheet())),
            input(Vec::new()),
        ),
        ("stream-detail", looking_into(), {
            let mut input = detail_input();
            let detail = input.detail.as_mut().expect("a detail");
            detail.web = true;
            detail.gaps = Some((3, input.now_ms - 120_000));
            input
        }),
        (
            "request-advanced",
            state(Some(web_sheet(true))),
            input(Vec::new()),
        ),
        ("database", state(Some(database_sheet())), input(Vec::new())),
        (
            "dxfeed",
            State {
                dxfeed: Some(DxFeedSheet {
                    form: DxFeedForm {
                        symbols: "SPY, AAPL".to_owned(),
                        ..DxFeedForm::default()
                    },
                    problem: None,
                }),
                ..State::default()
            },
            input(Vec::new()),
        ),
        (
            "dxfeed-account",
            State {
                dxfeed: Some(DxFeedSheet {
                    form: DxFeedForm {
                        account: true,
                        address: "wss://feed.example.com/dxlink-ws".to_owned(),
                        token: Secret("not-a-real-token".to_owned()),
                        symbols: "/ES:XCME".to_owned(),
                        length: DxFeedLength::Hour,
                        market: DxFeedMarket::Futures,
                        days: "30".to_owned(),
                    },
                    problem: Some(
                        "Type the days of history as a whole number from 1 to 3650.".to_owned(),
                    ),
                }),
                ..State::default()
            },
            input(Vec::new()),
        ),
        ("push-list", state(None), input(vec![push_row()])),
        (
            "push-form",
            State {
                push: Some(PushSheet {
                    port: "8766".to_owned(),
                    ..PushSheet::default()
                }),
                ..State::default()
            },
            input(Vec::new()),
        ),
        (
            "push-token",
            State {
                push: Some(token_sheet()),
                ..State::default()
            },
            input(Vec::new()),
        ),
        (
            "metatrader-terminal",
            State {
                metatrader: Some(terminal_sheet()),
                ..State::default()
            },
            input(Vec::new()),
        ),
        (
            "metatrader-replace",
            State {
                metatrader: Some(MetaTraderSheet {
                    confirming: true,
                    ..terminal_sheet()
                }),
                ..State::default()
            },
            input(vec![bridge_row()]),
        ),
        (
            "metatrader-several",
            State {
                metatrader: Some(MetaTraderSheet {
                    answer: Answer::Failed {
                        problem: "More than one MetaTrader 5 is running. Choose one:".to_owned(),
                        terminals: vec![
                            "C:\\Program Files\\MetaTrader 5\\terminal64.exe".to_owned(),
                            "C:\\Program Files\\My Broker MetaTrader 5\\terminal64.exe".to_owned(),
                        ],
                    },
                    ..MetaTraderSheet::default()
                }),
                ..State::default()
            },
            input(Vec::new()),
        ),
    ]
}

#[test]
fn every_view_draws_without_asking_for_anything() {
    for (name, mut state, input) in views() {
        let mut screen = Screen::new(egui::vec2(616.0, 600.0));
        let (actions, output) = draw_view(name, &mut screen, &mut state, &input);
        assert_eq!(actions, [], "{name}");
        assert!(!Screen::words(&output).is_empty(), "{name}");
    }
}

#[test]
fn the_metatrader_sheet_fits_in_a_longer_language() {
    crate::i18n::with_locale(crate::i18n::Locale::PSEUDO, || {
        for (name, mut state, input) in views()
            .into_iter()
            .filter(|(name, ..)| name.starts_with("metatrader"))
        {
            let mut screen = Screen::new(egui::vec2(616.0, 900.0));
            let (_, output) = draw_view(name, &mut screen, &mut state, &input);
            assert_eq!(
                Screen::truncated_text(&output),
                Vec::<String>::new(),
                "{name}"
            );
        }
    });
}

#[test]
fn the_dxfeed_sheet_fits_in_a_longer_language() {
    crate::i18n::with_locale(crate::i18n::Locale::PSEUDO, || {
        for (name, mut state, input) in views()
            .into_iter()
            .filter(|(name, ..)| name.starts_with("dxfeed"))
        {
            let mut screen = Screen::new(egui::vec2(616.0, 1100.0));
            let (_, output) = draw(&mut screen, &mut state, &input);
            assert_eq!(
                Screen::truncated_text(&output),
                Vec::<String>::new(),
                "{name}"
            );
        }
    });
}

#[test]
fn the_dxfeed_sheet_scrolls_in_a_short_window_and_keeps_its_title_and_buttons_in_view() {
    for name in ["dxfeed", "dxfeed-account"] {
        for height in [520.0, 700.0, 1100.0] {
            let (_, mut state, input) = views()
                .into_iter()
                .find(|(view, ..)| *view == name)
                .expect("a view");
            let mut screen = Screen::new(egui::vec2(616.0, height));
            let (_, output) = draw(&mut screen, &mut state, &input);
            for word in ["Add dxFeed", "Cancel"] {
                let rect = Screen::rect_of(&output, word)
                    .unwrap_or_else(|| panic!("{name} at {height}: {word} is drawn"));
                assert!(
                    rect.top() >= 0.0 && rect.bottom() <= height,
                    "{name} at {height}: {word} at {rect:?} is on screen"
                );
            }
        }
    }
}

#[test]
fn typing_a_symbol_and_pressing_add_asks_for_that_dxfeed_source() {
    use crate::ui::render_tests::Clicker;
    let mut state = State {
        dxfeed: Some(DxFeedSheet::default()),
        ..State::default()
    };
    let input = Input::default();
    let mut actions = Vec::new();
    let mut clicker = Clicker::new(egui::vec2(616.0, 900.0));
    let mut body = |ui: &mut egui::Ui| body(ui, &mut state, &input, &mut actions);
    clicker.frame(Vec::new(), &mut body);
    clicker.frame(Vec::new(), &mut body);
    // Nothing to add until a symbol is typed.
    clicker.click("Add", &mut body);
    // The field, by its prompt.
    let field = clicker.rects_of("SPY, AAPL, /ES:XCME")[0].center();
    clicker.click_at(field, &mut body);
    clicker.frame(vec![egui::Event::Text("spy".to_owned())], &mut body);
    clicker.frame(Vec::new(), &mut body);
    clicker.click("1h", &mut body);
    clicker.click("Add", &mut body);
    drop(body);
    assert_eq!(
        actions,
        [Action::SaveDxFeed(Box::new(DxFeedForm {
            symbols: "spy".to_owned(),
            length: DxFeedLength::Hour,
            ..DxFeedForm::default()
        }))]
    );
}

#[test]
fn a_terminal_that_does_not_answer_can_be_left_for_another() {
    use crate::ui::render_tests::Clicker;
    let mut sheet = MetaTraderSheet {
        answer: Answer::Failed {
            problem: "MetaTrader 5 is not running.".to_owned(),
            terminals: Vec::new(),
        },
        ..MetaTraderSheet::default()
    };
    sheet.form.terminal = "C:\\Gone\\terminal64.exe".to_owned();
    let mut state = State {
        metatrader: Some(sheet),
        ..State::default()
    };
    let input = Input::default();
    let mut actions = Vec::new();
    let mut clicker = Clicker::new(egui::vec2(616.0, 900.0));
    let mut body = |ui: &mut egui::Ui| metatrader_body(ui, &mut state, &input, &mut actions);
    clicker.frame(Vec::new(), &mut body);
    clicker.frame(Vec::new(), &mut body);
    clicker.click("Choose another terminal", &mut body);
    drop(body);
    assert_eq!(actions, [Action::AskTerminal]);
    assert_eq!(state.metatrader.expect("still open").form.terminal, "");
}

#[test]
fn a_terminals_source_is_on_the_metatrader_page_and_no_other() {
    let input = Input {
        rows: vec![terminal_row(), push_row()],
        detail: None,
        now_ms: 1_200_000,
    };
    let words = |name: &str| {
        let mut screen = Screen::new(egui::vec2(616.0, 700.0));
        Screen::words(&draw_view(name, &mut screen, &mut State::default(), &input).1).join("\n")
    };
    let metatrader = words("metatrader-list");
    assert!(metatrader.contains("CUSTOM:METATRADER_5"), "{metatrader}");
    assert!(!metatrader.contains("My trading bot"), "{metatrader}");
    let sources = words("list");
    assert!(sources.contains("My trading bot"), "{sources}");
    assert!(!sources.contains("CUSTOM:METATRADER_5"), "{sources}");
}

#[test]
fn a_computer_with_only_a_terminal_still_offers_every_kind_of_source() {
    use crate::ui::render_tests::Clicker;
    let mut state = State::default();
    let input = Input {
        rows: vec![terminal_row()],
        detail: None,
        now_ms: 1_200_000,
    };
    let mut actions = Vec::new();
    let mut clicker = Clicker::new(egui::vec2(616.0, 600.0));
    let mut body = |ui: &mut egui::Ui| body(ui, &mut state, &input, &mut actions);
    clicker.frame(Vec::new(), &mut body);
    clicker.frame(Vec::new(), &mut body);
    clicker.click("Push source", &mut body);
    drop(body);
    assert_eq!(actions, [Action::AddPush]);
}

#[test]
fn the_metatrader_page_adds_a_terminal() {
    use crate::ui::render_tests::Clicker;
    let mut state = State::default();
    let input = Input::default();
    let mut actions = Vec::new();
    let mut clicker = Clicker::new(egui::vec2(616.0, 600.0));
    let mut body = |ui: &mut egui::Ui| metatrader_body(ui, &mut state, &input, &mut actions);
    clicker.frame(Vec::new(), &mut body);
    clicker.frame(Vec::new(), &mut body);
    clicker.click("Add MetaTrader 5…", &mut body);
    drop(body);
    assert_eq!(actions, [Action::AddMetaTrader]);
}

#[test]
fn the_empty_page_offers_every_kind_of_source_at_once() {
    let (_, mut state, input) = views()
        .into_iter()
        .find(|(view, ..)| *view == "empty")
        .expect("a view");
    let mut screen = Screen::new(egui::vec2(616.0, 600.0));
    let words = Screen::words(&draw(&mut screen, &mut state, &input).1);
    for title in [
        "File",
        "Web API",
        "Stream",
        "Database",
        "Push source",
        "dxFeed",
    ] {
        assert!(words.iter().any(|word| word == title), "{title}: {words:?}");
    }
    // Nothing to open first: the menu belongs to a page that has sources.
    assert!(
        !words.iter().any(|word| word == "Add a source"),
        "{words:?}"
    );
}

#[test]
fn pressing_a_card_starts_that_kind_of_source() {
    use crate::ui::render_tests::Clicker;
    for (title, expected) in [
        ("File", None),
        ("Web API", None),
        ("Stream", None),
        ("Database", None),
        ("Push source", Some(Action::AddPush)),
        ("dxFeed", None),
    ] {
        let mut state = State::default();
        let input = Input::default();
        let mut actions = Vec::new();
        let mut clicker = Clicker::new(egui::vec2(616.0, 600.0));
        let mut body = |ui: &mut egui::Ui| body(ui, &mut state, &input, &mut actions);
        clicker.frame(Vec::new(), &mut body);
        clicker.frame(Vec::new(), &mut body);
        clicker.click(title, &mut body);
        drop(body);
        match expected {
            Some(action) => assert_eq!(actions, [action], "{title}"),
            None => {
                assert_eq!(actions, [], "{title}");
                assert!(
                    state.sheet.is_some() || state.dxfeed.is_some(),
                    "{title} opens its sheet"
                );
            }
        }
    }
}

#[test]
fn tab_reaches_the_cards_and_return_presses_one() {
    use crate::ui::render_tests::Clicker;
    let mut state = State::default();
    let input = Input::default();
    let mut actions = Vec::new();
    let mut clicker = Clicker::new(egui::vec2(616.0, 600.0));
    let ctx = clicker.context();
    let mut body = |ui: &mut egui::Ui| body(ui, &mut state, &input, &mut actions);
    clicker.frame(Vec::new(), &mut body);
    let key = |key, pressed| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for _ in 0..5 {
        clicker.frame(
            vec![key(egui::Key::Tab, true), key(egui::Key::Tab, false)],
            &mut body,
        );
        clicker.frame(Vec::new(), &mut body);
    }
    assert!(
        ctx.memory(|memory| memory.focused()).is_some(),
        "Tab focuses something"
    );
    clicker.frame(
        vec![key(egui::Key::Enter, true), key(egui::Key::Enter, false)],
        &mut body,
    );
    clicker.frame(Vec::new(), &mut body);
    drop(body);
    assert!(
        state.sheet.is_some() || !actions.is_empty(),
        "Return pressed the focused card"
    );
}

#[test]
fn the_cards_fit_in_a_longer_language_and_a_narrow_window() {
    crate::i18n::with_locale(crate::i18n::Locale::PSEUDO, || {
        for width in [616.0, 420.0] {
            let mut state = State::default();
            let mut screen = Screen::new(egui::vec2(width, 900.0));
            let (_, output) = draw(&mut screen, &mut state, &Input::default());
            assert_eq!(
                Screen::truncated_text(&output),
                Vec::<String>::new(),
                "{width}"
            );
        }
    });
}

/// Pictures for a person to look at. Run by hand:
/// `DEGENVIEW_GALLERY_DIR=… cargo test --lib data_sources -- --ignored`.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_data_sources_page() {
    if gallery_dir().is_none() {
        return;
    }
    let _theme = crate::ui::theme::RestoreDefaultTheme;
    let page = egui::vec2(WINDOW_SIZE.x - 224.0, WINDOW_SIZE.y);
    for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        for (name, mut state, input) in views() {
            // `DEGENVIEW_GALLERY_ONLY=stream` draws one view, which takes seconds, not minutes.
            if std::env::var("DEGENVIEW_GALLERY_ONLY").is_ok_and(|only| only != name) {
                continue;
            }
            // The view of one source is long: all of it in one picture.
            let size = if name.ends_with("detail") {
                egui::vec2(page.x, 1100.0)
            } else {
                page
            };
            let mut screen = Screen::new(size);
            egui_extras::install_image_loaders(&screen.ctx);
            crate::ui::theme::apply(&screen.ctx, app_theme);
            let (_, mut output) = draw_view(name, &mut screen, &mut state, &input);
            if name == "stream-options" {
                output = scroll_sheet(&mut screen, &mut state, &input, size);
            }
            screen.save(&format!("data-sources-{name}-{theme_name}"), output);
        }
    }
}
