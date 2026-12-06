use crate::service::tqsdk::{
    chart_klines, ins_query_catalog, md_quotes, request_token, resolve_md_url,
};
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market::ports::tqsdk_md::{TqSdkMd, TqSdkSession};
use degenview_market::tqsdk::FuturesAsset;
use degenview_market_core::Kline;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::DataSource;
use std::collections::HashMap;

pub struct AppTqSdkMd;

impl TqSdkMd for AppTqSdkMd {
    fn authenticate(
        &self,
        username: &str,
        password: &str,
    ) -> Result<TqSdkSession, ProviderError> {
        let (access_token, expires_in) = request_token(username, password)?;
        let md_url = resolve_md_url(&access_token);
        Ok(TqSdkSession {
            access_token,
            md_url,
            expires_in_secs: expires_in,
        })
    }

    fn chart_klines(
        &self,
        access_token: &str,
        md_url: &str,
        symbol: &str,
        duration_ms: i64,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError> {
        let _ = (access_token, md_url);
        let duration_secs = duration_ms / 1_000;
        chart_klines(symbol, duration_secs, limit)
    }

    fn ins_query(
        &self,
        access_token: &str,
        md_url: &str,
    ) -> Result<Vec<FuturesAsset>, ProviderError> {
        let _ = (access_token, md_url);
        ins_query_catalog()
    }

    fn quotes(
        &self,
        access_token: &str,
        md_url: &str,
        symbols: &[String],
    ) -> Result<HashMap<String, SourceQuote>, ProviderError> {
        let _ = (access_token, md_url);
        if tqsdk_credentials_missing() {
            return Err(ProviderError::new(DataSource::TqSdk, ErrorKind::MissingKey));
        }
        md_quotes(symbols)
    }
}

fn tqsdk_credentials_missing() -> bool {
    crate::service::keychain::api_keys::tqsdk_credentials().is_none()
}