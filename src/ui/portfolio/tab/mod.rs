//! The Portfolio tab: its bar, section bar, pages and sheets over the app-wide `PortfolioHost`.
//! The tab keeps per-window presentation state (section, open sheets, the quote subscription);
//! every change to the ledger goes through the host.
//!
//! A frame gathers the [`figures`] first, then the open [page](pages) draws them and says what it
//! wants done, then come the [`sheets`].

mod alert;
mod bar;
mod figures;
#[cfg(test)]
mod flow_tests;
mod import;
mod pages;
mod sheets;
mod unpriced_memo;

use crate::host::portfolio::import_flow::{self, PortfolioImportFlow};
use crate::host::portfolio::{PortfolioHost, PortfolioHostError};
use crate::i18n::tr;
use crate::model::portfolio::csv;
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::model::portfolio::{Portfolio, PortfolioCurrency, PortfolioLedgerSnapshot};
use crate::service::portfolio::quotes::PortfolioQuoteFeed;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::kit::header_controls;
use crate::ui::portfolio::empty;
use crate::ui::theme;
use eframe::egui;
use figures::{PageFigures, Sources};
use pages::{PageRequest, Pages};
use sheets::Sheets;
use std::collections::HashSet;

/// An export waiting for the figures, which are gathered with the page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PendingExport {
    Holdings,
    History,
}

/// How the money is shown: in which currency, and whether at all.
struct Display {
    currency: PortfolioCurrency,
    privacy: bool,
    /// The selection `currency` was last loaded for; `None` before anything was loaded.
    loaded_for: Option<Option<u64>>,
}

impl Display {
    /// Follows what the host has saved: the privacy switch once, the currency per selection.
    fn load(&mut self, host: &PortfolioHost, selected: Option<u64>) {
        if self.loaded_for.is_none() {
            self.privacy = host.privacy_mode();
        }
        if self.loaded_for != Some(selected) {
            self.currency = host.reporting_currency_for(selected);
            self.loaded_for = Some(selected);
        }
    }

    fn formatter(&self) -> PortfolioValueFormatter {
        PortfolioValueFormatter::new(self.currency, self.privacy)
    }
}

/// Per-window state for the dedicated Portfolio tab. The ledger itself stays app-wide in
/// `PortfolioHost`, so opening/focusing the tab never creates a second source of truth.
pub struct PortfolioTab {
    id: u64,
    sources: Sources,
    import: PortfolioImportFlow,
    pending_export: Option<PendingExport>,
    display: Display,
    pages: Pages,
    sheets: Sheets,
}

impl PortfolioTab {
    pub fn new(id: u64, quote_feed: PortfolioQuoteFeed) -> Self {
        Self {
            id,
            import: PortfolioImportFlow::new(quote_feed.fx_rates()),
            sources: Sources::new(id, quote_feed),
            pending_export: None,
            display: Display {
                currency: PortfolioCurrency::Usd,
                privacy: false,
                loaded_for: None,
            },
            pages: Pages::default(),
            sheets: Sheets::new(id),
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn title(&self) -> &'static str {
        tr!("Portfolio")
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, host: &mut PortfolioHost) {
        let ctx = ui.ctx().clone();
        let ledger = host.snapshot().clone();
        self.display.load(host, ledger.selected_portfolio_id);
        let scope = portfolio_scope(&ledger);
        let has_transactions = ledger
            .transactions
            .iter()
            .any(|transaction| scope.contains(&transaction.portfolio_id));
        if !has_transactions {
            self.sources.release();
        }

        // With no portfolios at all the pickers, currency, privacy and import menus have nothing
        // to act on: the page is one call to action. (Everything archived keeps the header, its
        // picker is the way back to an archived portfolio.)
        if shows_header(&ledger) {
            egui::Panel::top(egui::Id::unique(("portfolio-header", self.id)))
                .exact_size(kit::bar::HEIGHT)
                .frame(egui::Frame::new().fill(theme::chrome()))
                .show(ui, |ui| self.show_bar(ui, host, &ledger));
        }

        // With nothing in scope there is nothing to section: the page is one call to action.
        if has_portfolio_scope(&ledger) {
            egui::Panel::top(egui::Id::unique(("portfolio-sections", self.id)))
                .exact_size(64.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme::background())
                        .inner_margin(egui::Margin::symmetric(0, 12)),
                )
                .show(ui, |ui| {
                    let id = egui::Id::unique(("portfolio-sections", self.id));
                    aligned(ui, |ui| self.pages.show_bar(ui, id));
                });
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ui, |ui| {
                capped(ui, |ui| {
                    if scope.is_empty() {
                        self.show_no_portfolios(ui);
                    } else if !has_transactions {
                        self.show_no_transactions(ui, &ledger);
                    } else {
                        self.show_page(ui, host, &ledger, scope);
                    }
                });
            });

        self.sheets.show(&ctx, host, &mut self.import);
        self.show_error(&ctx, host);
    }

    fn show_no_portfolios(&mut self, ui: &mut egui::Ui) {
        empty::page(ui, empty::Scene::Portfolios, |ui| {
            if header_controls::prominent_button(ui, Icon::Plus, tr!("Create Portfolio")).clicked()
            {
                self.sheets.create_portfolio();
            }
        });
    }

    fn show_no_transactions(&mut self, ui: &mut egui::Ui, ledger: &PortfolioLedgerSnapshot) {
        empty::page(ui, self.pages.section.empty_scene(), |ui| {
            if header_controls::prominent_button(ui, Icon::Plus, tr!("Add Transaction")).clicked() {
                self.sheets.add_transaction();
            }
            // The same two sources as the header's Import or Export menu.
            let ctx = ui.ctx().clone();
            let sources = [tr!("From a CSV File…"), tr!("From CoinMarketCap…")];
            let [from_csv, from_cmc] = sources;
            header_controls::menu_button(
                ui,
                egui::Id::unique(("portfolio-empty-import", self.id)),
                Icon::Download,
                tr!("Import Transactions"),
                &sources,
                false,
                |ui| {
                    if header_controls::action(ui, Icon::Download, from_csv) {
                        self.import.begin_import_csv(&ctx);
                    }
                    if header_controls::action(ui, Icon::Download, from_cmc) {
                        self.import.begin_import_cmc(&ctx, cmc_destination(ledger));
                    }
                },
            );
        });
        // No holdings means no quotes yet: the editor opens without a market price.
        self.sheets.edit_chosen_asset(ledger, None);
    }

    fn show_page(
        &mut self,
        ui: &mut egui::Ui,
        host: &mut PortfolioHost,
        ledger: &PortfolioLedgerSnapshot,
        scope: HashSet<u64>,
    ) {
        let figures = self.sources.gather(
            ui.ctx(),
            host,
            ledger,
            scope,
            self.display.formatter(),
            self.pages.shows_last_day(),
        );
        let portfolio = selected_portfolio(ledger);
        self.sheets.edit_chosen_asset(ledger, Some(&figures));
        if let Some(export) = self.pending_export.take() {
            let (text, name) = export.file(&figures, portfolio);
            self.import.begin_export(ui.ctx(), text, name);
        }
        for request in self.pages.show(ui, &figures, portfolio) {
            match request {
                PageRequest::SaveSort(sort) => {
                    if let Some(mut portfolio) = portfolio.cloned() {
                        portfolio.sort = sort;
                        let _ = host.update_portfolio(portfolio);
                    }
                }
                PageRequest::ShowAsset(key) => self.sheets.show_asset(key),
                PageRequest::Remap(key) => {
                    let ticker = figures
                        .holding(&key)
                        .map_or_else(|| key.clone(), |holding| holding.asset.display_ticker());
                    self.sheets.remap_asset(key, &ticker);
                }
                PageRequest::AddTransaction => self.sheets.add_transaction(),
                PageRequest::Edit(mode, id) => {
                    self.sheets.edit_transaction(mode, id, ledger, &figures)
                }
                PageRequest::Delete(id) => self.sheets.delete_transaction(id),
            }
        }
        self.sheets.show_detail(ui.ctx(), ledger, &figures);
    }

    fn show_error(&self, ctx: &egui::Context, host: &mut PortfolioHost) {
        let Some(message) = host.last_error().map(PortfolioHostError::to_string) else {
            return;
        };
        let id = egui::Id::unique(("portfolio-error", self.id));
        if alert::show(ctx, id, 350.0, tr!("Portfolio"), &message) {
            host.clear_error();
        }
    }
}

impl PendingExport {
    /// What is exported, and the name its file is offered under.
    fn file(self, figures: &PageFigures, portfolio: Option<&Portfolio>) -> (String, &'static str) {
        match self {
            Self::Holdings => (
                csv::export_holdings(&figures.holdings, scope_name(portfolio), figures.now_ms),
                import_flow::HOLDINGS_FILENAME,
            ),
            Self::History => (
                csv::export_history(&figures.history),
                import_flow::HISTORY_FILENAME,
            ),
        }
    }
}

/// The portfolios the tab is looking at: the selected one, else every unarchived one.
fn portfolio_scope(snapshot: &PortfolioLedgerSnapshot) -> HashSet<u64> {
    match snapshot.selected_portfolio_id {
        Some(id) => [id].into_iter().collect(),
        None => snapshot
            .portfolios
            .iter()
            .filter(|portfolio| !portfolio.is_archived)
            .map(|portfolio| portfolio.id)
            .collect(),
    }
}

fn selected_portfolio(ledger: &PortfolioLedgerSnapshot) -> Option<&Portfolio> {
    let id = ledger.selected_portfolio_id?;
    ledger
        .portfolios
        .iter()
        .find(|portfolio| portfolio.id == id)
}

/// What the selection is called; `None` is every portfolio.
fn scope_name(selected: Option<&Portfolio>) -> &str {
    selected.map_or(tr!("All Portfolios"), |portfolio| portfolio.name.as_str())
}

/// Where a CoinMarketCap import lands: the selected portfolio and its currency. With "All
/// Portfolios" selected there is none, and the import flow asks the user to pick one.
fn cmc_destination(snapshot: &PortfolioLedgerSnapshot) -> Option<(u64, PortfolioCurrency)> {
    selected_portfolio(snapshot).map(|portfolio| (portfolio.id, portfolio.base_currency))
}

/// The header's controls act on portfolios; with none there is nothing for them to do.
fn shows_header(snapshot: &PortfolioLedgerSnapshot) -> bool {
    !snapshot.portfolios.is_empty()
}

/// Whether the tab has a portfolio to act on. Adding, importing and exporting transactions all
/// need one: with none, a new transaction has nowhere to go, a CSV row can only
/// name an existing portfolio, and there is nothing to export. The tab shows its "No Portfolios"
/// page and hides those controls in exactly this state.
fn has_portfolio_scope(snapshot: &PortfolioLedgerSnapshot) -> bool {
    !portfolio_scope(snapshot).is_empty()
}

/// The widest the page grows. A wider window keeps the header, the section bar and the page in one
/// centred column instead of stretching every row and table across the screen.
const CONTENT_MAX_WIDTH: f32 = 1480.0;

/// Runs `content` in the centred column at most [`CONTENT_MAX_WIDTH`] wide.
fn capped<R>(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let full = ui.max_rect();
    let width = full.width().min(CONTENT_MAX_WIDTH);
    let column = egui::Rect::from_min_max(
        egui::pos2(full.center().x - width / 2.0, full.top()),
        egui::pos2(full.center().x + width / 2.0, full.bottom()),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(column), content)
        .inner
}

/// The side margin the pages keep inside the centred column (their cards, bands and tables).
const PAGE_MARGIN: f32 = 16.0;

/// Runs `content` in the centred column inset by [`PAGE_MARGIN`] on both sides: the same edges the
/// page below keeps, so the header's buttons and the section bar line up with its content at any
/// window width.
fn aligned<R>(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
    capped(ui, |ui| {
        let inset = ui.max_rect().shrink2(egui::vec2(PAGE_MARGIN, 0.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inset), content)
            .inner
    })
}

#[cfg(test)]
mod tests;
