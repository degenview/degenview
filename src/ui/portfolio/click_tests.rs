//! The portfolio sheets clicked through: what each control of the transaction editor, "New
//! Portfolio" and "Manage Portfolios" does to what is being entered, and what the sheet asks for.

use crate::model::portfolio::{
    Portfolio, PortfolioAsset, PortfolioCurrency, PortfolioSource, PortfolioTransaction,
    PortfolioTransactionType,
};
use crate::ui::kit::focus::testing::key;
use crate::ui::portfolio::sheets::{
    self, CreateOutcome, CreateState, ManageAction, ManageInput, ManageRow, ManageState,
};
use crate::ui::portfolio::transaction_editor::{
    self, EditorMode, TransactionEditorOutcome, TransactionEditorState,
};
use crate::ui::render_tests::Clicker;
use degenview_market_core::DataSource;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use std::collections::HashMap;

/// Where the topmost text reading `text` is: a dialog over a sheet is painted after it.
fn topmost(clicker: &Clicker, text: &str) -> Pos2 {
    clicker
        .rects_of(text)
        .last()
        .unwrap_or_else(|| panic!("{text:?} is not in {:?}", clicker.words()))
        .center()
}

fn shows(clicker: &Clicker, text: &str) -> bool {
    clicker.words().iter().any(|word| word == text)
}

// MARK: Transaction editor

/// The editor on its own, and the outcomes it gave.
struct Editor {
    clicker: Clicker,
    state: TransactionEditorState,
    outcomes: Vec<TransactionEditorOutcome>,
}

impl Editor {
    fn open(mode: EditorMode, quantity: f64, price: Option<f64>, market: Option<f64>) -> Self {
        let transaction = PortfolioTransaction {
            id: 5,
            portfolio_id: 1,
            asset: PortfolioAsset {
                key: "Binance:BTCUSDT".into(),
                symbol: "BTC/USDT".into(),
                name: "Bitcoin".into(),
                source: DataSource::Binance,
                quote_currency: PortfolioCurrency::Usd,
                metadata: HashMap::new(),
            },
            kind: PortfolioTransactionType::Buy,
            quantity,
            price,
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: 1_709_649_000_000,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 1,
            updated_at: 1,
        };
        let mut state = TransactionEditorState::new(mode, transaction, 0);
        if let Some(price) = market {
            state.set_market_price(price);
        }
        let clicker = Clicker::new(vec2(700.0, 900.0));
        egui_extras::install_image_loaders(&clicker.context());
        let mut editor = Self {
            clicker,
            state,
            outcomes: Vec::new(),
        };
        editor.settle();
        editor
    }

    fn frame(&mut self, events: Vec<Event>) {
        let (state, outcomes) = (&mut self.state, &mut self.outcomes);
        self.clicker.frame(events, &mut |ui| {
            outcomes.extend(transaction_editor::show(ui.ctx(), state));
        });
    }

    /// Draws until the sheet stands still: it finds its height over its first frames.
    fn settle(&mut self) {
        for _ in 0..12 {
            self.frame(Vec::new());
        }
    }

    fn click_at(&mut self, at: Pos2) {
        let (state, outcomes) = (&mut self.state, &mut self.outcomes);
        self.clicker.click_at(at, &mut |ui| {
            outcomes.extend(transaction_editor::show(ui.ctx(), state));
        });
    }

    fn press(&mut self, text: &str) {
        self.click_at(topmost(&self.clicker, text));
    }

    fn type_over(&mut self, text: &str) {
        self.frame(vec![key(Key::A, Modifiers::COMMAND)]);
        self.frame(vec![Event::Text(text.into())]);
        self.settle();
    }
}

#[test]
fn a_new_transaction_is_typed_and_saved() {
    let mut editor = Editor::open(EditorMode::New, 0.0, None, Some(100.0));
    editor.type_over("2");
    assert_eq!(editor.state.draft.quantity(), Some(2.0));
    assert_eq!(editor.state.draft.price(), Some(100.0), "the market's");

    // A total typed in moves the price, and a fee and a note come along.
    editor.press("200.00");
    editor.type_over("300");
    assert_eq!(editor.state.draft.price(), Some(150.0));
    // The quantity's field is filled, so the only zero is the fee's hint.
    let fee = topmost(&editor.clicker, "Fee") + vec2(20.0, 30.0);
    editor.click_at(fee);
    editor.type_over("1.5");
    assert_eq!(editor.state.draft.fee(), Some(1.5));
    editor.press("Add a note (optional)");
    editor.type_over("Dip");
    assert!(editor.outcomes.is_empty());
    editor.press("Add Transaction");

    let [TransactionEditorOutcome::Save { transaction, mode }] = editor.outcomes.as_slice() else {
        panic!("one save, not {:?}", editor.outcomes);
    };
    assert_eq!(*mode, EditorMode::New);
    assert_eq!(transaction.quantity, 2.0);
    assert_eq!(transaction.price, Some(150.0));
    assert_eq!(transaction.fee, 1.5);
    assert_eq!(transaction.notes, "Dip");
    assert_eq!(transaction.timestamp, 1_709_649_000_000);
    assert!(editor.state.submitting);
}

#[test]
fn the_type_picker_offers_the_kinds_of_each_group() {
    use PortfolioTransactionType::{
        Adjustment, Airdrop, Fee, Reward, Sell, TransferIn, TransferOut,
    };
    let mut editor = Editor::open(EditorMode::Edit, 1.0, Some(50.0), None);
    for (press, kind) in [
        ("Sell", Sell),
        ("Transfer", TransferIn),
        ("Transfer Out", TransferOut),
        ("Income", Reward),
        ("Airdrop", Airdrop),
        ("Other", Fee),
        ("Adjustment", Adjustment),
    ] {
        editor.press(press);
        assert_eq!(editor.state.draft.kind, kind, "{press}");
    }
}

#[test]
fn the_market_button_fills_the_price_of_an_edit() {
    let mut editor = Editor::open(EditorMode::Edit, 1.0, Some(50.0), Some(120.0));
    assert_eq!(editor.state.draft.price(), Some(50.0));
    editor.press("Market");
    assert_eq!(editor.state.draft.price(), Some(120.0));
    let mut without = Editor::open(EditorMode::Edit, 1.0, Some(50.0), None);
    without.settle();
    assert!(!shows(&without.clicker, "Market"));
}

#[test]
fn a_form_with_a_mistake_cannot_be_saved() {
    let mut editor = Editor::open(EditorMode::Edit, 1.0, Some(50.0), None);
    editor.type_over("none");
    editor.press("Save Changes");
    assert!(editor.outcomes.is_empty());
    editor.type_over("2");
    editor.state.failed("The ledger said no.");
    editor.settle();
    assert!(shows(&editor.clicker, "The ledger said no."));
    editor.press("Cancel");
    assert_eq!(editor.outcomes, [TransactionEditorOutcome::Cancel]);
}

#[test]
fn escape_closes_the_calendar_before_the_editor() {
    let mut editor = Editor::open(EditorMode::Edit, 1.0, Some(50.0), None);
    let date = topmost(&editor.clicker, "Date & time") + vec2(0.0, 30.0);
    editor.click_at(date);
    let open = editor.clicker.words().len();
    editor.frame(vec![key(Key::Escape, Modifiers::NONE)]);
    editor.settle();
    assert!(editor.outcomes.is_empty(), "the calendar took it");
    assert!(editor.clicker.words().len() < open, "the calendar closed");
    editor.frame(vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(editor.outcomes, [TransactionEditorOutcome::Cancel]);
}

// MARK: New portfolio

#[test]
fn a_portfolio_is_named_given_a_currency_and_made() {
    let mut clicker = Clicker::new(vec2(800.0, 820.0));
    let mut state = CreateState::default();
    let mut outcomes = Vec::new();
    let existing = ["Main".to_owned()];
    let mut body = |ui: &mut eframe::egui::Ui| {
        outcomes.extend(sheets::show_create(ui.ctx(), &mut state, &existing));
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    // The name has the keyboard. A taken one is refused by the button and by Return.
    clicker.frame(vec![Event::Text("main".into())], &mut body);
    clicker.frame(Vec::new(), &mut body);
    assert!(shows(
        &clicker,
        "A portfolio with this name already exists."
    ));
    clicker.click_at(topmost(&clicker, "Create Portfolio"), &mut body);
    clicker.click("EUR, Euro", &mut body);
    clicker.click_at(topmost(&clicker, "main"), &mut body);
    clicker.frame(vec![key(Key::A, Modifiers::COMMAND)], &mut body);
    clicker.frame(vec![Event::Text(" Savings ".into())], &mut body);
    clicker.frame(vec![key(Key::Enter, Modifiers::NONE)], &mut body);
    clicker.click_at(topmost(&clicker, "Cancel"), &mut body);
    assert_eq!(
        outcomes,
        [
            CreateOutcome::Create {
                name: "Savings".into(),
                currency: PortfolioCurrency::Eur,
            },
            CreateOutcome::Cancel,
        ]
    );
}

// MARK: Manage portfolios

/// Draws the sheet over `portfolios` for `steps` and returns what it asked for.
fn managing(
    portfolios: &[Portfolio],
    steps: impl FnOnce(&mut Clicker, &mut dyn FnMut(&mut eframe::egui::Ui)),
) -> Vec<ManageAction> {
    let rows: Vec<ManageRow> = portfolios
        .iter()
        .map(|portfolio| ManageRow {
            portfolio,
            transactions: 3,
            assets: 2,
        })
        .collect();
    let mut clicker = Clicker::new(vec2(900.0, 780.0));
    let mut state = ManageState::default();
    let mut actions = Vec::new();
    let mut body = |ui: &mut eframe::egui::Ui| {
        actions.extend(sheets::show_manage(
            ui.ctx(),
            &mut state,
            &ManageInput {
                rows: &rows,
                current: None,
            },
        ));
    };
    for _ in 0..3 {
        clicker.frame(Vec::new(), &mut body);
    }
    steps(&mut clicker, &mut body);
    actions
}

#[test]
fn a_portfolio_is_duplicated_at_once_and_deleted_after_a_question() {
    let main = [Portfolio::new(1, "Main", 0)];
    let actions = managing(&main, |clicker, mut body| {
        clicker.click("Duplicate, including its transactions", &mut body);
        clicker.click("Delete portfolio", &mut body);
        assert!(shows(clicker, "Delete Main?"));
        clicker.click_at(topmost(clicker, "Cancel"), &mut body);
        assert!(!shows(clicker, "Delete Main?"));
        clicker.click("Delete portfolio", &mut body);
        clicker.click_at(topmost(clicker, "Delete Portfolio"), &mut body);
        assert!(!shows(clicker, "Delete Main?"));
        clicker.click_at(topmost(clicker, "New Portfolio\u{2026}"), &mut body);
        clicker.click_at(topmost(clicker, "Done"), &mut body);
    });
    assert_eq!(
        actions,
        [
            ManageAction::Duplicate(1),
            ManageAction::Delete(1),
            ManageAction::New,
            ManageAction::Done,
        ]
    );
}

#[test]
fn a_row_is_dragged_by_its_grip_to_another_place() {
    let portfolios = [
        Portfolio::new(1, "Main", 0),
        Portfolio::new(2, "Growth", 0),
        Portfolio::new(3, "Trading", 0),
    ];
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    // Dropped under the last row, then between its neighbours, where it already is.
    for (rows_down, expected) in [
        (
            2.6,
            vec![ManageAction::Reorder {
                from: vec![0],
                destination: 3,
            }],
        ),
        (0.55, Vec::new()),
    ] {
        let actions = managing(&portfolios, |clicker, mut body| {
            let codes = clicker.rects_of("USD");
            let pitch = codes[1].center().y - codes[0].center().y;
            // The grip is left of the tile the currency code stands on.
            let grip = pos2(codes[0].center().x - 35.0, codes[0].center().y);
            let drop = grip + vec2(0.0, pitch * rows_down);
            clicker.frame(vec![Event::PointerMoved(grip)], &mut body);
            clicker.frame(vec![button(grip, true)], &mut body);
            for step in 1..=4 {
                let at = grip + (drop - grip) * (step as f32 / 4.0);
                clicker.frame(vec![Event::PointerMoved(at)], &mut body);
            }
            clicker.frame(vec![button(drop, false)], &mut body);
            clicker.frame(Vec::new(), &mut body);
        });
        assert_eq!(actions, expected, "dropped {rows_down} rows down");
    }
}

#[test]
fn a_rename_to_a_taken_name_is_refused_and_put_back() {
    let portfolios = [Portfolio::new(1, "Main", 0), Portfolio::new(2, "Growth", 0)];
    let refusal = "Another portfolio already has this name";
    let actions = managing(&portfolios, |clicker, mut body| {
        let mut rename = |clicker: &mut Clicker, from: &str, to: &str| {
            clicker.click_at(topmost(clicker, from), &mut body);
            clicker.frame(vec![key(Key::A, Modifiers::COMMAND)], &mut body);
            clicker.frame(vec![Event::Text(to.into())], &mut body);
            clicker.frame(Vec::new(), &mut body);
            let refused = shows(clicker, refusal);
            clicker.frame(vec![key(Key::Enter, Modifiers::NONE)], &mut body);
            clicker.frame(Vec::new(), &mut body);
            refused
        };
        assert!(rename(clicker, "Main", "growth"));
        assert!(shows(clicker, "Main") && !shows(clicker, refusal));
        assert!(!rename(clicker, "Main", "Savings"));
    });
    // egui may draw the frame that leaves the field twice, and each pass tells of the rename.
    let renamed = ManageAction::Rename {
        id: 1,
        name: "Savings".into(),
    };
    assert!(!actions.is_empty() && actions.iter().all(|action| *action == renamed));
}
