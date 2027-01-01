//! The four sections of the page. Each draws the frame's [`PageFigures`]; what it cannot do with
//! its own state it asks for as a [`PageRequest`].

use super::figures::PageFigures;
use crate::i18n::tr;
use crate::model::portfolio::{Portfolio, PortfolioHoldingsSort};
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::portfolio::holdings::{self, HoldingsAction, HoldingsInput, HoldingsState};
use crate::ui::portfolio::overview::{self, OverviewAction, OverviewInput, OverviewState};
use crate::ui::portfolio::statistics::{self, StatisticsInput};
use crate::ui::portfolio::transaction_editor::EditorMode;
use crate::ui::portfolio::transactions::{
    self, Projection, TransactionAction, TransactionsInput, TransactionsState, asset_subtitle,
};
use crate::ui::portfolio::{empty, table};
use eframe::egui;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum PortfolioSection {
    #[default]
    Overview,
    Holdings,
    Transactions,
    Statistics,
}

impl PortfolioSection {
    pub const ALL: [Self; 4] = [
        Self::Overview,
        Self::Holdings,
        Self::Transactions,
        Self::Statistics,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => tr!("Overview"),
            Self::Holdings => tr!("Holdings"),
            Self::Transactions => tr!("Transactions"),
            Self::Statistics => tr!("Statistics"),
        }
    }

    /// The picture and words the page shows while the portfolio has no transactions.
    pub fn empty_scene(self) -> empty::Scene {
        match self {
            Self::Overview => empty::Scene::Overview,
            Self::Holdings => empty::Scene::Holdings,
            Self::Transactions => empty::Scene::Transactions,
            Self::Statistics => empty::Scene::Statistics,
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Overview => Icon::PieChart,
            Self::Holdings => Icon::Layers,
            Self::Transactions => Icon::Exchange,
            Self::Statistics => Icon::BarChart,
        }
    }
}

/// What a section asks the tab for.
pub(super) enum PageRequest {
    /// Keeps the order of the holdings table with the portfolio.
    SaveSort(PortfolioHoldingsSort),
    /// Opens the detail sheet of the asset with this key.
    ShowAsset(String),
    /// Opens the search for another market for the asset with this key.
    Remap(String),
    AddTransaction,
    Edit(EditorMode, u64),
    Delete(u64),
}

/// Which section is open, and where the user left each of them.
#[derive(Default)]
pub(super) struct Pages {
    pub section: PortfolioSection,
    overview: OverviewState,
    holdings: HoldingsState,
    transactions: TransactionsState,
}

impl Pages {
    /// The section bar: Swift's regular `IconTabBar`, hugging its titles.
    pub fn show_bar(&mut self, ui: &mut egui::Ui, id: egui::Id) {
        let items = PortfolioSection::ALL.map(|section| kit::TabItem {
            value: section,
            title: section.label(),
            icon: section.icon(),
            count: 0,
        });
        kit::tab_bar_regular(ui, id, &items, &mut self.section);
    }

    /// Whether the last day is on screen, which is replayed at a finer spacing than the rest.
    pub fn shows_last_day(&self) -> bool {
        use crate::model::portfolio::statistics::PortfolioHistoryRange::OneDay;
        self.section == PortfolioSection::Overview && self.overview.range == OneDay
    }

    /// Draws the open section. `portfolio` is the selected one; `None` is "All Portfolios".
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        figures: &PageFigures,
        portfolio: Option<&Portfolio>,
    ) -> Vec<PageRequest> {
        if let Some(message) = &figures.ledger_error
            && self.section != PortfolioSection::Transactions
        {
            table::empty_state(
                ui,
                tr!("These Transactions Can't Be Valued"),
                &tr!(
                    "{message} Review them in the Transactions tab.",
                    message = message
                ),
            );
            return Vec::new();
        }
        match self.section {
            PortfolioSection::Overview => {
                self.show_overview(ui, figures, portfolio);
                Vec::new()
            }
            PortfolioSection::Holdings => self.show_holdings(ui, figures, portfolio),
            PortfolioSection::Transactions => self.show_transactions(ui, figures),
            PortfolioSection::Statistics => {
                show_statistics(ui, figures);
                Vec::new()
            }
        }
    }

    fn show_overview(
        &mut self,
        ui: &mut egui::Ui,
        figures: &PageFigures,
        portfolio: Option<&Portfolio>,
    ) {
        let (history, unpriced) = figures.overview_history();
        let actions = overview::show_overview(
            ui,
            &mut self.overview,
            &OverviewInput {
                portfolio_name: portfolio.map(|portfolio| portfolio.name.as_str()),
                holdings: &figures.holdings,
                history,
                unpriced,
                total_value: figures.total_value,
                net_contributions: figures.net_contributions,
                formatter: figures.formatter,
                subtitle: &asset_subtitle,
                market_value_caption: &figures.prices.caption(),
                price_status: figures.prices.status(),
                is_loading_initial: figures.is_loading(),
                is_loading_history: figures.is_loading_history,
                now_ms: figures.now_ms,
                utc_offset_secs: figures.utc_offset_secs,
            },
        );
        for action in actions {
            match action {
                OverviewAction::Select(key) => {
                    self.transactions.filters.asset_key = Some(key);
                    self.section = PortfolioSection::Transactions;
                }
                OverviewAction::ShowHoldings => self.section = PortfolioSection::Holdings,
            }
        }
    }

    fn show_holdings(
        &mut self,
        ui: &mut egui::Ui,
        figures: &PageFigures,
        portfolio: Option<&Portfolio>,
    ) -> Vec<PageRequest> {
        let input = HoldingsInput {
            holdings: &figures.holdings,
            saved_sort: portfolio.map_or(PortfolioHoldingsSort::CurrentValue, |portfolio| {
                portfolio.sort
            }),
            formatter: figures.formatter,
            is_loading: figures.is_loading(),
            subtitle: &asset_subtitle,
        };
        holdings::show(ui, &mut self.holdings, &input)
            .into_iter()
            .map(|action| match action {
                HoldingsAction::SetSort(sort) => PageRequest::SaveSort(sort),
                HoldingsAction::Open(key) => PageRequest::ShowAsset(key),
                HoldingsAction::Remap(key) => PageRequest::Remap(key),
            })
            .collect()
    }

    fn show_transactions(&mut self, ui: &mut egui::Ui, figures: &PageFigures) -> Vec<PageRequest> {
        let projections: HashMap<u64, Projection> = figures
            .transactions
            .iter()
            .map(|transaction| {
                let projection = Projection {
                    price: transaction.price,
                    fee: transaction.fee,
                };
                (transaction.id, projection)
            })
            .collect();
        let input = TransactionsInput {
            ledger: &figures.transactions,
            projection: &|id| projections.get(&id).copied(),
            subtitle: &asset_subtitle,
            formatter: figures.formatter,
            utc_offset_secs: figures.utc_offset_secs,
        };
        transactions::show(ui, &mut self.transactions, &input)
            .into_iter()
            .map(|action| match action {
                TransactionAction::Add => PageRequest::AddTransaction,
                TransactionAction::Edit(id) => PageRequest::Edit(EditorMode::Edit, id),
                TransactionAction::Duplicate(id) => PageRequest::Edit(EditorMode::Duplicate, id),
                TransactionAction::Delete(id) => PageRequest::Delete(id),
            })
            .collect()
    }
}

fn show_statistics(ui: &mut egui::Ui, figures: &PageFigures) {
    statistics::show_statistics(
        ui,
        &StatisticsInput {
            holdings: &figures.holdings,
            closed: &figures.closed,
            history: &figures.history,
            unpriced: &figures.unpriced,
            transactions: &figures.transactions,
            formatter: figures.formatter,
            now_ms: figures.now_ms,
            utc_offset_secs: figures.utc_offset_secs,
        },
    );
}
