//! Pictures of what the pages and sheets look like while they are used: under the pointer, with
//! the values hidden, with something typed or wrong. `gallery_tests` has them at rest. Run by hand:
//! `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib portfolio_gallery -- --ignored`.

use super::gallery_tests::{NOW, history, holding, holdings, ledger};
use crate::model::portfolio::editor::Category;
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::model::portfolio::statistics::PortfolioHistoryRange;
use crate::model::portfolio::{
    Portfolio, PortfolioAsset, PortfolioCurrency, PortfolioHolding, PortfolioHoldingsSort,
    PortfolioSnapshot, PortfolioTransaction,
};
use crate::ui::kit::focus::testing::key;
use crate::ui::portfolio::asset_detail::{self, AssetDetailInput, AssetDetailState};
use crate::ui::portfolio::holdings::{self, HoldingsInput, HoldingsState};
use crate::ui::portfolio::overview::{self, OverviewInput, OverviewState, PriceStatus};
use crate::ui::portfolio::sheets::{self, CreateState, ManageInput, ManageRow, ManageState};
use crate::ui::portfolio::transaction_editor::{self, EditorMode, TransactionEditorState};
use crate::ui::render_tests::{Clicker, gallery_dir};
use crate::ui::theme;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Ui, Vec2, pos2, vec2};

/// Draws `name` in both themes: `make` starts its state, `body` draws it, `act` uses it.
fn scene<S>(
    name: &str,
    size: Vec2,
    make: impl Fn() -> S,
    body: impl Fn(&mut Ui, &mut S),
    act: impl Fn(&mut Clicker, &mut dyn FnMut(&mut Ui)),
) {
    let _theme = theme::RestoreDefaultTheme;
    for (theme_name, app_theme) in [
        ("dark", theme::AppTheme::Dark),
        ("light", theme::AppTheme::Light),
    ] {
        let mut clicker = Clicker::new(size);
        egui_extras::install_image_loaders(&clicker.context());
        theme::apply(&clicker.context(), app_theme);
        let mut state = make();
        let mut draw = |ui: &mut Ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, theme::background());
            body(ui, &mut state);
        };
        // A sheet finds its height over its first frames.
        for _ in 0..12 {
            clicker.frame(Vec::new(), &mut draw);
        }
        act(&mut clicker, &mut draw);
        for _ in 0..8 {
            clicker.frame(Vec::new(), &mut draw);
        }
        clicker.save(&format!("{name}-{theme_name}"), &mut draw);
    }
}

fn hover(at: Pos2) -> impl Fn(&mut Clicker, &mut dyn FnMut(&mut Ui)) {
    move |clicker, mut body| clicker.frame(vec![Event::PointerMoved(at)], &mut body)
}

fn rest(_: &mut Clicker, _: &mut dyn FnMut(&mut Ui)) {}

fn topmost(clicker: &Clicker, text: &str) -> Pos2 {
    clicker
        .rects_of(text)
        .last()
        .unwrap_or_else(|| panic!("{text:?} is not in {:?}", clicker.words()))
        .center()
}

fn type_over(clicker: &mut Clicker, mut body: &mut dyn FnMut(&mut Ui), text: &str) {
    clicker.frame(vec![key(Key::A, Modifiers::COMMAND)], &mut body);
    clicker.frame(vec![Event::Text(text.into())], &mut body);
}

fn dollars(privacy: bool) -> PortfolioValueFormatter {
    PortfolioValueFormatter::new(PortfolioCurrency::Usd, privacy)
}

fn subtitle(asset: &PortfolioAsset) -> String {
    asset.name.clone()
}

/// Enough holdings for the "Other" slice and a scrolling legend.
fn many_holdings() -> Vec<PortfolioHolding> {
    (0..13)
        .map(|index| {
            let value = 1_300.0 - f64::from(index) * 100.0;
            holding(
                &format!("COIN{index}"),
                &format!("Invented Coin {index}"),
                value,
                900.0,
                value / 9_100.0,
            )
        })
        .collect()
}

/// A value that falls under what was put in and climbs back over it.
fn crossing() -> Vec<PortfolioSnapshot> {
    let mut points = history();
    for (index, point) in points.iter_mut().enumerate() {
        point.net_contributions = if index < 30 { 11_000.0 } else { 14_200.0 };
    }
    points
}

/// The Overview over `held` and `history`, in `range`.
fn page(
    ui: &mut Ui,
    state: &mut OverviewState,
    held: &[PortfolioHolding],
    history: &[PortfolioSnapshot],
    (privacy, price_status): (bool, PriceStatus),
) {
    overview::show_overview(
        ui,
        state,
        &OverviewInput {
            portfolio_name: None,
            holdings: held,
            history,
            unpriced: &[],
            total_value: held.iter().filter_map(|h| h.current_value).sum(),
            net_contributions: history.last().map_or(0.0, |point| point.net_contributions),
            formatter: dollars(privacy),
            subtitle: &subtitle,
            market_value_caption: "Live market value",
            price_status,
            is_loading_initial: false,
            is_loading_history: history.is_empty(),
            now_ms: NOW,
            utc_offset_secs: 7_200,
        },
    );
}

fn in_range(range: PortfolioHistoryRange) -> impl Fn() -> OverviewState {
    move || {
        let mut state = OverviewState::default();
        state.range = range;
        state
    }
}

#[test]
#[ignore = "writes PNGs for a person to look at"]
fn portfolio_gallery_overview_states() {
    if gallery_dir().is_none() {
        return;
    }
    let size = vec2(1100.0, 1000.0);
    let live = (false, PriceStatus::Live);
    // Every range with the pointer on the chart: near its left edge, in the middle, at the end.
    for (index, range) in PortfolioHistoryRange::ALL.into_iter().enumerate() {
        for (place, x) in [("left", 46.0), ("middle", 300.0), ("right", 560.0)] {
            scene(
                &format!("portfolio-overview-hover-range{index}-{place}"),
                size,
                in_range(range),
                |ui, state| page(ui, state, &holdings(), &crossing(), live),
                hover(pos2(x, 430.0)),
            );
        }
    }
    let all = || in_range(PortfolioHistoryRange::All)();
    // The donut's ring, its legend, a range that is not chosen, and a row of Top Holdings.
    for (name, at) in [
        ("ring", pos2(872.0, 465.0)),
        ("ring-other", pos2(795.0, 388.0)),
        ("legend", pos2(960.0, 465.0)),
        ("range", pos2(500.0, 288.0)),
        ("row", pos2(300.0, 720.0)),
    ] {
        for (kind, held) in [("few", holdings()), ("many", many_holdings())] {
            scene(
                &format!("portfolio-overview-hover-{name}-{kind}"),
                size,
                all,
                |ui, state| page(ui, state, &held, &history(), live),
                hover(at),
            );
        }
    }
    for (width, size) in [
        ("1100", size),
        ("760", vec2(760.0, 1100.0)),
        ("420", vec2(420.0, 1700.0)),
    ] {
        scene(
            &format!("portfolio-overview-private-{width}"),
            size,
            all,
            |ui, state| {
                page(
                    ui,
                    state,
                    &holdings(),
                    &history(),
                    (true, PriceStatus::Live),
                )
            },
            rest,
        );
        scene(
            &format!("portfolio-overview-crossing-{width}"),
            size,
            all,
            |ui, state| page(ui, state, &many_holdings(), &crossing(), live),
            rest,
        );
    }
    for (name, status) in [
        ("cached", PriceStatus::Cached),
        ("partial", PriceStatus::Partial),
        ("unavailable", PriceStatus::Unavailable),
    ] {
        scene(
            &format!("portfolio-overview-status-{name}"),
            size,
            all,
            |ui, state| page(ui, state, &holdings()[..1], &[], (false, status)),
            rest,
        );
    }
    // A day old, and flat: one point and today's.
    let one = [PortfolioSnapshot {
        value: 15_580.5,
        ..history()[119].clone()
    }];
    scene(
        "portfolio-overview-one-day",
        size,
        all,
        |ui, state| page(ui, state, &holdings(), &one, live),
        rest,
    );
}

fn holdings_page(
    ui: &mut Ui,
    state: &mut HoldingsState,
    held: &[PortfolioHolding],
    privacy: bool,
    is_loading: bool,
) {
    holdings::show(
        ui,
        state,
        &HoldingsInput {
            holdings: held,
            saved_sort: PortfolioHoldingsSort::CurrentValue,
            formatter: dollars(privacy),
            is_loading,
            subtitle: &subtitle,
        },
    );
}

#[test]
#[ignore = "writes PNGs for a person to look at"]
fn portfolio_gallery_holdings_states() {
    if gallery_dir().is_none() {
        return;
    }
    let mut held = holdings();
    held[1].current_price = None;
    held[1].previous_day_price = None;
    held[1].current_value = None;
    held[1].unrealized_pnl = None;
    held[2].cost_basis = 0.0;
    held[3].allocation = 0.0;
    for (width, size) in [("1100", vec2(1100.0, 640.0)), ("420", vec2(420.0, 640.0))] {
        for (name, privacy, loading) in [
            ("open", false, false),
            ("private", true, false),
            ("loading", false, true),
        ] {
            scene(
                &format!("portfolio-holdings-{name}-{width}"),
                size,
                HoldingsState::default,
                |ui, state| holdings_page(ui, state, &held, privacy, loading),
                rest,
            );
        }
    }
    let size = vec2(1100.0, 640.0);
    scene(
        "portfolio-holdings-many",
        size,
        HoldingsState::default,
        |ui, state| holdings_page(ui, state, &many_holdings(), false, false),
        rest,
    );
    // None priced: no profit to tell and nothing to divide.
    let mut unpriced = holdings();
    for holding in &mut unpriced {
        holding.current_value = None;
        holding.current_price = None;
        holding.unrealized_pnl = None;
        holding.allocation = 0.0;
    }
    scene(
        "portfolio-holdings-none-priced",
        size,
        HoldingsState::default,
        |ui, state| holdings_page(ui, state, &unpriced, false, false),
        rest,
    );
    scene(
        "portfolio-holdings-selected",
        size,
        HoldingsState::default,
        |ui, state| holdings_page(ui, state, &held, false, false),
        |clicker, mut body| clicker.click_at(topmost(clicker, "SOL"), &mut body),
    );
    scene(
        "portfolio-holdings-menu",
        size,
        HoldingsState::default,
        |ui, state| holdings_page(ui, state, &held, false, false),
        |clicker, mut body| clicker.click("Actions for SOL", &mut body),
    );
}

/// The editor on the `index`th transaction of the ledger, with `change` made to its state.
fn editor(
    mode: EditorMode,
    index: usize,
    market: Option<f64>,
    change: impl Fn(&mut TransactionEditorState),
) -> TransactionEditorState {
    let mut transaction: PortfolioTransaction = ledger()[index].clone();
    if mode == EditorMode::New {
        transaction.quantity = 0.0;
        transaction.price = None;
    }
    let mut state = TransactionEditorState::new(mode, transaction, 0);
    if let Some(price) = market {
        state.set_market_price(price);
    }
    change(&mut state);
    state
}

#[test]
#[ignore = "writes PNGs for a person to look at"]
fn portfolio_gallery_editor_states() {
    use EditorMode::{Duplicate, Edit, New};
    if gallery_dir().is_none() {
        return;
    }
    let draw = |ui: &mut Ui, state: &mut TransactionEditorState| {
        transaction_editor::show(ui.ctx(), state);
    };
    let size = vec2(700.0, 900.0);
    scene(
        "portfolio-editor-new",
        size,
        || editor(New, 0, None, |_| {}),
        draw,
        rest,
    );
    scene(
        "portfolio-editor-new-priced",
        size,
        || editor(New, 0, Some(31_450.0), |_| {}),
        draw,
        rest,
    );
    for (name, category) in [
        ("transfer", Category::Transfer),
        ("income", Category::Income),
        ("other", Category::Other),
    ] {
        scene(
            &format!("portfolio-editor-{name}-kinds"),
            size,
            || editor(Duplicate, 0, None, |state| state.draft.select(category)),
            draw,
            rest,
        );
    }
    scene(
        "portfolio-editor-wrong",
        size,
        || {
            editor(Edit, 0, Some(10.0), |state| {
                state.draft.quantity_text = "none".into();
                state.draft.set_price("-4");
                state.draft.fee_text = "x".into();
                state.draft.date_text = "yesterday".into();
            })
        },
        draw,
        rest,
    );
    scene(
        "portfolio-editor-wrong-total",
        size,
        || editor(Edit, 0, None, |state| state.draft.set_total("lots")),
        draw,
        rest,
    );
    scene(
        "portfolio-editor-refused",
        size,
        || editor(Edit, 2, None, |_| {}),
        // Set on every frame: what is not the draft's own change keeps the message.
        |ui, state: &mut TransactionEditorState| {
            state.failed("The sell exceeds the holding on Mar 8, 2024.");
            transaction_editor::show(ui.ctx(), state);
        },
        rest,
    );
    for (name, text) in [
        ("price", "31,200.00"),
        ("notes", "Weekly DCA"),
        ("market", "Market"),
    ] {
        scene(
            &format!("portfolio-editor-click-{name}"),
            size,
            || editor(Edit, 0, Some(31_450.0), |_| {}),
            draw,
            |clicker, mut body| clicker.click_at(topmost(clicker, text), &mut body),
        );
    }
    scene(
        "portfolio-editor-calendar",
        size,
        || editor(Edit, 0, None, |_| {}),
        draw,
        |clicker, mut body| {
            let field = topmost(clicker, "Date & time") + vec2(0.0, 30.0);
            clicker.click_at(field, &mut body);
        },
    );
    scene(
        "portfolio-editor-short",
        vec2(520.0, 420.0),
        || editor(Edit, 0, Some(31_450.0), |_| {}),
        draw,
        rest,
    );
}

#[test]
#[ignore = "writes PNGs for a person to look at"]
fn portfolio_gallery_asset_detail_states() {
    if gallery_dir().is_none() {
        return;
    }
    let size = vec2(1000.0, 800.0);
    let mut held = holdings().remove(1);
    held.realized_pnl = -120.0;
    let transactions = ledger();
    let rows: Vec<&PortfolioTransaction> = transactions.iter().take(4).collect();
    let price_of = |transaction: &PortfolioTransaction| transaction.price;
    for (name, privacy, at) in [
        ("private", true, pos2(10.0, 10.0)),
        ("hover", false, pos2(400.0, 520.0)),
    ] {
        scene(
            &format!("portfolio-detail-{name}"),
            size,
            AssetDetailState::default,
            |ui, state| {
                asset_detail::show(
                    ui.ctx(),
                    state,
                    &AssetDetailInput {
                        holding: Some(&held),
                        asset: Some(&held.asset),
                        subtitle: "Ethereum",
                        transactions: &rows,
                        price_of: &price_of,
                        formatter: dollars(privacy),
                        utc_offset_secs: 0,
                    },
                );
            },
            hover(at),
        );
    }
}

/// What a picture's hand does before it is taken: it has the screen, and what the screen draws.
type Act<'a> = &'a dyn Fn(&mut Clicker, &mut dyn FnMut(&mut Ui));

#[test]
#[ignore = "writes PNGs for a person to look at"]
fn portfolio_gallery_manage_states() {
    if gallery_dir().is_none() {
        return;
    }
    let size = vec2(900.0, 780.0);
    let mut portfolios = [
        Portfolio::new(1, "Main", 0),
        Portfolio::new(2, "A portfolio with a rather long name", 0),
        Portfolio::new(3, "DeFi", 0),
    ];
    // Both badges on one row, beside a name that needs the room.
    portfolios[1].is_archived = true;
    let rows: Vec<ManageRow> = portfolios
        .iter()
        .map(|portfolio| ManageRow {
            portfolio,
            transactions: 1_234,
            assets: 1,
        })
        .collect();
    let draw = |ui: &mut Ui, state: &mut ManageState| {
        let input = ManageInput {
            rows: &rows,
            current: Some(2),
        };
        sheets::show_manage(ui.ctx(), state, &input);
    };
    let manage = |name: &str, act: Act<'_>| {
        scene(
            &format!("portfolio-manage-{name}"),
            size,
            ManageState::default,
            draw,
            act,
        );
    };
    manage("badges", &rest);
    manage("hover-name", &|clicker, mut body| {
        let name = topmost(clicker, "Main");
        clicker.frame(vec![Event::PointerMoved(name)], &mut body);
    });
    manage("hover-grip", &|clicker, mut body| {
        let grip = clicker.rects_of("USD")[0].center() - vec2(35.0, 0.0);
        clicker.frame(vec![Event::PointerMoved(grip)], &mut body);
    });
    manage("renaming", &|clicker, mut body| {
        clicker.click_at(topmost(clicker, "Main"), &mut body);
    });
    manage("clash", &|clicker, mut body| {
        clicker.click_at(topmost(clicker, "Main"), &mut body);
        type_over(clicker, &mut body, "defi");
    });
    manage("delete", &|clicker, mut body| {
        let trash = clicker.rect_of("Delete portfolio").center();
        // Three rows have the same button: always the topmost one.
        let first = clicker.rects_of("USD")[0].center().y;
        clicker.click_at(pos2(trash.x, first), &mut body);
    });
    for (name, down) in [("drag", 1.6), ("drag-end", 2.6)] {
        manage(name, &|clicker, mut body| {
            let codes = clicker.rects_of("USD");
            let pitch = codes[1].center().y - codes[0].center().y;
            let grip = codes[0].center() - vec2(35.0, 0.0);
            clicker.frame(vec![Event::PointerMoved(grip)], &mut body);
            clicker.frame(
                vec![Event::PointerButton {
                    pos: grip,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }],
                &mut body,
            );
            for step in 1..=4 {
                let at = grip + vec2(0.0, pitch * down * step as f32 / 4.0);
                clicker.frame(vec![Event::PointerMoved(at)], &mut body);
            }
        });
    }
}

#[test]
#[ignore = "writes PNGs for a person to look at"]
fn portfolio_gallery_create_states() {
    if gallery_dir().is_none() {
        return;
    }
    let existing = ["Main".to_owned()];
    let create = |name: &str, act: Act<'_>| {
        scene(
            &format!("portfolio-create-{name}"),
            vec2(800.0, 820.0),
            CreateState::default,
            |ui, state| {
                sheets::show_create(ui.ctx(), state, &existing);
            },
            act,
        );
    };
    create("typed", &|clicker, mut body| {
        type_over(clicker, &mut body, "Savings");
    });
    create("hover-tile", &|clicker, mut body| {
        let tile = clicker.rect_of("GBP, British Pound").center();
        clicker.frame(vec![Event::PointerMoved(tile)], &mut body);
    });
    create("chosen-tile", &|clicker, mut body| {
        clicker.click("JPY, Japanese Yen", &mut body);
    });
    // The keyboard goes from the name to the first tile and on.
    create("focused-tile", &|clicker, mut body| {
        // A sheet finds its height over its first frames.
        for _ in 0..12 {
            clicker.frame(vec![key(Key::Tab, Modifiers::NONE)], &mut body);
        }
    });
}
