//! A formula's legs are read as a chart reads them: through the series cache, each on the schedule
//! of its own venue. A leg is never a formula, so this does not come back round.

use degenview_market::error::ProviderError;
use degenview_market::ports::legs::Legs;
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{Kline, VenueSymbol};

pub struct AppLegs;

impl Legs for AppLegs {
    fn candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        crate::service::fetch_candles(request)
    }

    fn own_quote(&self, symbol: &VenueSymbol) -> Result<Option<SourceQuote>, ProviderError> {
        super::venues().custom.quote(symbol.as_str())
    }

    fn inherit(&self) -> Box<dyn Fn() + Send + Sync> {
        Box::new(crate::service::work_queue::pass_on_budget_leave())
    }
}
