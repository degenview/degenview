//! One asset's position and its transactions, shown as a sheet over the Holdings tab. A pure
//! view: the host resolves the holding and the transactions from the ledger on every frame (so
//! editing or deleting a transaction refreshes the figures in place) and applies the actions.
//! Every amount is in the reporting currency — the same one the Holdings table shows — and says so.

use crate::i18n::tr;
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::model::portfolio::{PortfolioAsset, PortfolioHolding, PortfolioTransaction};
use crate::ui::chart::picker_kit::{art, widgets};
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::kit::sheet;
use crate::ui::kit::sheet_parts::card_background;
use crate::ui::portfolio::blocks::{StatCard, tone_or};
use crate::ui::portfolio::charts;
use crate::ui::portfolio::grid::{self, Col, MENU_RESERVE, Navigation, RowContext, TableSpec};
use crate::ui::portfolio::transactions::{
    paint_date_cell, paint_type_capsule, paint_type_tick, quantity_sign, type_name,
};
use crate::ui::theme;
use eframe::egui::{self, Color32, Id, Pos2, Rect, Sense, Stroke, Vec2};

pub const SIZE: Vec2 = Vec2::new(880.0, 720.0);

pub struct AssetDetailInput<'a> {
    /// None when the transactions net to zero.
    pub holding: Option<&'a PortfolioHolding>,
    /// The asset, from the holding or else from its first transaction.
    pub asset: Option<&'a PortfolioAsset>,
    /// "Bitcoin" or the stored label.
    pub subtitle: &'a str,
    /// This asset's transactions, newest first (`asset_transactions`).
    pub transactions: &'a [&'a PortfolioTransaction],
    /// A transaction's price in the reporting currency; the ledger's own may be in another.
    pub price_of: &'a dyn Fn(&PortfolioTransaction) -> Option<f64>,
    pub formatter: PortfolioValueFormatter,
    pub utc_offset_secs: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssetDetailAction {
    Edit(u64),
    Duplicate(u64),
    /// The host confirms before deleting.
    Delete(u64),
    Close,
}

/// The ledger's transactions in one asset, newest first.
pub fn asset_transactions<'a>(
    ledger: &'a [PortfolioTransaction],
    asset_key: &str,
) -> Vec<&'a PortfolioTransaction> {
    let mut rows: Vec<&PortfolioTransaction> = ledger
        .iter()
        .filter(|transaction| transaction.asset.key == asset_key)
        .collect();
    rows.sort_by_key(|transaction| std::cmp::Reverse(transaction.timestamp));
    rows
}

// MARK: Pure text

pub fn values_note(code: &str) -> String {
    tr!("Values in {currency}", currency = code)
}

pub fn no_position_note() -> &'static str {
    tr!("No open position — the transactions below net to zero.")
}

/// The eight position cards.
pub fn stat_cards<'a>(
    holding: &'a PortfolioHolding,
    f: PortfolioValueFormatter,
) -> Vec<StatCard<'a>> {
    let unavailable = tr!("Unavailable").to_owned();
    vec![
        StatCard::new(
            tr!("Holdings"),
            if f.privacy {
                f.quantity(holding.quantity, Default::default())
            } else {
                format!(
                    "{} {}",
                    f.quantity(holding.quantity, Default::default()),
                    holding.asset.display_ticker()
                )
            },
        ),
        StatCard::new(
            tr!("Current Value"),
            holding
                .current_value
                .map_or(unavailable.clone(), |v| f.money(v)),
        )
        .placeholder(holding.current_value.is_none()),
        StatCard::new(tr!("Average Cost"), f.price(holding.average_cost)),
        StatCard::new(
            tr!("Current Price"),
            holding.current_price.map_or(unavailable, |v| f.price(v)),
        )
        .placeholder(holding.current_price.is_none()),
        StatCard::new(
            tr!("Unrealized P&L"),
            holding
                .unrealized_pnl
                .map_or("—".to_owned(), |v| f.signed_money(v)),
        )
        .tone(f.tone(holding.unrealized_pnl))
        .placeholder(holding.unrealized_pnl.is_none()),
        StatCard::new(tr!("Realized P&L"), f.signed_money(holding.realized_pnl))
            .tone(f.tone(Some(holding.realized_pnl))),
        StatCard::new(
            tr!("Total P&L"),
            holding
                .total_pnl()
                .map_or("—".to_owned(), |v| f.signed_money(v)),
        )
        .tone(f.tone(holding.total_pnl()))
        .caption(holding.pnl_percent().map(|p| f.signed_percent(p, 2)))
        .placeholder(holding.total_pnl().is_none()),
        StatCard::new(tr!("Allocation"), f.percent(holding.allocation, 2)),
    ]
}

// MARK: View

/// What the sheet remembers between frames: the highlighted row and keyboard focus.
#[derive(Debug, Default)]
pub struct AssetDetailState {
    selected: Option<u64>,
    navigation: Navigation,
}

/// Height of one row of the position band.
const BAND_ROW: f32 = 68.0;
/// The line a figure's caption (a percentage) takes, kept free in every cell.
const CAPTION_LINE: f32 = 13.0;
/// Space under the table: a gap, the divider, and the padded Done row.
const FOOTER_HEIGHT: f32 = 16.0 + 1.0 + 14.0 + 28.0 + 14.0;
const ROW_HEIGHT: f32 = 48.0;

const COLUMNS: [Col; 6] = [
    Col::new(130.0, 150.0, false),
    Col::new(112.0, 110.0, false),
    Col::new(80.0, 100.0, true),
    Col::new(84.0, 105.0, true),
    Col::new(84.0, 110.0, true),
    // Row actions sit at the end of the last column, as in the Transactions tab.
    Col::new(100.0, 140.0, false).trailing(MENU_RESERVE),
];

pub fn show(
    ctx: &egui::Context,
    state: &mut AssetDetailState,
    input: &AssetDetailInput,
) -> Vec<AssetDetailAction> {
    let mut actions = Vec::new();
    sheet::show(ctx, Id::unique("portfolio-asset-detail"), SIZE.x, |ui| {
        ui.set_height(SIZE.y);
        ui.add_space(24.0);
        sheet::inset(ui, |ui| {
            header(ui, input);
            ui.add_space(14.0);
            match input.holding {
                Some(holding) => position_band(ui, &stat_cards(holding, input.formatter)),
                None => no_position(ui),
            }
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(kit::text(
                    tr!("Transactions"),
                    kit::size::HEADLINE + 1.0,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                ));
                ui.label(kit::text(
                    input.transactions.len().to_string(),
                    kit::size::SUBHEADLINE + 1.0,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            });
            ui.add_space(10.0);
            let height = (ui.available_height() - FOOTER_HEIGHT).max(100.0);
            let (outer, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
            grid::paint_frame(ui, outer);
            transactions(ui, state, input, outer, &mut actions);
        });
        ui.add_space(16.0);
        sheet::footer(ui, |ui| {
            if kit::footer_button(ui, tr!("Done"), kit::FooterButton::Primary, true, 90.0).clicked()
            {
                actions.push(AssetDetailAction::Close);
            }
        });
    });
    if actions.is_empty() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        actions.push(AssetDetailAction::Close);
    }
    actions
}

/// The position as one card: two rows of four figures under a hairline grid, each a caption, a
/// figure and, where there is one, a line under it. Every amount is in the reporting currency
/// (the header says which).
fn position_band(ui: &mut egui::Ui, cards: &[StatCard]) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), BAND_ROW * 2.0),
        Sense::hover(),
    );
    card_background(ui, rect, None);
    let separator = Stroke::new(1.0, theme::separator().gamma_multiply(0.6));
    let cell_width = rect.width() / 4.0;
    ui.painter()
        .hline(rect.x_range().shrink(1.0), rect.center().y, separator);
    for column in 1..4 {
        ui.painter().vline(
            rect.left() + cell_width * column as f32,
            rect.y_range().shrink(12.0),
            separator,
        );
    }
    for (index, card) in cards.iter().enumerate() {
        let cell = Rect::from_min_size(
            Pos2::new(
                rect.left() + cell_width * (index % 4) as f32,
                rect.top() + BAND_ROW * (index / 4) as f32,
            ),
            Vec2::new(cell_width, BAND_ROW),
        );
        let left = cell.left() + 18.0;
        let width = cell_width - 30.0;
        let title = kit::galley(
            ui,
            card.title,
            kit::size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_secondary(),
            width,
        );
        let value_color = if card.placeholder {
            theme::text_tertiary()
        } else {
            tone_or(card.tone, theme::text_primary())
        };
        let value = kit::galley(ui, &card.value, 16.0, kit::SEMIBOLD, value_color, width);
        let caption = card.caption.as_ref().map(|caption| {
            kit::galley(
                ui,
                caption,
                kit::size::CAPTION + 0.5,
                kit::MEDIUM,
                tone_or(card.tone, theme::text_secondary()),
                width,
            )
        });
        // Every cell reserves the caption's line, so the figures in a row line up.
        let block = title.size().y + 3.0 + value.size().y + 2.0 + CAPTION_LINE;
        let mut y = cell.center().y - block / 2.0;
        ui.painter()
            .galley(Pos2::new(left, y), title.clone(), Color32::PLACEHOLDER);
        y += title.size().y + 3.0;
        ui.painter()
            .galley(Pos2::new(left, y), value.clone(), Color32::PLACEHOLDER);
        y += value.size().y + 2.0;
        if let Some(caption) = caption {
            ui.painter()
                .galley(Pos2::new(left, y), caption, Color32::PLACEHOLDER);
        }
    }
}

fn no_position(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 52.0), Sense::hover());
    card_background(ui, rect, None);
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            Pos2::new(rect.left() + 26.0, rect.center().y),
            Vec2::splat(14.0),
        ),
        Icon::Layers,
        theme::text_secondary(),
    );
    let label = kit::galley(
        ui,
        no_position_note(),
        kit::size::SUBHEADLINE + 1.0,
        kit::REGULAR,
        theme::text_secondary(),
        rect.width() - 60.0,
    );
    ui.painter().galley(
        Pos2::new(rect.left() + 44.0, rect.center().y - label.size().y / 2.0),
        label,
        Color32::PLACEHOLDER,
    );
}

/// The portfolio header art, then the asset's ticker as the title and where it comes from under it.
fn header(ui: &mut egui::Ui, input: &AssetDetailInput) {
    let Some(asset) = input.asset else {
        return;
    };
    widgets::header(
        ui,
        art::Scene::Portfolio,
        &tr!("{ticker} Transactions", ticker = asset.display_ticker()),
        &header_subtitle(input.subtitle, asset, input.formatter.currency.code()),
    );
}

/// "Bitcoin · Binance · Values in USD".
pub fn header_subtitle(name: &str, asset: &PortfolioAsset, code: &str) -> String {
    format!(
        "{name} \u{00B7} {} \u{00B7} {}",
        asset.source.display_name(),
        values_note(code)
    )
}

fn transactions(
    ui: &mut egui::Ui,
    state: &mut AssetDetailState,
    input: &AssetDetailInput,
    outer: Rect,
    actions: &mut Vec<AssetDetailAction>,
) {
    if input.transactions.is_empty() {
        charts::empty_message(
            ui,
            outer,
            Icon::List,
            tr!("No Transactions"),
            tr!("This asset has no transactions in this portfolio."),
        );
        return;
    }
    let f = input.formatter;
    let code = f.currency.code();
    let headers: Vec<String> = [
        tr!("Date").to_owned(),
        tr!("Type").to_owned(),
        tr!("Quantity").to_owned(),
        tr!("Price ({currency})", currency = code),
        tr!("Total ({currency})", currency = code),
        tr!("Notes").to_owned(),
    ]
    .into();
    let rows = input.transactions;
    let selected = state
        .selected
        .and_then(|id| rows.iter().position(|row| row.id == id));
    let output = grid::show_table(
        ui,
        outer,
        &TableSpec {
            id: "portfolio-asset-detail",
            columns: &COLUMNS.map(|column| column.unsortable()),
            headers: &headers,
            row_height: ROW_HEIGHT,
            count: rows.len(),
            sorted: None,
            selected,
            has_footer: false,
        },
        &mut state.navigation,
        |ui, row| transaction_row(ui, rows[row.index], row, input, actions),
    );
    if let Some(index) = output.row_clicked.or(output.moved_to) {
        state.selected = Some(rows[index].id);
    }
    if let Some(index) = selected {
        if output.activated {
            actions.push(AssetDetailAction::Edit(rows[index].id));
        }
        if output.deleted {
            actions.push(AssetDetailAction::Delete(rows[index].id));
        }
    }
}

fn transaction_row(
    ui: &mut egui::Ui,
    transaction: &PortfolioTransaction,
    row: &RowContext,
    input: &AssetDetailInput,
    actions: &mut Vec<AssetDetailAction>,
) {
    let f = input.formatter;
    let cells = row.cells;
    let columns = COLUMNS;
    let primary = theme::text_primary();
    let price = (input.price_of)(transaction);
    let dash = || "\u{2014}".to_owned();

    paint_type_tick(ui, cells[0], ROW_HEIGHT, transaction.kind);
    paint_date_cell(
        ui,
        cells[0],
        &columns[0],
        transaction.timestamp,
        input.utc_offset_secs,
    );
    paint_type_capsule(ui, cells[1], transaction.kind, type_name(transaction.kind));

    let quantity_color = if f.privacy {
        primary
    } else if transaction.kind.adds_quantity() {
        theme::up()
    } else if transaction.kind.removes_quantity() {
        theme::down()
    } else {
        primary
    };
    grid::figure(
        ui,
        cells[2],
        &columns[2],
        &f.quantity(transaction.quantity, quantity_sign(transaction.kind)),
        quantity_color,
    );
    grid::figure(
        ui,
        cells[3],
        &columns[3],
        &price.map_or_else(dash, |p| f.price(p)),
        primary,
    );
    grid::figure(
        ui,
        cells[4],
        &columns[4],
        &price.map_or_else(dash, |p| f.money(p * transaction.quantity)),
        primary,
    );
    let notes = grid::cell_text(
        ui,
        cells[5],
        &columns[5],
        &transaction.notes,
        kit::size::BODY,
        kit::REGULAR,
        theme::text_secondary(),
    );
    if !transaction.notes.is_empty() {
        ui.interact(
            notes,
            Id::unique(("portfolio-detail-notes", transaction.id)),
            Sense::hover(),
        )
        .on_hover_text(&transaction.notes);
    }

    let id = transaction.id;
    grid::row_menu_button(
        ui,
        cells[5],
        Id::unique(("portfolio-detail-menu", id)),
        &tr!("Actions for {kind}", kind = type_name(transaction.kind)),
        |ui| row_menu(ui, id, actions),
    );
    if row.response.double_clicked() {
        actions.push(AssetDetailAction::Edit(id));
    }
    egui::Popup::context_menu(row.response)
        .frame(kit::menu_frame())
        .show(|ui| row_menu(ui, id, actions));
}

fn row_menu(ui: &mut egui::Ui, id: u64, actions: &mut Vec<AssetDetailAction>) {
    grid::fit_menu(ui, &[tr!("Edit"), tr!("Duplicate"), tr!("Delete")]);
    ui.spacing_mut().item_spacing.y = 0.0;
    if kit::menu_item(ui, Icon::Pencil, tr!("Edit"), true, false) {
        actions.push(AssetDetailAction::Edit(id));
        ui.close();
    }
    if kit::menu_item(ui, Icon::CopyDoc, tr!("Duplicate"), true, false) {
        actions.push(AssetDetailAction::Duplicate(id));
        ui.close();
    }
    kit::menu_separator(ui);
    if kit::menu_item(ui, Icon::Trash, tr!("Delete"), true, true) {
        actions.push(AssetDetailAction::Delete(id));
        ui.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::portfolio::{PortfolioCurrency, PortfolioSource, PortfolioTransactionType};
    use degenview_market_core::DataSource;
    use std::collections::HashMap;

    fn asset(key: &str) -> PortfolioAsset {
        PortfolioAsset {
            key: key.into(),
            symbol: "BTC/USDT".into(),
            name: "Bitcoin".into(),
            source: DataSource::Binance,
            quote_currency: PortfolioCurrency::Usd,
            metadata: HashMap::new(),
        }
    }

    fn transaction(id: u64, key: &str, timestamp: i64) -> PortfolioTransaction {
        PortfolioTransaction {
            id,
            portfolio_id: 1,
            asset: asset(key),
            kind: PortfolioTransactionType::Buy,
            quantity: 1.0,
            price: Some(10.0),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn holding() -> PortfolioHolding {
        PortfolioHolding {
            asset: asset("Binance:BTCUSDT"),
            quantity: 0.5,
            cost_basis: 100.0,
            average_cost: 200.0,
            realized_pnl: -3.0,
            current_price: Some(260.0),
            previous_day_price: None,
            current_value: Some(130.0),
            unrealized_pnl: Some(30.0),
            allocation: 0.25,
            is_price_stale: false,
        }
    }

    #[test]
    fn an_assets_transactions_list_newest_first() {
        let ledger = vec![
            transaction(1, "Binance:BTCUSDT", 100),
            transaction(2, "Binance:ETHUSDT", 500),
            transaction(3, "Binance:BTCUSDT", 300),
        ];
        let ids: Vec<u64> = asset_transactions(&ledger, "Binance:BTCUSDT")
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(ids, [3, 1]);
        assert!(asset_transactions(&ledger, "none").is_empty());
    }

    #[test]
    fn the_position_cards_read_like_the_holdings_table() {
        let f = PortfolioValueFormatter::new(PortfolioCurrency::Usd, false);
        let holding = holding();
        let cards = stat_cards(&holding, f);
        let titles: Vec<&str> = cards.iter().map(|c| c.title).collect();
        assert_eq!(
            titles,
            [
                "Holdings",
                "Current Value",
                "Average Cost",
                "Current Price",
                "Unrealized P&L",
                "Realized P&L",
                "Total P&L",
                "Allocation"
            ]
        );
        assert_eq!(cards[0].value, "0.5 BTC");
        assert_eq!(cards[1].value, "$130.00");
        assert_eq!(cards[2].value, "$200.00");
        assert_eq!(cards[4].value, f.signed_money(30.0));
        assert_eq!(
            cards[6].value,
            f.signed_money(27.0),
            "30 unrealized − 3 realized"
        );
        assert!(cards[6].caption.is_some());
        assert_eq!(cards[7].value, "25.00%");
        assert!(!cards[1].placeholder);
    }

    #[test]
    fn missing_prices_read_unavailable_and_privacy_hides_the_ticker_suffix() {
        let f = PortfolioValueFormatter::new(PortfolioCurrency::Usd, false);
        let mut unpriced = holding();
        unpriced.current_price = None;
        unpriced.current_value = None;
        unpriced.unrealized_pnl = None;
        let cards = stat_cards(&unpriced, f);
        assert_eq!(cards[1].value, "Unavailable");
        assert!(cards[1].placeholder && cards[3].placeholder);
        assert_eq!(cards[4].value, "—");
        assert_eq!(cards[6].value, "—");
        let shown = holding();
        let masked = stat_cards(
            &shown,
            PortfolioValueFormatter::new(PortfolioCurrency::Usd, true),
        );
        assert!(!masked[0].value.contains("BTC"), "{}", masked[0].value);
        assert_eq!(values_note("EUR"), "Values in EUR");
        assert_eq!(
            header_subtitle("Bitcoin", &asset("Binance:BTCUSDT"), "USD"),
            "Bitcoin \u{00B7} Binance \u{00B7} Values in USD"
        );
        assert!(no_position_note().starts_with("No open position"));
    }
}
