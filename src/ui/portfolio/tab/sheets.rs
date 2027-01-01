//! The sheets over the page: what is open, and what each does to the ledger when it is answered.

use super::figures::PageFigures;
use super::{import, portfolio_scope};
use crate::clock::now_ms;
use crate::host::portfolio::import_flow::PortfolioImportFlow;
use crate::host::portfolio::{PortfolioHost, local_offset};
use crate::i18n::tr;
use crate::model::portfolio::{
    PortfolioAsset, PortfolioLedgerSnapshot, PortfolioSource, PortfolioTransaction,
    PortfolioTransactionType,
};
use crate::model::watchlist::new_id;
use crate::service::portfolio::asset_auto_mapper::asset_from_search_result;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, Confirm, ConfirmOutcome};
use crate::ui::portfolio::asset_detail::{
    self, AssetDetailAction, AssetDetailInput, AssetDetailState,
};
use crate::ui::portfolio::asset_picker::{self, AssetPickerOutcome, AssetPickerState};
use crate::ui::portfolio::sheets::{
    self, CreateOutcome, CreateState, ManageAction, ManageInput, ManageRow, ManageState,
};
use crate::ui::portfolio::transaction_editor::{
    self, EditorMode, TransactionEditorOutcome, TransactionEditorState,
};
use crate::ui::portfolio::transactions::asset_subtitle;
use eframe::egui;
use std::collections::{HashMap, HashSet};

/// The open sheets. Two can be open at once where one leads to the other (creating a portfolio
/// from the list of them, editing or deleting a transaction from its asset's detail), so each has
/// a state of its own; [`Self::show`] fixes which is drawn over which.
pub(super) struct Sheets {
    /// The tab, so the sheets of two tabs are told apart.
    owner: u64,
    create: Option<CreateState>,
    manage: Option<ManageState>,
    search: Option<AssetSearch>,
    /// An asset the search chose, waiting for the next frame's quotes to open the editor on it.
    chosen: Option<PortfolioAsset>,
    editor: Option<TransactionEditorState>,
    /// The transaction whose deletion waits for a confirmation.
    deleting: Option<u64>,
    /// The asset whose detail is open.
    detail_key: Option<String>,
    detail: AssetDetailState,
}

/// The search for an asset, and what the one chosen is for.
struct AssetSearch {
    picker: AssetPickerState,
    purpose: SearchPurpose,
}

enum SearchPurpose {
    /// The asset of a new transaction.
    NewTransaction,
    /// The market the transactions of the asset with this key move to.
    Remap(String),
}

impl Sheets {
    pub fn new(owner: u64) -> Self {
        Self {
            owner,
            create: None,
            manage: None,
            search: None,
            chosen: None,
            editor: None,
            deleting: None,
            detail_key: None,
            detail: AssetDetailState::default(),
        }
    }

    pub fn create_portfolio(&mut self) {
        self.create = Some(CreateState::default());
    }

    pub fn manage_portfolios(&mut self) {
        self.manage = Some(ManageState::default());
    }

    /// Starts with the search for the asset; the editor follows once one is chosen.
    pub fn add_transaction(&mut self) {
        let picker = AssetPickerState::new(
            tr!("Add Asset"),
            tr!("Choose the asset this transaction is for."),
            tr!("Continue"),
        );
        self.search = Some(AssetSearch {
            picker: picker.for_holdings(),
            purpose: SearchPurpose::NewTransaction,
        });
    }

    /// Searches for another market for the asset with this `key`, shown as `ticker`.
    pub fn remap_asset(&mut self, key: String, ticker: &str) {
        let picker = AssetPickerState::new(
            &tr!("Remap {ticker}", ticker = ticker),
            tr!("Move this asset's transactions to a different market."),
            tr!("Use Asset"),
        );
        self.search = Some(AssetSearch {
            picker: picker.for_holdings(),
            purpose: SearchPurpose::Remap(key),
        });
    }

    pub fn show_asset(&mut self, key: String) {
        self.detail_key = Some(key);
    }

    pub fn delete_transaction(&mut self, id: u64) {
        self.deleting = Some(id);
    }

    /// Opens the editor on a ledger transaction (the unprojected one, so nothing is converted
    /// behind the user's back). A duplicate is a new transaction with the same details.
    pub fn edit_transaction(
        &mut self,
        mode: EditorMode,
        id: u64,
        ledger: &PortfolioLedgerSnapshot,
        figures: &PageFigures,
    ) {
        let Some(original) = ledger
            .transactions
            .iter()
            .find(|transaction| transaction.id == id)
        else {
            return;
        };
        let market = figures.market_price(&original.asset, original.price_currency);
        let mut transaction = original.clone();
        if mode == EditorMode::Duplicate {
            let now = now_ms();
            transaction.id = new_id();
            transaction.external_transaction_id = None;
            transaction.created_at = now;
            transaction.updated_at = now;
        }
        self.open_editor(mode, transaction, market);
    }

    /// Opens the editor on a blank buy of the asset the search chose, if it just did: in the
    /// selected portfolio, else the first one. Without `figures` it offers no market price.
    pub fn edit_chosen_asset(
        &mut self,
        ledger: &PortfolioLedgerSnapshot,
        figures: Option<&PageFigures>,
    ) {
        let Some(asset) = self.chosen.take() else {
            return;
        };
        let Some(portfolio_id) = ledger.selected_portfolio_id.or_else(|| {
            ledger
                .portfolios
                .iter()
                .find(|portfolio| !portfolio.is_archived)
                .map(|portfolio| portfolio.id)
        }) else {
            return;
        };
        let now = now_ms();
        let currency = asset.quote_currency;
        let market = figures.and_then(|figures| figures.market_price(&asset, currency));
        let transaction = PortfolioTransaction {
            id: new_id(),
            portfolio_id,
            asset,
            kind: PortfolioTransactionType::Buy,
            quantity: 0.0,
            price: None,
            price_currency: currency,
            fee: 0.0,
            fee_currency: currency,
            timestamp: now,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: now,
            updated_at: now,
        };
        self.open_editor(EditorMode::New, transaction, market);
    }

    fn open_editor(
        &mut self,
        mode: EditorMode,
        transaction: PortfolioTransaction,
        market: Option<f64>,
    ) {
        let mut editor = TransactionEditorState::new(mode, transaction, local_offset());
        if let Some(price) = market {
            editor.set_market_price(price);
        }
        self.editor = Some(editor);
    }

    /// The detail of one asset, drawn with the page it was opened from: it shows the same figures.
    pub fn show_detail(
        &mut self,
        ctx: &egui::Context,
        ledger: &PortfolioLedgerSnapshot,
        figures: &PageFigures,
    ) {
        let Some(key) = &self.detail_key else {
            return;
        };
        let transactions: Vec<&PortfolioTransaction> =
            asset_detail::asset_transactions(&ledger.transactions, key)
                .into_iter()
                .filter(|transaction| figures.scope.contains(&transaction.portfolio_id))
                .collect();
        let holding = figures.holding(key);
        let asset = holding
            .map(|holding| &holding.asset)
            .or_else(|| transactions.first().map(|transaction| &transaction.asset));
        // The reporting-currency price of each transaction comes from the projected ledger.
        let projected_price: HashMap<u64, Option<f64>> = figures
            .transactions
            .iter()
            .map(|transaction| (transaction.id, transaction.price))
            .collect();
        let price_of = |transaction: &PortfolioTransaction| {
            projected_price
                .get(&transaction.id)
                .copied()
                .unwrap_or(transaction.price)
        };
        let actions = asset_detail::show(
            ctx,
            &mut self.detail,
            &AssetDetailInput {
                holding,
                asset,
                subtitle: &asset.map(asset_subtitle).unwrap_or_default(),
                transactions: &transactions,
                price_of: &price_of,
                formatter: figures.formatter,
                utc_offset_secs: figures.utc_offset_secs,
            },
        );
        for action in actions {
            match action {
                AssetDetailAction::Edit(id) => {
                    self.edit_transaction(EditorMode::Edit, id, ledger, figures)
                }
                AssetDetailAction::Duplicate(id) => {
                    self.edit_transaction(EditorMode::Duplicate, id, ledger, figures)
                }
                AssetDetailAction::Delete(id) => self.delete_transaction(id),
                AssetDetailAction::Close => self.detail_key = None,
            }
        }
    }

    /// Draws every other open sheet, the lowest first, and those of the import among them.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        host: &mut PortfolioHost,
        import: &mut PortfolioImportFlow,
    ) {
        self.show_create(ctx, host);
        self.show_manage(ctx, host);
        self.show_search(ctx, host);
        import::show(ctx, import, host, local_offset());
        self.show_editor(ctx, host);
        self.confirm_delete(ctx, host);
    }

    fn show_create(&mut self, ctx: &egui::Context, host: &mut PortfolioHost) {
        let Some(state) = &mut self.create else {
            return;
        };
        let names: Vec<String> = host
            .snapshot()
            .portfolios
            .iter()
            .map(|portfolio| portfolio.name.clone())
            .collect();
        let done = match sheets::show_create(ctx, state, &names) {
            Some(CreateOutcome::Create { name, currency }) => {
                host.create_portfolio(&name, currency).is_ok()
            }
            Some(CreateOutcome::Cancel) => true,
            None => false,
        };
        if done {
            self.create = None;
        }
    }

    fn show_manage(&mut self, ctx: &egui::Context, host: &mut PortfolioHost) {
        let Some(state) = &mut self.manage else {
            return;
        };
        let ledger = host.snapshot().clone();
        let input = ManageInput {
            rows: &manage_rows(&ledger),
            current: ledger.selected_portfolio_id,
        };
        for action in sheets::show_manage(ctx, state, &input) {
            // A failure lands in the tab's alert.
            match action {
                ManageAction::Rename { id, name } => {
                    let renamed = ledger.portfolios.iter().find(|one| one.id == id).cloned();
                    if let Some(mut portfolio) = renamed {
                        portfolio.name = name;
                        let _ = host.update_portfolio(portfolio);
                    }
                }
                ManageAction::Duplicate(id) => {
                    let _ = host.duplicate_portfolio(id);
                }
                ManageAction::Delete(id) => {
                    let _ = host.delete_portfolio(id);
                }
                ManageAction::Reorder { from, destination } => {
                    let _ = host.reorder(&from, destination);
                }
                ManageAction::New => self.create = Some(CreateState::default()),
                ManageAction::Done => self.manage = None,
            }
        }
    }

    fn show_search(&mut self, ctx: &egui::Context, host: &mut PortfolioHost) {
        let Some(search) = &mut self.search else {
            return;
        };
        match asset_picker::show(ctx, &mut search.picker, host.store()) {
            Some(AssetPickerOutcome::Choose(result)) => {
                let asset = asset_from_search_result(&result);
                match &search.purpose {
                    SearchPurpose::NewTransaction => self.chosen = Some(asset),
                    SearchPurpose::Remap(key) => {
                        let scope = portfolio_scope(host.snapshot());
                        // A failure lands in the tab's alert; quotes and history follow the ledger.
                        let _ = host.remap_asset(key, &asset, &scope);
                    }
                }
                self.search = None;
            }
            Some(AssetPickerOutcome::Cancel) => self.search = None,
            None => {}
        }
    }

    fn show_editor(&mut self, ctx: &egui::Context, host: &mut PortfolioHost) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        match transaction_editor::show(ctx, editor) {
            Some(TransactionEditorOutcome::Save { transaction, mode }) => {
                let saved = if mode == EditorMode::Edit {
                    host.update_transaction(*transaction)
                } else {
                    host.add_transaction(*transaction)
                };
                match saved {
                    Ok(()) => self.editor = None,
                    Err(error) => {
                        // Shown beside the form, not in the generic portfolio alert.
                        host.clear_error();
                        editor.failed(error.to_string());
                    }
                }
            }
            Some(TransactionEditorOutcome::Cancel) => self.editor = None,
            None => {}
        }
    }

    fn confirm_delete(&mut self, ctx: &egui::Context, host: &mut PortfolioHost) {
        let Some(id) = self.deleting else {
            return;
        };
        let answer = kit::confirm(
            ctx,
            egui::Id::unique(("portfolio-delete-transaction", self.owner)),
            &Confirm {
                icon: Icon::Trash,
                title: tr!("Delete transaction?"),
                message: tr!(
                    "Holdings, cost basis, P&L, allocation, and later history will be recalculated."
                ),
                destructive: tr!("Delete"),
            },
        );
        let done = match answer {
            Some(ConfirmOutcome::Confirmed) => host.delete_transaction(id).is_ok(),
            Some(ConfirmOutcome::Cancelled) => true,
            None => false,
        };
        if done {
            self.deleting = None;
        }
    }
}

/// Every portfolio, with how much is in it.
fn manage_rows(ledger: &PortfolioLedgerSnapshot) -> Vec<ManageRow<'_>> {
    ledger
        .portfolios
        .iter()
        .map(|portfolio| {
            let assets: Vec<&str> = ledger
                .transactions
                .iter()
                .filter(|transaction| transaction.portfolio_id == portfolio.id)
                .map(|transaction| transaction.asset.key.as_str())
                .collect();
            ManageRow {
                portfolio,
                transactions: assets.len(),
                assets: assets.into_iter().collect::<HashSet<_>>().len(),
            }
        })
        .collect()
}
