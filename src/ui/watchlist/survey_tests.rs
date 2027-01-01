//! Every state of the sidebar written down, to compare two builds with: what each row, tile, card,
//! menu and dialog paints, and what each click, drag and key asks for. Run by hand on both trees
//! and compare the folders:
//! `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib watchlist::survey -- --ignored`.
//!
//! It drives the sidebar through its public face only, so it compiles on a tree whose inside
//! differs.

use crate::model::portfolio::card::{CardKind, PortfolioCard};
use crate::model::watchlist::layout::Flags;
use crate::model::watchlist::quote::{ChangeBasis, Freshness, WatchlistQuote};
use crate::model::watchlist::text::{ImportReport, Skipped};
use crate::model::watchlist::{
    Watchlist, WatchlistColumn, WatchlistDisplaySettings, WatchlistFlag, WatchlistInstrument,
    WatchlistNotice, WatchlistSort, WatchlistSortKey, WatchlistSymbolDisplay,
};
use crate::service::work_queue::Pending;
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme;
use crate::ui::watchlist::sidebar::{
    self, WatchlistAction, WatchlistSidebarInput, WatchlistSidebarState,
};
use crate::ui::watchlist::style;
use degenview_market_core::market::quote::{ExtendedQuote, ExtendedSession};
use degenview_market_core::market::trend::{DayVolume, Trend};
use degenview_market_core::{DataSource, InstrumentId};
use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, Rect, Vec2, accesskit};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

/// Source, what a search hit shows, and the venue's id.
const MARKETS: [(DataSource, &str, &str); 49] = [
    (DataSource::Binance, "BTCUSDT", "BTCUSDT"),
    (DataSource::Binance, "BTCUSDT.P", "BTCUSDT.P"),
    (DataSource::Binance, "BTCUSDT.P_OI", "BTCUSDT.P_OI"),
    (DataSource::Coinbase, "ETH-USD", "ETH-USD"),
    (DataSource::Okx, "SOL-USDT", "SOL-USDT"),
    (DataSource::Kraken, "BTC/USD", "BTC/USD"),
    (DataSource::Bybit, "BTCUSDT.P", "BTCUSDT.P"),
    (DataSource::Bitget, "ETHUSDT", "ETHUSDT"),
    (DataSource::KuCoin, "KCS-USDT", "KCS-USDT"),
    (DataSource::BingX, "BTCUSDT", "BTCUSDT"),
    (DataSource::Gate, "BTC_USDT", "BTC_USDT"),
    (DataSource::Mexc, "ADAUSDC", "ADAUSDC"),
    (DataSource::Bitvavo, "ADA-EUR", "ADA-EUR"),
    (DataSource::Bitstamp, "BTCUSD", "BTCUSD"),
    (DataSource::Bitpanda, "BTC-EUR", "BTC-EUR"),
    (DataSource::Robinhood, "DOGE-USD", "DOGE-USD"),
    (DataSource::Hyperliquid, "kPEPE", "kPEPE"),
    (DataSource::Hyperliquid, "HYPE/USDC", "@107"),
    (
        DataSource::Hyperliquid,
        "xyz:SP500 — S&P 500 (SPX)",
        "xyz:SP500",
    ),
    (DataSource::CoinGecko, "btc", "bitcoin"),
    (DataSource::DexScreener, "PEPE/WETH", "ethereum:0xabcdef"),
    (DataSource::Alpaca, "AAPL — Apple Inc.", "AAPL"),
    (
        DataSource::Alpaca,
        "BRK.B — Berkshire Hathaway Inc. Class B Common Stock",
        "BRK.B",
    ),
    (
        DataSource::Yahoo,
        "AAPL Jan 15 2027 350 Put",
        "AAPL270115P00350000",
    ),
    (DataSource::Yahoo, "CL=F — Crude Oil", "CL=F"),
    (DataSource::Yahoo, "^GDAXI — DAX", "^GDAXI"),
    (DataSource::Yahoo, "^VIX — VIX", "^VIX"),
    (DataSource::Yahoo, "VOD.L — Vodafone", "VOD.L"),
    (DataSource::Ibkr, "MSFT — Microsoft", "MSFT"),
    (DataSource::Oanda, "EUR_USD", "EUR_USD"),
    (DataSource::Oanda, "XAU_USD", "XAU_USD"),
    (DataSource::Tiingo, "EURUSD", "eurusd"),
    (DataSource::TwelveData, "EUR/USD", "EUR/USD"),
    (DataSource::DxFeed, "AAPL", "AAPL"),
    (DataSource::DxFeed, "/ESH27:XCME", "/ESH27:XCME"),
    (DataSource::Biquote, "EURUSD", "EURUSD"),
    (DataSource::MetaTrader, "EURUSD", "EURUSD"),
    (DataSource::Deriv, "R_100", "R_100"),
    (DataSource::Vci, "FPT", "FPT"),
    (DataSource::Moex, "SBER", "SBER"),
    (DataSource::CryptoCap, "TOTAL2", "TOTAL2"),
    (
        DataSource::Polymarket,
        "Will the Fed cut rates by more than 50 bps in March?",
        "55115078421062885512",
    ),
    (
        DataSource::Kalshi,
        "Above 3% in January?",
        "KXFED/KXFED-26-T3.00",
    ),
    (DataSource::CoinMarketCap, "Fear & Greed", "fear-greed"),
    (
        DataSource::Formula,
        "BTC/ETH",
        "BINANCE:BTCUSDT/BINANCE:ETHUSDT",
    ),
    (DataSource::Custom, "temperature", "temperature"),
    (
        DataSource::Kraken,
        "TOTALLYLONGASSET/USDT",
        "TOTALLYLONGASSET/USDT",
    ),
    (DataSource::Alpaca, "TSLA", "TSLA"),
    (DataSource::Binance, "SHIBUSDT", "SHIBUSDT"),
];

const STATES: usize = 15;

/// One of every kind of answer a market can have.
fn quote_in(state: usize, source: DataSource) -> Option<WatchlistQuote> {
    let (last, change) = if source.is_prediction_market() {
        (0.42, 0.03)
    } else {
        (1_234.56, 12.34)
    };
    let moved = |change: f64, freshness| WatchlistQuote {
        last: Some(last),
        change: Some(change),
        change_percent: Some(change / (last - change) * 100.0),
        change_basis: Some(ChangeBasis::for_source(source)),
        volume: Some(9_876_543.0),
        timestamp_ms: Some(1_795_816_740_000),
        freshness,
        ..WatchlistQuote::default()
    };
    let beside = |session, price: f64, previous_close| WatchlistQuote {
        extended: Some(ExtendedQuote {
            session,
            price,
            timestamp_ms: 1_795_826_740_000,
            regular_close: last,
            previous_close,
            regular_close_ms: 1_795_816_740_000,
        }),
        ..moved(change, Freshness::MarketClosed)
    };
    Some(match state {
        0 => return None,
        1 => moved(change, Freshness::Live),
        2 => moved(-change, Freshness::Live),
        3 => moved(0.0, Freshness::Live),
        4 => moved(change, Freshness::Stale),
        5 => moved(-change, Freshness::MarketClosed),
        6 => WatchlistQuote {
            note: Some("Add your Alpaca API key in Settings to see prices here".to_owned()),
            ..WatchlistQuote::default()
        },
        7 => WatchlistQuote::unsupported(None),
        8 => beside(ExtendedSession::Pre, last * 0.99, Some(last - change)),
        9 => beside(ExtendedSession::Post, last * 1.01, Some(last + change)),
        10 => beside(ExtendedSession::Overnight, last, None),
        11 => WatchlistQuote {
            change: None,
            change_percent: None,
            change_basis: None,
            volume: None,
            timestamp_ms: None,
            ..moved(change, Freshness::Live)
        },
        12 => WatchlistQuote {
            last: Some(0.000_012_345),
            change: Some(-0.000_001),
            change_percent: Some(-7.5),
            volume: Some(8.9e14),
            ..moved(change, Freshness::Live)
        },
        13 => WatchlistQuote {
            note: Some("The provider answered late".to_owned()),
            ..beside(ExtendedSession::Pre, last * 1.02, Some(last - change))
        },
        _ => WatchlistQuote {
            freshness: Freshness::Stale,
            ..beside(ExtendedSession::Post, last * 0.98, Some(last - change))
        },
    })
}

/// What the sidebar is given.
struct Scene {
    lists: Vec<Watchlist>,
    flags: Flags,
    quotes: HashMap<String, WatchlistQuote>,
    trends: HashMap<String, Trend>,
    /// Markets with fundamentals, a volume and an industry in the card.
    facts: bool,
    load_failed: bool,
    error: Option<WatchlistNotice>,
    report: Option<ImportReport>,
}

impl Scene {
    fn of(lists: Vec<Watchlist>) -> Self {
        Self {
            lists,
            flags: Flags::default(),
            quotes: HashMap::new(),
            trends: HashMap::new(),
            facts: false,
            load_failed: false,
            error: None,
            report: None,
        }
    }

    /// Gives every market a quote: each in the state `state` picks for its place.
    fn quoted(mut self, state: impl Fn(usize) -> usize) -> Self {
        let items: Vec<InstrumentId> = self
            .lists
            .iter()
            .flat_map(Watchlist::instruments)
            .filter(|item| item.card.is_none())
            .map(|item| item.instrument.clone())
            .collect();
        for (place, id) in items.into_iter().enumerate() {
            if let Some(quote) = quote_in(state(place), id.source) {
                self.quotes.insert(id.key(), quote);
            }
            let trend = match place % 4 {
                0 => None,
                1 => Some(Trend::Ready(Vec::new())),
                _ => Some(Trend::Ready(
                    (0..30)
                        .map(|day| 100.0 + ((day * 7 + place * 13) % 11) as f32)
                        .collect(),
                )),
            };
            if let Some(trend) = trend {
                self.trends.insert(id.key(), trend);
            }
            if place % 3 == 0 {
                let flag = WatchlistFlag::ALL[place / 3 % WatchlistFlag::ALL.len()];
                self.flags.insert(id.key(), flag);
            }
        }
        self
    }

    /// `text` with every id, which is the time it was made at, replaced by its place.
    fn named(&self, mut text: String) -> String {
        let mut place = 0;
        for list in &self.lists {
            let ids = std::iter::once(list.id)
                .chain(list.sections().map(|section| section.id))
                .chain(list.instruments().map(|item| item.id));
            for id in ids {
                text = text.replace(&id.to_string(), &format!("#{place}"));
                place += 1;
            }
        }
        text
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Node {
    label: String,
    role: String,
    rect: Rect,
    toggled: String,
    disabled: bool,
}

/// One thing a person does.
#[derive(Clone, Debug)]
enum Step {
    /// A click on the `n`th widget of that name.
    Click(String, usize),
    RightClick(String),
}

struct Rig<'a> {
    scene: &'a Scene,
    screen: Screen,
    state: WatchlistSidebarState,
    nodes: Vec<Node>,
    output: Option<egui::FullOutput>,
    /// Everything asked for so far.
    asked: Vec<WatchlistAction>,
}

impl<'a> Rig<'a> {
    fn new(scene: &'a Scene, size: Vec2, light: bool) -> Self {
        let screen = Screen::new(size);
        screen.ctx.enable_accesskit();
        screen.ctx.set_theme(if light {
            egui::ThemePreference::Light
        } else {
            egui::ThemePreference::Dark
        });
        let mut state = WatchlistSidebarState::default();
        if let Some(list) = scene.lists.first() {
            state.select_list(list.id);
        }
        Self {
            scene,
            screen,
            state,
            nodes: Vec::new(),
            output: None,
            asked: Vec::new(),
        }
    }

    fn frame(&mut self, events: Vec<Event>) {
        let scene = self.scene;
        let quote = |id: &InstrumentId| scene.quotes.get(&id.key()).cloned();
        let volume = |_: &InstrumentId| {
            scene.facts.then_some(DayVolume {
                latest: 22_680_000.0,
                average: 47_480_000.0,
            })
        };
        let fundamentals = |id: &InstrumentId| {
            (scene.facts && id.source == DataSource::Alpaca)
                .then(crate::ui::fundamentals::sample::snapshot)
        };
        let input = WatchlistSidebarInput {
            lists: &scene.lists,
            flags: &scene.flags,
            quote: &quote,
            trends: &scene.trends,
            focused_market: None,
            load_failed: scene.load_failed,
            error: scene.error.as_ref(),
            import_report: scene.report.as_ref(),
            fundamentals: &fundamentals,
            today: "2026-02-02".parse().expect("a date"),
            volume: &volume,
        };
        let (state, asked) = (&mut self.state, &mut self.asked);
        let mut output = self.screen.run(events, |ui| {
            theme::sync(ui.ctx());
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::chrome()))
                .show(ui, |ui| asked.extend(sidebar::show(ui, state, &input)));
        });
        if let Some(update) = output.platform_output.accesskit_update.take() {
            self.nodes = update
                .nodes
                .iter()
                .filter_map(|(_, node)| seen(node))
                .collect();
            self.nodes.sort_by(|a, b| {
                (a.rect.top(), a.rect.left(), &a.label, &a.role)
                    .partial_cmp(&(b.rect.top(), b.rect.left(), &b.label, &b.role))
                    .expect("finite")
            });
        }
        self.output = Some(output);
    }

    fn settle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    fn press(&mut self, at: Pos2, button: PointerButton) {
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(Vec::new());
        self.frame(vec![pointer(at, button, true)]);
        self.frame(vec![pointer(at, button, false)]);
        self.settle(4);
    }

    fn rect_of(&self, label: &str, nth: usize) -> Rect {
        self.nodes
            .iter()
            .filter(|node| node.label == label)
            .nth(nth)
            .unwrap_or_else(|| panic!("no {label:?} ({nth}) among {:#?}", self.nodes))
            .rect
    }

    fn take(&mut self, step: &Step) {
        match step {
            Step::Click(label, nth) => {
                self.press(self.rect_of(label, *nth).center(), PointerButton::Primary);
            }
            Step::RightClick(label) => {
                let rect = self.rect_of(label, 0);
                let at = Pos2::new(rect.left() + 50.0, rect.center().y);
                self.press(at, PointerButton::Secondary);
            }
        }
    }

    fn key(&mut self, key: egui::Key) {
        self.frame(vec![Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        self.settle(3);
    }

    /// What the last frame painted and what was asked for since the last look.
    fn report(&mut self) -> String {
        let mut text = String::new();
        for action in std::mem::take(&mut self.asked) {
            writeln!(text, "asked {action:?}").expect("written");
        }
        writeln!(
            text,
            "demand {:?} trends {} detail {:?} heatmap {} card {}",
            self.state.quote_demand(),
            self.state.trend_demand().len(),
            self.state.detail_demand(),
            self.state.shows_heatmap(),
            self.state.shows_detail(),
        )
        .expect("written");
        for node in &self.nodes {
            writeln!(text, "node {node:?}").expect("written");
        }
        if let Some(output) = &self.output {
            writeln!(text, "cursor {:?}", output.platform_output.cursor_icon).expect("written");
            for clipped in &output.shapes {
                dump(&clipped.shape, clipped.clip_rect, &mut text);
            }
        }
        self.scene.named(text)
    }

    fn save(&mut self, name: &str) {
        if let Some(output) = self.output.take() {
            self.screen.save(name, output);
        }
    }
}

fn seen(node: &accesskit::Node) -> Option<Node> {
    let label = node.label().or_else(|| node.value())?.to_owned();
    let bounds = node.bounds()?;
    Some(Node {
        label,
        role: format!("{:?}", node.role()),
        rect: Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        ),
        toggled: format!("{:?}", node.toggled()),
        disabled: node.is_disabled(),
    })
}

fn pointer(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// A shape as text. Glyph places in the font's texture are left out: they say in what order text
/// was first laid out.
fn dump(shape: &egui::Shape, clip: Rect, text: &mut String) {
    match shape {
        egui::Shape::Noop => {}
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| dump(shape, clip, text)),
        egui::Shape::Text(shown) => {
            let glyphs: String = shown
                .galley
                .rows
                .iter()
                .flat_map(|row| row.glyphs.iter().map(|glyph| glyph.chr))
                .collect();
            let colours: Vec<_> = shown
                .galley
                .job
                .sections
                .iter()
                .map(|section| (section.format.color, section.format.font_id.clone()))
                .collect();
            writeln!(
                text,
                "text {glyphs:?} at {:.3?} size {:.3?} {colours:?} {:?} {:?} {} clip {clip:.3?}",
                shown.pos,
                shown.galley.size(),
                shown.fallback_color,
                shown.override_text_color,
                shown.opacity_factor,
            )
            .expect("written");
        }
        egui::Shape::Mesh(mesh) => writeln!(
            text,
            "mesh {} {:.3?} {:?} clip {clip:.3?}",
            mesh.vertices.len(),
            mesh.calc_bounds(),
            mesh.vertices.first().map(|vertex| vertex.color),
        )
        .expect("written"),
        other => writeln!(text, "{other:.3?} clip {clip:.3?}").expect("written"),
    }
}

/// Writes `text` beside the pictures.
fn write(name: &str, text: &str) {
    if let Some(dir) = gallery_dir() {
        std::fs::write(dir.join(format!("{name}.txt")), text).expect("written");
    }
}

fn markets() -> Vec<WatchlistInstrument> {
    let mut items: Vec<WatchlistInstrument> = MARKETS
        .iter()
        .map(|(source, shown, id)| WatchlistInstrument::from_market(*source, shown, id))
        .collect();
    items.extend(
        CardKind::ALL
            .map(|kind| WatchlistInstrument::for_card(PortfolioCard::new(kind, None), "All")),
    );
    items
}

fn list_of(items: Vec<WatchlistInstrument>) -> Watchlist {
    let mut list = Watchlist::new("Favorites");
    for item in items {
        list.push_unchecked(item);
    }
    list
}

fn displays() -> Vec<(&'static str, WatchlistDisplaySettings)> {
    let default = WatchlistDisplaySettings::default;
    let all = WatchlistColumn::ALL.to_vec();
    vec![
        ("default", default()),
        (
            "every-column",
            WatchlistDisplaySettings {
                columns: all.clone(),
                ..default()
            },
        ),
        (
            "compact",
            WatchlistDisplaySettings {
                columns: all,
                shows_description: false,
                ..default()
            },
        ),
        (
            "tickers",
            WatchlistDisplaySettings {
                symbol_display: WatchlistSymbolDisplay::Ticker,
                shows_chart: false,
                ..default()
            },
        ),
        (
            "last-alone",
            WatchlistDisplaySettings {
                columns: vec![WatchlistColumn::Last],
                ..default()
            },
        ),
        (
            "no-last",
            WatchlistDisplaySettings {
                columns: vec![WatchlistColumn::Change, WatchlistColumn::Status],
                sort: WatchlistSort {
                    key: WatchlistSortKey::Change,
                    ascending: true,
                },
                ..default()
            },
        ),
        (
            "no-columns",
            WatchlistDisplaySettings {
                columns: Vec::new(),
                ..default()
            },
        ),
    ]
}

#[test]
#[ignore = "writes a survey"]
fn survey_of_the_rows() {
    let _restore = theme::RestoreDefaultTheme;
    for (name, display) in displays() {
        let mut text = String::new();
        for state in 0..=STATES {
            let mut list = list_of(markets());
            list.display = display.clone();
            let least = style::minimum_panel_width(&list.display);
            // The last round mixes the states, and is the one pictured.
            let scene = Scene::of(vec![list]).quoted(|place| {
                if state == STATES {
                    place % STATES
                } else {
                    state
                }
            });
            for extra in [0.0, 60.0, 300.0] {
                for light in [false, true] {
                    let mut rig = Rig::new(&scene, Vec2::new(least + extra, 3_400.0), light);
                    rig.state.set_shows_detail(false);
                    rig.settle(1);
                    let picked = scene.lists[0].instruments().nth(3).expect("a fourth").id;
                    rig.state.select_entry(picked);
                    let hover = egui::pos2(60.0, 500.0);
                    rig.frame(vec![Event::PointerMoved(hover)]);
                    rig.settle(1);
                    let tag = if light { "light" } else { "dark" };
                    writeln!(text, "== state {state} extra {extra} {tag}").expect("written");
                    text += &rig.report();
                    if state == STATES {
                        rig.save(&format!("rows-{name}-{extra}-{tag}"));
                        rig.state.set_shows_heatmap(true);
                        rig.settle(8);
                        text += &rig.report();
                        rig.save(&format!("tiles-{name}-{extra}-{tag}"));
                    }
                }
            }
        }
        write(&format!("rows-{name}"), &text);
    }
}

/// Each market alone, lit, with its card, in every state; and what a pointer over them brings up.
#[test]
#[ignore = "writes a survey"]
fn survey_of_the_card() {
    let _restore = theme::RestoreDefaultTheme;
    let count = markets().len();
    for (facts, size) in [
        (false, Vec2::new(300.0, 620.0)),
        (true, Vec2::new(420.0, 900.0)),
    ] {
        let mut text = String::new();
        for place in 0..count {
            for state in 0..STATES {
                let item = markets().swap_remove(place);
                let id = item.id;
                let scene = Scene {
                    facts,
                    ..Scene::of(vec![list_of(vec![item])]).quoted(|_| state)
                };
                let light = (place + state) % 2 == 1;
                let mut rig = Rig::new(&scene, size, light);
                rig.settle(1);
                rig.state.select_entry(id);
                rig.settle(3);
                writeln!(text, "== market {place} state {state}").expect("written");
                text += &rig.report();
                if state == (place * 4 + 1) % STATES || place == 21 {
                    rig.save(&format!("card-{facts}-{place}-{state}"));
                }
                if state != (place * 7) % STATES && place != 21 {
                    continue;
                }
                let top = size.y * 0.35;
                let over_row = [30.0, 90.0, 215.0, 234.0, size.x - 40.0]
                    .into_iter()
                    .flat_map(|x| [90.0, 122.0].map(|y| egui::pos2(x, y)));
                let over_card = (0..16).flat_map(|line| {
                    [20.0, 110.0, 200.0]
                        .map(|x| egui::pos2(x, top + line as f32 * (size.y - top) / 16.0))
                });
                for at in over_row.chain(over_card) {
                    rig.frame(vec![Event::PointerMoved(at)]);
                    rig.settle(8);
                    writeln!(text, "= over {at:?}").expect("written");
                    for words in rig.output.as_ref().map(Screen::words).unwrap_or_default() {
                        writeln!(text, "{words:?}").expect("written");
                    }
                }
            }
        }
        write(&format!("card-{facts}"), &text);
    }
}

/// A list with a section, a folded one and an empty one, and a second list.
fn sample_lists() -> Vec<Watchlist> {
    let all = markets();
    let pick = |places: &[usize]| -> Vec<WatchlistInstrument> {
        places.iter().map(|place| all[*place].clone()).collect()
    };
    let mut first = list_of(pick(&[0, 21, 23]));
    first.is_favorites = true;
    let stocks = first.add_section("Alts", None).expect("section").id;
    for item in pick(&[41, 43, 52]) {
        first.add(item, Some(stocks)).expect("added");
    }
    let folded = first.add_section("Folded", None).expect("section").id;
    for item in pick(&[5]) {
        first.add(item, Some(folded)).expect("added");
    }
    first.set_section_collapsed(folded, true).expect("folded");
    first.add_section("Empty", None).expect("section");
    let mut second = Watchlist::new("A second list with quite a long name");
    for item in pick(&[21, 30]) {
        second.add(item, None).expect("added");
    }
    vec![first, second]
}

/// Takes `path` on a fresh sidebar, writes what came of its last step, and goes on with every
/// button that step brought up.
fn explore(
    scene: &Scene,
    begin: fn(&mut Rig),
    light: bool,
    name: &str,
    path: &[Step],
    text: &mut String,
) {
    const DEEPEST: usize = 4;
    let size = Vec2::new(640.0, 720.0);
    let mut rig = Rig::new(scene, size, light);
    rig.settle(2);
    begin(&mut rig);
    rig.settle(2);
    let mut before = rig.nodes.clone();
    for step in path {
        before.clone_from(&rig.nodes);
        rig.report();
        rig.take(step);
    }
    writeln!(text, "== {name} {path:?}").expect("written");
    *text += &rig.report();
    let found: Vec<(String, usize)> = {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        rig.nodes
            .iter()
            .map(|node| {
                let nth = seen.entry(&node.label).or_default();
                *nth += 1;
                (node, *nth - 1)
            })
            .filter(|(node, nth)| {
                let known = before.iter().filter(|old| old.label == node.label).count();
                node.role == "Button" && *nth >= known
            })
            .map(|(node, nth)| (node.label.clone(), nth))
            .collect()
    };
    let pictured = text.matches("\n== ").count();
    rig.save(&format!("menu-{name}-{light}-{pictured}"));
    // Opened in this frame and over others: Escape and a click elsewhere leave it.
    if !found.is_empty() {
        rig.key(egui::Key::Escape);
        writeln!(text, "= after Escape").expect("written");
        *text += &rig.report();
    }
    if path.len() >= DEEPEST {
        return;
    }
    for (label, nth) in found {
        let mut next = path.to_vec();
        next.push(Step::Click(label, nth));
        explore(scene, begin, light, name, &next, text);
    }
}

#[test]
#[ignore = "writes a survey"]
fn survey_of_the_menus() {
    let _restore = theme::RestoreDefaultTheme;
    let click = |label: &str| Step::Click(label.to_owned(), 0);
    let right = |label: &str| Step::RightClick(label.to_owned());
    let plain = Scene::of(sample_lists()).quoted(|place| place + 1);
    let mut sorted = sample_lists();
    sorted.swap(0, 1);
    sorted[0].display = WatchlistDisplaySettings {
        columns: WatchlistColumn::ALL.to_vec(),
        sort: WatchlistSort {
            key: WatchlistSortKey::Symbol,
            ascending: false,
        },
        shows_description: false,
        shows_chart: false,
        symbol_display: WatchlistSymbolDisplay::Ticker,
    };
    let sorted = Scene::of(sorted).quoted(|place| place + 1);
    let failed = Scene {
        load_failed: true,
        ..Scene::of(Vec::new())
    };
    let failed_with_lists = Scene {
        load_failed: true,
        error: Some(WatchlistNotice::new("Couldn’t Save", "The disk is full")),
        ..Scene::of(sample_lists())
    };
    let nothing = Scene::of(Vec::new());
    let empty = Scene::of(vec![Watchlist::new("Nothing here")]);
    let spoken = |item: &WatchlistInstrument| {
        let source = item.instrument.source;
        let symbol = &item.instrument.symbol;
        if item.card.is_some() {
            format!("{} {}", item.shown_name(), item.label)
        } else if source.is_opaque(symbol) {
            format!("{} {}", item.shown_name(), source.display_name())
        } else {
            let slug = source.watchlist_slug();
            format!("{} {slug}:{symbol}", item.shown_name())
        }
    };
    type Begin = fn(&mut Rig);
    let rest: Begin = |_| {};
    let tiles: Begin = |rig| rig.state.set_shows_heatmap(true);
    let filtered: Begin = |rig| {
        rig.take(&Step::Click("Filter this watchlist".to_owned(), 0));
        rig.frame(vec![Event::Text("zzz".to_owned())]);
    };
    // Each walk, drawn by as many threads as there are cores to spare: together they take most of
    // an hour of one.
    let mut walks: Vec<(&str, &Scene, Begin, bool, Vec<Step>)> = Vec::new();
    for light in [false, true] {
        for (name, scene, begin) in [
            ("plain", &plain, rest),
            ("tiles", &plain, tiles),
            ("sorted", &sorted, rest),
        ] {
            let list = &scene.lists[0];
            let mut starts = vec![
                click("Watchlist options"),
                click(&format!("Watchlist: {}", list.name)),
                click("Add Symbol"),
                click("Filter this watchlist"),
                click(if name == "tiles" {
                    "Show as list"
                } else {
                    "Show as heatmap"
                }),
            ];
            for item in list.instruments() {
                if item.instrument.symbol == "BTC/USD" {
                    continue;
                }
                starts.push(right(&spoken(item)));
                if name != "tiles" {
                    starts.push(click(&format!("Actions for {}", item.shown_name())));
                }
                starts.push(click(&spoken(item)));
            }
            for heading in ["Alts section, 3 symbols", "Folded section, 1 symbol"] {
                if list.sections().next().is_some() {
                    starts.push(right(heading));
                    starts.push(click(heading));
                }
            }
            for start in starts {
                walks.push((name, scene, begin, light, vec![start]));
            }
        }
        for (name, scene, begin) in [
            ("failed", &failed, rest),
            ("nothing", &nothing, rest),
            ("empty", &empty, rest),
            ("unmatched", &plain, filtered),
        ] {
            walks.push((name, scene, begin, light, Vec::new()));
        }
        let start = click("Watchlist: Watchlists");
        walks.push(("nothing", &nothing, rest, light, vec![start]));
        let start = click("Add Symbol");
        walks.push(("notice", &failed_with_lists, rest, light, vec![start]));
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let _restore = theme::RestoreDefaultTheme;
                while let Some((place, walk)) = {
                    let place = next.fetch_add(1, Ordering::Relaxed);
                    walks.get(place).map(|walk| (place, walk))
                } {
                    let (name, scene, begin, light, path) = walk;
                    let (name, mut text) = (format!("{place}-{name}"), String::new());
                    explore(scene, *begin, *light, &name, path, &mut text);
                    write(&format!("menus-{name}"), &text);
                }
            });
        }
    });
}

/// Names typed into every prompt, symbols pasted, files read, keys on rows, and every drag.
#[test]
#[ignore = "writes a survey"]
fn survey_of_typing_and_dragging() {
    let _restore = theme::RestoreDefaultTheme;
    let click = |label: &str| Step::Click(label.to_owned(), 0);
    let size = Vec2::new(640.0, 720.0);
    let scene = Scene::of(sample_lists()).quoted(|place| place + 1);
    let mut text = String::new();
    let title = format!("Watchlist: {}", scene.lists[0].name);
    for path in [
        vec![click(&title), click("Create New Watchlist…")],
        vec![click(&title), click("Rename Watchlist…")],
        vec![click(&title), click("Make a Copy…")],
        vec![click("Watchlist options"), click("Add Section…")],
        vec![
            Step::RightClick("Alts section, 3 symbols".to_owned()),
            click("Rename Section…"),
        ],
        vec![
            Step::RightClick("BTCUSDT BINANCE:BTCUSDT".to_owned()),
            click("Add to Watchlist"),
            click("New Watchlist…"),
        ],
    ] {
        for (typed, last) in [
            ("  A new name ", egui::Key::Enter),
            (" ", egui::Key::Enter),
            (&"long ".repeat(60), egui::Key::Enter),
            ("gone", egui::Key::Escape),
        ] {
            let mut rig = Rig::new(&scene, size, false);
            rig.settle(2);
            for step in &path {
                rig.take(step);
            }
            rig.report();
            rig.frame(vec![Event::Text(typed.to_owned())]);
            rig.settle(1);
            writeln!(text, "== typed {typed:?} after {path:?}").expect("written");
            text += &rig.report();
            rig.key(last);
            text += &rig.report();
        }
    }

    // The import sheet, with a file that is read, refused and not chosen, and with a report.
    let import = [click("Watchlist options"), click("Import Symbols…")];
    for answer in [
        Ok(Some("BINANCE:BTCUSDT\nKRAKEN:BTC/USD\n".to_owned())),
        Ok(None),
        Err("The file could not be read".to_owned()),
    ] {
        let mut rig = Rig::new(&scene, size, false);
        rig.settle(2);
        for step in &import {
            rig.take(step);
        }
        rig.take(&click("Open File…"));
        let (send, receive) = mpsc::channel();
        rig.state.read_import_file(Pending::from_receiver(receive));
        rig.settle(2);
        writeln!(text, "== file {answer:?}").expect("written");
        text += &rig.report();
        send.send(answer.clone()).expect("sent");
        rig.settle(3);
        text += &rig.report();
        rig.save(&format!("import-{}", answer.is_ok()));
        rig.take(&click("Import"));
        text += &rig.report();
        rig.key(egui::Key::Escape);
        text += &rig.report();
        for step in &import {
            rig.take(step);
        }
        writeln!(text, "= again").expect("written");
        text += &rig.report();
    }
    for skipped in [0, 3, 40] {
        let reported = Scene {
            report: Some(ImportReport {
                added: 4,
                duplicates: 1,
                sections_added: 2,
                skipped: (0..skipped)
                    .map(|line| Skipped {
                        line: line + 1,
                        text: format!("NOPE:{line}"),
                        reason: "Unknown source".into(),
                    })
                    .collect(),
                ..ImportReport::default()
            }),
            ..Scene::of(sample_lists())
        };
        for light in [false, true] {
            let mut rig = Rig::new(&reported, size, light);
            rig.settle(2);
            for step in &import {
                rig.take(step);
            }
            writeln!(text, "== report {skipped}").expect("written");
            text += &rig.report();
            rig.save(&format!("report-{skipped}-{light}"));
            rig.take(&click("Done"));
            text += &rig.report();
        }
    }

    // Keys on a picked row, and in the filter.
    for key in [egui::Key::Enter, egui::Key::Delete, egui::Key::Backspace] {
        for heatmap in [false, true] {
            let mut rig = Rig::new(&scene, size, false);
            rig.state.set_shows_heatmap(heatmap);
            rig.settle(2);
            rig.take(&click("BTCUSDT BINANCE:BTCUSDT"));
            rig.report();
            rig.key(key);
            writeln!(text, "== {key:?} on tiles {heatmap}").expect("written");
            text += &rig.report();
            rig.take(&click("Filter this watchlist"));
            rig.frame(vec![Event::Text("aapl".to_owned())]);
            rig.key(key);
            writeln!(text, "= in the filter").expect("written");
            text += &rig.report();
            rig.key(egui::Key::Escape);
            text += &rig.report();
        }
    }

    // A click along the column titles.
    let mut lists = sample_lists();
    lists[0].display.columns = WatchlistColumn::ALL.to_vec();
    let titled = Scene::of(lists).quoted(|place| place + 1);
    let width = style::minimum_panel_width(&titled.lists[0].display);
    let mut rig = Rig::new(&titled, Vec2::new(width, size.y), false);
    rig.settle(2);
    let mut x = 4.0;
    while x < width {
        rig.report();
        rig.press(egui::pos2(x, 56.0), PointerButton::Primary);
        writeln!(text, "== title at {x}").expect("written");
        text += &rig.report();
        x += 12.0;
    }

    for (name, prepare) in [("manual", 0), ("sorted", 1), ("filtered", 2)] {
        let mut lists = sample_lists();
        if prepare == 1 {
            lists[0].display.sort = WatchlistSort {
                key: WatchlistSortKey::Symbol,
                ascending: true,
            };
        }
        let scene = Scene::of(lists).quoted(|place| place + 1);
        let mut first = Rig::new(&scene, size, false);
        let begin = |rig: &mut Rig| {
            rig.state.set_shows_detail(false);
            rig.settle(2);
            if prepare == 2 {
                rig.take(&Step::Click("Filter this watchlist".to_owned(), 0));
                rig.frame(vec![Event::Text("a".to_owned())]);
                rig.settle(2);
            }
        };
        begin(&mut first);
        let rows: Vec<Node> = first
            .nodes
            .iter()
            .filter(|node| node.rect.width() > 500.0 && node.rect.top() > 60.0)
            .filter(|node| node.role == "Button")
            .cloned()
            .collect();
        assert!(rows.len() > 2, "{name}: {rows:?}");
        let end = rows.last().expect("a row").rect.bottom() + 60.0;
        for row in &rows {
            let from = egui::pos2(200.0, row.rect.center().y);
            let mut y = rows[0].rect.top() - 5.0;
            let mut stop = 0;
            while y < end {
                let mut rig = Rig::new(&scene, size, stop % 2 == 1);
                begin(&mut rig);
                rig.report();
                rig.frame(vec![Event::PointerMoved(from)]);
                rig.frame(vec![pointer(from, PointerButton::Primary, true)]);
                let to = egui::pos2(210.0, y);
                rig.frame(vec![Event::PointerMoved(from.lerp(to, 0.5))]);
                rig.frame(vec![Event::PointerMoved(to)]);
                rig.settle(1);
                writeln!(text, "== {name} drag {:?} to {y}", row.label).expect("written");
                text += &rig.report();
                if stop % 7 == 3 {
                    let place = text.matches("\n== ").count();
                    rig.save(&format!("drag-{name}-{place}"));
                }
                rig.frame(vec![pointer(to, PointerButton::Primary, false)]);
                rig.settle(1);
                text += &rig.report();
                y += 21.0;
                stop += 1;
            }
        }
    }
    write("typing", &text);
}
