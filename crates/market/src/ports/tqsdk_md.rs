//! Shinny's DIFF market-data WebSocket (chart klines, instrument query, watchlist quotes). The
//! app implements it with a client that speaks permessage-deflate; venues only describe what to
//! ask for.

use crate::error::ProviderError;
use crate::tqsdk::FuturesAsset;
use degenview_market_core::Kline;
use degenview_market_core::market::quote::SourceQuote;
use std::collections::HashMap;

pub struct TqSdkSession {
    pub access_token: String,
    pub md_url: String,
    pub expires_in_secs: u64,
}

pub trait TqSdkMd: Send + Sync {
    fn authenticate(
        &self,
        username: &str,
        password: &str,
    ) -> Result<TqSdkSession, ProviderError>;

    fn chart_klines(
        &self,
        access_token: &str,
        md_url: &str,
        symbol: &str,
        duration_ms: i64,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError>;

    fn ins_query(
        &self,
        access_token: &str,
        md_url: &str,
    ) -> Result<Vec<FuturesAsset>, ProviderError>;

    fn quotes(
        &self,
        access_token: &str,
        md_url: &str,
        symbols: &[String],
    ) -> Result<HashMap<String, SourceQuote>, ProviderError>;
}