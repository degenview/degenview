//! `degenview_get_fundamentals`: a company's figures, the ones the Financials window shows.
//!
//! The data is the app's own cache of SEC EDGAR and Alpaca data, filled on demand by the shared
//! service, so the tool needs no app thread: it asks, then polls on the server's own thread until
//! the datasets it needs have settled or the wait is up, like a quote. Asking is what makes the
//! app download, so the call is limited like the other provider reads: a permit is held until
//! what it asked for has settled, however the call ends, so the work queued on the service's two
//! shared workers is bounded by the permits, not by how fast clients can ask.

use crate::clock::now_ms;
use crate::host::fundamentals::{FundamentalsHost, security};
use crate::mcp::bridge::McpError;
use crate::mcp::fundamentals::build::{build, settled};
use crate::mcp::fundamentals::{
    DEFAULT_PERIODS, FundamentalsResult, MAX_PERIODS, Period, Request, Section,
};
use crate::mcp::market::source_id;
use crate::mcp::tools::{Caller, DegenViewMcp, McpSource, failure, invalid};
use crate::mcp::transport::REQUEST_DEADLINE;
use crate::model::chart::events::new_york;
use crate::model::mcp::Permission;
use crate::model::watchlist::text::market_item;
use degenview_fundamentals::Priority;
use degenview_market_core::InstrumentId;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use std::time::{Duration, Instant};

pub const GET_FUNDAMENTALS: &str = "degenview_get_fundamentals";

/// How long the call waits for data that is not cached when the caller does not say. A first
/// look at a company asks the SEC for its filings, then its figures.
const DEFAULT_WAIT: Duration = Duration::from_secs(15);
/// The longest wait a caller may ask for. The HTTP layer answers 408 to a request still open at
/// `REQUEST_DEADLINE`, so the wait ends well before it, leaving the call time to answer `loading`.
pub(in crate::mcp) const MAX_WAIT_SECS: u32 = 20;
const _: () = assert!(
    MAX_WAIT_SECS as u64 + 8 <= REQUEST_DEADLINE.as_secs(),
    "a call needs time to answer after its wait"
);
const POLL: Duration = Duration::from_millis(200);
/// How long a permit is kept for data the call stopped waiting for: the providers' own timeout
/// (30 s) over the three datasets of a company, which two workers fetch in turn.
const OUTSTANDING_LIMIT: Duration = Duration::from_secs(90);
const OUTSTANDING_POLL: Duration = Duration::from_secs(1);
/// Every section once.
const MAX_SECTIONS: usize = 8;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetFundamentalsParams {
    /// The market data provider: `alpaca` or `yahoo`, for a US stock or fund. Other providers'
    /// markets, and an index, future or currency pair of those, have no company data.
    pub source: McpSource,
    /// The provider's own symbol, as `degenview_search_symbols` returns it: `AAPL`, `BRK.B`
    /// (alpaca), `BRK-B` (yahoo).
    #[schemars(length(min = 1, max = degenview_market_core::market::formula::MAX_BYTES))]
    pub symbol: String,
    /// What to return, each at most once. Default: `overview`.
    #[schemars(length(min = 1, max = 8))]
    pub sections: Option<Vec<Section>>,
    /// The length of the statements' periods: `quarter`, `year` or `trailing_twelve_months`.
    /// Default `year`.
    pub period: Option<Period>,
    /// How many of the newest periods a statement has, or items a list has (releases, dividends,
    /// splits, filings), 1 to 20. Default 8.
    #[schemars(range(min = 1, max = 20))]
    pub max_periods: Option<u32>,
    /// How long to wait for data that is not downloaded yet, 0 to 20 seconds. Default 15.
    #[schemars(range(min = 0, max = 20))]
    pub wait_seconds: Option<u32>,
}

/// The request, checked.
fn request(params: &GetFundamentalsParams) -> Result<Request, CallToolResult> {
    let asked = params.sections.as_deref().unwrap_or(&[Section::Overview]);
    if asked.len() > MAX_SECTIONS {
        return Err(invalid(format!("give at most {MAX_SECTIONS} sections")));
    }
    let mut sections = Vec::new();
    for &section in asked {
        if !sections.contains(&section) {
            sections.push(section);
        }
    }
    if sections.is_empty() {
        return Err(invalid("give at least one section"));
    }
    let max_periods = params
        .max_periods
        .map_or(DEFAULT_PERIODS, |most| most as usize);
    if !(1..=MAX_PERIODS).contains(&max_periods) {
        return Err(invalid(format!(
            "max_periods must be between 1 and {MAX_PERIODS}"
        )));
    }
    Ok(Request {
        sections,
        period: params.period.unwrap_or(Period::Year),
        max_periods,
    })
}

fn wait(seconds: Option<u32>) -> Result<Duration, CallToolResult> {
    match seconds {
        None => Ok(DEFAULT_WAIT),
        Some(seconds) if seconds <= MAX_WAIT_SECS => Ok(Duration::from_secs(u64::from(seconds))),
        Some(_) => Err(invalid(format!(
            "wait_seconds must be between 0 and {MAX_WAIT_SECS}"
        ))),
    }
}

#[tool_router(router = fundamentals_router, vis = "pub(in crate::mcp)")]
impl DegenViewMcp {
    #[tool(
        name = "degenview_get_fundamentals",
        description = "Read a US stock's company data, the figures the app's Financials window shows, with no chart needed. Ask for `sections`: `overview` (latest revenue, net income, diluted EPS, book value per share, margins, returns, debt to equity: each a fiscal year or the twelve months ending with a quarter, never one quarter; `fiscal_part` is set for the latter), `income`, `balance_sheet`, `cash_flow` and `ratios` (each a table: `columns` are periods, oldest first, and every row has `values` and year-on-year `growth` aligned to them, null where nothing was reported), `earnings` (each results release: when it became public, diluted EPS and revenue as that report first stated them), `dividends` (the regular dividend summed up, the dividends and the splits) and `filings` (the newest SEC filings with links). `period` is `quarter`, `year` or `trailing_twelve_months`; `max_periods` (default 8, max 20) is how many columns or list items. Money figures are in `currency`, as the company reports them, in whole units, not thousands; `percent` figures are percents (25 is a quarter), `times` plain multiples. A figure not reported is null, never zero, and a metric a company does not report is absent. The data is SEC EDGAR's filings and XBRL facts plus Alpaca's corporate actions, so it can trail a company's newest report (`behind` says so). The app downloads what is not cached: a first look at a company can take several seconds, and a section still loading after `wait_seconds` has status `loading`: ask again for it. A section that cannot be had has status `unavailable` with a `reason` and a `note` saying what to do (an Alpaca login under Settings > Market Data > Alpaca; an SEC contact address under Settings > Market Data > SEC EDGAR). Only a US stock or fund (an alpaca or yahoo market) has company data; any other market answers UNSUPPORTED.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn get_fundamentals(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<GetFundamentalsParams>,
    ) -> Result<Json<FundamentalsResult>, CallToolResult> {
        let request = request(&params)?;
        let wait = wait(params.wait_seconds)?;
        let source = params.source.data_source();
        let instrument = market_item(source, &params.symbol)
            .map_err(invalid)?
            .instrument;
        if security(&instrument).is_none() {
            return Err(failure(&McpError::Unsupported(
                "Company data is only available for US stocks and funds: use an alpaca or yahoo market"
                    .into(),
            )));
        }
        let Some(host) = self.shared.fundamentals() else {
            return Err(failure(&McpError::AppUnavailable(
                "Company data is unavailable right now".into(),
            )));
        };
        let Some(permit) = self.shared.try_fundamentals_job() else {
            return Err(failure(&McpError::ResourceLimit(
                "Too many company data requests are waiting; try again shortly".into(),
            )));
        };
        // Ask once: the service asks the providers when data is missing or stale, and asking
        // again after a failure would only repeat it.
        let parts = request.parts();
        let unavailable = || {
            failure(&McpError::AppUnavailable(
                "Company data is unavailable right now".into(),
            ))
        };
        let mut snapshot = host
            .ask(&instrument, &parts, Priority::Visible)
            .ok_or_else(unavailable)?;
        // However the call ends, its permit stays until what it asked for has settled.
        let _outstanding = Outstanding {
            permit: Some(permit),
            host: host.clone(),
            instrument: instrument.clone(),
            request: request.clone(),
        };
        let deadline = Instant::now() + wait;
        while !settled(&snapshot, &request) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            tokio::time::sleep(POLL.min(left)).await;
            snapshot = host.peek(&instrument).ok_or_else(unavailable)?;
        }
        // Waiting took time, during which the credential may have lost its grant.
        self.still_allowed(&client, Permission::MarketsRead)?;
        Ok(Json(build(
            source_id(source).to_owned(),
            instrument.symbol,
            &snapshot,
            &request,
            new_york(now_ms()).0,
        )))
    }
}

/// What a call asked of the service, and the permit that bounds how much may be asked at once.
/// Dropped when the call ends by answering, failing or being cancelled: if the datasets are still
/// loading it hands the permit to a task that keeps it until they have, or for a limit, so a
/// client that asks and leaves (`wait_seconds` 0, a dropped connection) cannot build a backlog on
/// the service's workers. The task holds nothing but the permit and reads memory.
struct Outstanding {
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
    host: FundamentalsHost,
    instrument: InstrumentId,
    request: Request,
}

impl Outstanding {
    fn is_settled(&self) -> bool {
        self.host
            .peek(&self.instrument)
            .is_none_or(|snapshot| settled(&snapshot, &self.request))
    }
}

impl Drop for Outstanding {
    fn drop(&mut self) {
        let Some(permit) = self.permit.take() else {
            return;
        };
        if self.is_settled() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (host, instrument, request) = (
            self.host.clone(),
            self.instrument.clone(),
            self.request.clone(),
        );
        runtime.spawn(async move {
            let _permit = permit;
            let give_up = Instant::now() + OUTSTANDING_LIMIT;
            while Instant::now() < give_up {
                tokio::time::sleep(OUTSTANDING_POLL).await;
                let loading = host
                    .peek(&instrument)
                    .is_some_and(|snapshot| !settled(&snapshot, &request));
                if !loading {
                    break;
                }
            }
        });
    }
}
