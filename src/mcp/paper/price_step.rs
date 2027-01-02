//! The price step of a market an order names, asked of its exchange where nothing has loaded that
//! market yet: an order over MCP needs no chart, and it is a chart's candles that bring the step.

use crate::mcp::bridge::McpError;
use crate::mcp::tools::{DegenViewMcp, failure};
use crate::model::paper::PaperOrderRequest;
use crate::service::provider_message;
use degenview_market_core::VenueSymbol;
use rmcp::model::CallToolResult;
use std::time::Duration;

/// How long an order waits for its exchange's list of markets. The order itself still has to run
/// before the transport gives the call up.
const STEP_WAIT: Duration = Duration::from_secs(8);

impl DegenViewMcp {
    /// `request` with its market counted in the step its exchange publishes. Where the exchange
    /// publishes steps and has none for the market, or cannot be asked, an order that names a price
    /// is refused: held against a step that was made up, a good price can be refused and a bad one
    /// taken. Any other order goes on. Its step is then the fallback, which only an account's
    /// slippage is counted in, and the app refuses it where the account has any.
    pub(super) async fn in_published_step(
        &self,
        mut request: PaperOrderRequest,
    ) -> Result<PaperOrderRequest, CallToolResult> {
        let (source, symbol) = (
            request.instrument.source,
            request.instrument.symbol.as_str(),
        );
        if !crate::service::publishes_price_steps(source) {
            return Ok(request);
        }
        let step = match source.min_tick(symbol) {
            Some(step) => Ok(Some(step)),
            None => {
                self.look_up_price_step(VenueSymbol::new(source, symbol))
                    .await
            }
        };
        let error = match step {
            Ok(Some(step)) => {
                request.instrument.tick_size = step;
                return Ok(request);
            }
            _ if !names_a_price(&request) => return Ok(request),
            Ok(None) => McpError::Unsupported(format!(
                "Nothing was placed: {} lists no price step for {symbol}, so the order's prices \
                 cannot be checked. Check the symbol; the market may not be trading",
                source.display_name()
            )),
            Err(why) => McpError::AppUnavailable(format!(
                "Nothing was placed: the step this market's prices move in is not known yet, so \
                 the order's prices cannot be checked ({why}). Try again in a few minutes"
            )),
        };
        Err(failure(&error))
    }

    /// The step of `symbol` from its exchange, or why it is still not known. A lookup that takes
    /// too long goes on without the order, for the next one.
    async fn look_up_price_step(&self, symbol: VenueSymbol) -> Result<Option<f64>, String> {
        let load = self.shared.price_step_load();
        let looked_up = async {
            let permit = self.shared.search_job().await;
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                load(&symbol)
            })
            .await
        };
        match tokio::time::timeout(STEP_WAIT, looked_up).await {
            Ok(Ok(step)) => step.map_err(|error| {
                provider_message::message(&error)
                    .chars()
                    .take(300)
                    .collect::<String>()
            }),
            Ok(Err(_)) => Err("the request was interrupted".to_owned()),
            Err(_) => Err("the exchange has not answered yet".to_owned()),
        }
    }
}

/// Whether `request` holds a price that has to be on its market's step.
fn names_a_price(request: &PaperOrderRequest) -> bool {
    [
        request.limit_price,
        request.stop_price,
        request.take_profit,
        request.stop_loss,
    ]
    .iter()
    .any(Option::is_some)
}
