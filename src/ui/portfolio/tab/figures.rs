//! What the page says in numbers, gathered once per frame before anything is drawn. The sections
//! and the sheets read a [`PageFigures`] and compute nothing of their own about the ledger.

use super::unpriced_memo::UnpricedMemo;
use crate::clock::now_ms;
use crate::host::portfolio::{PortfolioHost, local_offset};
use crate::i18n::{tr, tr_n};
use crate::model::portfolio::accounting::{ClosedPosition, holdings_and_closed, net_contributions};
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::model::portfolio::gaps::{UnpricedAsset, unpriced_assets};
use crate::model::portfolio::{
    PortfolioAsset, PortfolioCurrency, PortfolioHolding, PortfolioLedgerSnapshot, PortfolioQuote,
    PortfolioSnapshot, PortfolioTransaction,
};
use crate::service::portfolio::history::{IntradayFeed, IntradayRequest};
use crate::service::portfolio::quotes::{PortfolioQuoteFeed, PortfolioQuoteState};
use crate::ui::portfolio::overview::PriceStatus;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// Where the figures come from besides the ledger: the tab's subscription to quotes, which lives
/// as long as this does, and what was worked out on earlier frames.
pub(super) struct Sources {
    /// The tab, for the quote feed.
    owner: u64,
    pub quotes: PortfolioQuoteFeed,
    intraday: IntradayFeed,
    unpriced: UnpricedMemo,
}

impl Sources {
    pub fn new(owner: u64, quotes: PortfolioQuoteFeed) -> Self {
        Self {
            owner,
            quotes,
            intraday: IntradayFeed::default(),
            unpriced: UnpricedMemo::default(),
        }
    }

    /// Asks for no more quotes, until the next [`Self::gather`].
    pub fn release(&self) {
        self.quotes.release(self.owner);
    }

    /// Drives the quote feed and the history for the portfolios of `scope`, and puts together
    /// what they have by now. `intraday` asks for the last day at 30-minute spacing too.
    pub fn gather(
        &mut self,
        ctx: &egui::Context,
        host: &mut PortfolioHost,
        ledger: &PortfolioLedgerSnapshot,
        scope: HashSet<u64>,
        formatter: PortfolioValueFormatter,
        intraday: bool,
    ) -> PageFigures {
        let now_ms = now_ms();
        let fx = self.quotes.fx_rates();
        let currency = formatter.currency;
        self.quotes
            .update(self.owner, ledger, &scope, currency, true, now_ms);
        host.drive_history(ctx, &scope, now_ms, &fx);
        let quotes = self.quotes.state();
        if quotes.projection.is_none() || quotes.is_updating || quotes.refresh_pending {
            // Nothing else wakes the frame while a worker is still settling the prices, or
            // while price ticks wait for the next revaluation.
            ctx.request_repaint_after(Duration::from_millis(400));
        }
        let mut figures =
            PageFigures::new(ledger, scope, quotes, formatter, (now_ms, local_offset()));
        if intraday && !figures.is_loading() {
            let request = IntradayRequest {
                portfolios: ledger
                    .portfolios
                    .iter()
                    .filter(|portfolio| figures.scope.contains(&portfolio.id))
                    .map(|portfolio| (portfolio.id, portfolio.base_currency))
                    .collect(),
                reporting_currency: currency,
                transactions: figures.transactions.clone(),
            };
            figures.intraday = self.intraday.points(ctx, &request, &fx, now_ms);
        }
        figures.unpriced = self.unpriced.assets(host.revision(), &figures.scope, || {
            unpriced_assets(ledger, &figures.scope, &figures.holdings)
        });
        figures.is_loading_history = host.is_rebuilding_history(&figures.scope);
        figures
    }
}

impl Drop for Sources {
    fn drop(&mut self) {
        self.release();
    }
}

/// The portfolios in view, valued in one currency at one moment.
pub(super) struct PageFigures {
    /// The portfolios in view.
    pub scope: HashSet<u64>,
    pub formatter: PortfolioValueFormatter,
    pub now_ms: i64,
    pub utc_offset_secs: i64,
    /// Their transactions, in the reporting currency once the prices are here.
    pub transactions: Vec<PortfolioTransaction>,
    /// By asset key, in the reporting currency.
    pub quotes: HashMap<String, PortfolioQuote>,
    pub holdings: Vec<PortfolioHolding>,
    /// Positions closed completely.
    pub closed: Vec<ClosedPosition>,
    /// Why the transactions cannot be valued. That is not an empty portfolio: the page says so,
    /// and leaves the Transactions section usable so it can be fixed.
    pub ledger_error: Option<String>,
    pub total_value: f64,
    /// Money put in less money taken out.
    pub net_contributions: f64,
    pub prices: Prices,
    /// The value, day by day.
    pub history: Vec<PortfolioSnapshot>,
    /// The last day at 30-minute spacing, when it was asked for and can be replayed.
    pub intraday: Vec<PortfolioSnapshot>,
    /// The assets `history` leaves out somewhere, and why.
    pub unpriced: Arc<[UnpricedAsset]>,
    pub is_loading_history: bool,
}

impl PageFigures {
    /// The figures that follow from the ledger and the quotes alone; the rest starts out empty.
    fn new(
        ledger: &PortfolioLedgerSnapshot,
        scope: HashSet<u64>,
        quotes: PortfolioQuoteState,
        formatter: PortfolioValueFormatter,
        (now_ms, utc_offset_secs): (i64, i64),
    ) -> Self {
        let valuation = quotes.projection.as_ref().map(|projection| Valuation {
            unpriced: projection.unpriced_asset_count,
            cached_rates: projection.uses_cached_exchange_rates,
        });
        let (transactions, by_asset, history) = match quotes.projection {
            Some(projection) => (
                projection.transactions,
                projection.quotes,
                projection.history,
            ),
            None => {
                let in_scope = ledger
                    .transactions
                    .iter()
                    .filter(|transaction| scope.contains(&transaction.portfolio_id))
                    .cloned()
                    .collect();
                (in_scope, HashMap::new(), Vec::new())
            }
        };
        let (holdings, closed, ledger_error) =
            match holdings_and_closed(&transactions, &scope, None, &by_asset, now_ms) {
                Ok((held, closed)) => (held, closed, None),
                Err(error) => (Vec::new(), Vec::new(), Some(error.message())),
            };
        let stale = holdings.iter().any(|holding| holding.is_price_stale);
        Self {
            total_value: holdings
                .iter()
                .filter_map(|holding| holding.current_value)
                .sum(),
            net_contributions: net_contributions(&transactions, &scope, None),
            prices: Prices::new(quotes.error, valuation, stale),
            scope,
            formatter,
            now_ms,
            utc_offset_secs,
            transactions,
            quotes: by_asset,
            holdings,
            closed,
            ledger_error,
            history,
            intraday: Vec::new(),
            unpriced: Arc::new([]),
            is_loading_history: false,
        }
    }

    /// Whether the first prices are still on their way.
    pub fn is_loading(&self) -> bool {
        !self.prices.arrived
    }

    /// What the Overview's chart shows, with the assets it leaves out: the last day replayed when
    /// there is one, else the daily history.
    pub fn overview_history(&self) -> (&[PortfolioSnapshot], &[UnpricedAsset]) {
        if self.intraday.is_empty() {
            (&self.history, &self.unpriced)
        } else {
            (&self.intraday, &[])
        }
    }

    pub fn holding(&self, asset_key: &str) -> Option<&PortfolioHolding> {
        self.holdings
            .iter()
            .find(|holding| holding.asset.key == asset_key)
    }

    /// What `asset` trades at, if that is known in `currency`: a quote is never converted for the
    /// editor, whose prices are the ledger's own.
    pub fn market_price(&self, asset: &PortfolioAsset, currency: PortfolioCurrency) -> Option<f64> {
        self.quotes
            .get(&asset.key)
            .filter(|_| currency == self.formatter.currency)
            .map(|quote| quote.price)
    }
}

/// How the prices behind the total stand.
pub(super) struct Prices {
    /// A valuation is here, whatever came after it.
    arrived: bool,
    standing: Standing,
}

enum Standing {
    Unavailable(String),
    Loading,
    Valued { by: Valuation, stale: bool },
}

struct Valuation {
    /// Assets without a price.
    unpriced: usize,
    cached_rates: bool,
}

impl Prices {
    fn new(error: Option<String>, valuation: Option<Valuation>, stale: bool) -> Self {
        Self {
            arrived: valuation.is_some(),
            standing: match (error, valuation) {
                (Some(error), _) => Standing::Unavailable(error),
                (None, None) => Standing::Loading,
                (None, Some(by)) => Standing::Valued { by, stale },
            },
        }
    }

    /// For the dot beside the caption.
    pub fn status(&self) -> PriceStatus {
        match &self.standing {
            Standing::Unavailable(_) => PriceStatus::Unavailable,
            Standing::Loading => PriceStatus::Live,
            Standing::Valued { by, .. } if by.unpriced > 0 => PriceStatus::Partial,
            Standing::Valued { by, stale } if by.cached_rates || *stale => PriceStatus::Cached,
            Standing::Valued { .. } => PriceStatus::Live,
        }
    }

    pub fn caption(&self) -> String {
        let (by, stale) = match &self.standing {
            Standing::Unavailable(error) => {
                return tr!("Market value unavailable · {error}", error = error);
            }
            Standing::Loading => return tr!("Loading market value…").to_owned(),
            Standing::Valued { by, stale } => (by, *stale),
        };
        let count = by.unpriced;
        if count > 0 {
            return if by.cached_rates {
                tr_n!(
                    count,
                    "+ {count} unpriced asset · Cached exchange rates",
                    "+ {count} unpriced assets · Cached exchange rates"
                )
            } else {
                tr_n!(
                    count,
                    "+ {count} unpriced asset",
                    "+ {count} unpriced assets"
                )
            };
        }
        let label = if stale {
            tr!("Cached market value")
        } else {
            tr!("Live market value")
        };
        if by.cached_rates {
            tr!("{caption} · Cached exchange rates", caption = label)
        } else {
            label.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::portfolio::{Portfolio, PortfolioSource, PortfolioTransactionType};
    use crate::service::portfolio::quotes::PortfolioProjection;
    use degenview_market_core::DataSource;

    fn transaction(
        id: u64,
        portfolio_id: u64,
        ticker: &str,
        kind: PortfolioTransactionType,
        (quantity, price): (f64, f64),
    ) -> PortfolioTransaction {
        PortfolioTransaction {
            id,
            portfolio_id,
            asset: PortfolioAsset {
                key: format!("Binance:{ticker}USDT"),
                symbol: format!("{ticker}/USDT"),
                name: ticker.to_owned(),
                source: DataSource::Binance,
                quote_currency: PortfolioCurrency::Usd,
                metadata: HashMap::new(),
            },
            kind,
            quantity,
            price: Some(price),
            price_currency: PortfolioCurrency::Usd,
            fee: 0.0,
            fee_currency: PortfolioCurrency::Usd,
            timestamp: id as i64,
            notes: String::new(),
            source: PortfolioSource::Manual,
            external_transaction_id: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    /// Two portfolios: 1 bought AAA and sold some, 2 bought BBB.
    fn ledger() -> PortfolioLedgerSnapshot {
        use PortfolioTransactionType::{Buy, Sell};
        PortfolioLedgerSnapshot {
            portfolios: vec![Portfolio::new(1, "One", 0), Portfolio::new(2, "Two", 0)],
            transactions: vec![
                transaction(1, 1, "AAA", Buy, (4.0, 10.0)),
                transaction(2, 1, "AAA", Sell, (1.0, 12.0)),
                transaction(3, 2, "BBB", Buy, (2.0, 50.0)),
            ],
            ..PortfolioLedgerSnapshot::default()
        }
    }

    fn figures(
        ledger: &PortfolioLedgerSnapshot,
        scope: &[u64],
        quotes: PortfolioQuoteState,
    ) -> PageFigures {
        PageFigures::new(
            ledger,
            scope.iter().copied().collect(),
            quotes,
            PortfolioValueFormatter::new(PortfolioCurrency::Usd, false),
            (100, 0),
        )
    }

    #[test]
    fn before_the_prices_the_ledger_itself_is_shown_unvalued() {
        let found = figures(&ledger(), &[1], PortfolioQuoteState::default());
        assert!(found.is_loading());
        assert_eq!(found.transactions.len(), 2, "only what is in view");
        assert_eq!(found.holdings.len(), 1);
        assert_eq!(found.holdings[0].quantity, 3.0);
        assert_eq!((found.total_value, found.net_contributions), (0.0, 28.0));
        assert_eq!(found.prices.caption(), "Loading market value…");
        assert!(found.ledger_error.is_none());
    }

    #[test]
    fn a_valuation_replaces_the_ledgers_transactions() {
        let ledger = ledger();
        let projection = PortfolioProjection {
            transactions: ledger.transactions[2..].to_vec(),
            quotes: HashMap::new(),
            history: Vec::new(),
            uses_cached_exchange_rates: true,
            unpriced_asset_count: 1,
            awaiting_asset_count: 0,
        };
        let state = PortfolioQuoteState {
            projection: Some(projection),
            ..PortfolioQuoteState::default()
        };
        let found = figures(&ledger, &[1, 2], state.clone());
        assert!(!found.is_loading());
        assert!(found.holding("Binance:BBBUSDT").is_some());
        assert!(found.holding("Binance:AAAUSDT").is_none());
        assert_eq!(
            found.prices.caption(),
            "+ 1 unpriced asset · Cached exchange rates"
        );
        assert_eq!(found.prices.status(), PriceStatus::Partial);

        // An error is told even over a valuation, which stays on the page.
        let failed = PortfolioQuoteState {
            error: Some("offline".into()),
            ..state
        };
        let found = figures(&ledger, &[1, 2], failed);
        assert!(!found.is_loading());
        assert_eq!(found.prices.caption(), "Market value unavailable · offline");
        assert_eq!(found.prices.status(), PriceStatus::Unavailable);
    }

    #[test]
    fn the_caption_and_the_dot_say_what_is_cached() {
        let said = |cached_rates, stale| {
            let by = Valuation {
                unpriced: 0,
                cached_rates,
            };
            let prices = Prices::new(None, Some(by), stale);
            (prices.caption(), prices.status())
        };
        assert_eq!(
            said(false, false),
            ("Live market value".to_owned(), PriceStatus::Live)
        );
        assert_eq!(
            said(false, true),
            ("Cached market value".to_owned(), PriceStatus::Cached)
        );
        assert_eq!(
            said(true, false),
            (
                "Live market value · Cached exchange rates".to_owned(),
                PriceStatus::Cached
            )
        );
    }

    #[test]
    fn a_ledger_that_cannot_be_replayed_says_why_and_holds_nothing() {
        let mut ledger = ledger();
        ledger.transactions[1].quantity = 9.0;
        let found = figures(&ledger, &[1], PortfolioQuoteState::default());
        assert!(found.ledger_error.is_some());
        assert!(found.holdings.is_empty());
        assert_eq!(found.transactions.len(), 2, "still there to be mended");
    }
}
