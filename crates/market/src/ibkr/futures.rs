//! CME Group futures: which months the program lists, the front month cut from them, and how they
//! are searched. The products and the roll rule are `degenview_market_core::market::cme`'s.
//!
//! A front month (`ES1!`) is not asked of the program as its own contract (`CONTFUT`): the program
//! serves no older page of one and streams no updates for it. Its bars are cut from the months that
//! were in front, each asked by itself and kept for the days it was in front, so history pages and
//! the newest bars stream like any other market's.

use super::Ibkr;
use super::wire::provider_error;
use crate::error::{ErrorKind, ProviderError};
use crate::venue::search::{NAME_SEPARATOR, SearchResult};
use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::cme::{self, Month, Product, Segment, Term};
use degenview_market_core::market::contract;
use degenview_market_core::{DataSource, Kline, Timeframe};

const DAY_MS: i64 = 86_400_000;
/// The months of a product a search for its root lists beside the front one.
const MONTHS_OFFERED: usize = 4;
/// Months in a row without a bar at which the history has ended: the program keeps expired
/// futures for two years.
const EMPTY_MONTHS: usize = 2;
/// The most requests one month of a front month is read in.
const MOST_PARTS: usize = 8;

impl Ibkr {
    /// The months of `product` that take a turn in front, oldest first.
    fn chain(&self, product: &Product) -> Result<Vec<Segment>, ProviderError> {
        let listed = self.gateway.futures(product.root).map_err(provider_error)?;
        let segments = product.segments(&listed);
        if segments.is_empty() {
            return Err(ProviderError::new(
                DataSource::Ibkr,
                ErrorKind::UnknownSymbol,
            ));
        }
        Ok(segments)
    }

    /// The trading day now, for `product`'s session.
    fn today(&self, product: &Product) -> i64 {
        product.contract.grid.trading_day_of(self.clock.now_ms())
    }

    /// The month of `product` in front today.
    pub(super) fn front_month(&self, product: &Product) -> Result<Month, ProviderError> {
        let segments = self.chain(product)?;
        Ok(segments[front(&segments, self.today(product))].listed.month)
    }

    /// Up to `limit` bars of the front month of `product` before `before`, or the newest.
    pub(super) fn continuous_page(
        &self,
        product: &Product,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let segments = self.chain(product)?;
        let today = front(&segments, self.today(product));
        let grid = product.contract.grid;
        // A day's candle sits at the UTC midnight of its date; a shorter one inside its session.
        let day_of = |ms: i64| {
            if base == Timeframe::DAY_1 {
                ms.div_euclid(DAY_MS)
            } else {
                grid.trading_day_of(ms)
            }
        };
        let start_of = |day: i64| {
            if base == Timeframe::DAY_1 {
                day.saturating_mul(DAY_MS)
            } else {
                grid.session_start_ms(day)
            }
        };
        let newest = before.map_or(today, |before| {
            front(&segments, day_of(before - 1)).min(today)
        });
        let mut candles: Vec<Kline> = Vec::new();
        let mut empty = 0;
        for index in (0..=newest).rev() {
            let segment = segments[index];
            let from = start_of(segment.first_day);
            let end = start_of(segment.last_day + 1);
            // The month in front today is asked for its newest bars, which stay current.
            let ask_before = match before {
                None if index == today => None,
                _ => Some(before.map_or(end, |before| before.min(end))),
            };
            let id = product.month_id(segment.listed.month);
            let (mut page, whole) = self.month_since(
                &id,
                base,
                limit - candles.len(),
                ask_before,
                from,
                index < today,
            )?;
            empty = if page.is_empty() { empty + 1 } else { 0 };
            page.append(&mut candles);
            candles = page;
            // The month before must not follow one that was not read back to its take-over.
            if !whole || candles.len() >= limit || empty >= EMPTY_MONTHS {
                break;
            }
        }
        Ok(candles)
    }

    /// Up to `limit` bars of the month `id` before `before` that are not older than `from`. A
    /// thin market's answer can hold fewer bars than asked and still not reach `from`, so the
    /// month is asked again from where each answer began: the month before must not follow a hole.
    fn month_since(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
        from: i64,
        over: bool,
    ) -> Result<(Vec<Kline>, bool), ProviderError> {
        let mut before = before;
        let mut candles: Vec<Kline> = Vec::new();
        for _ in 0..MOST_PARTS {
            let wanted = limit - candles.len();
            let mut part = self.bars_of(id, base, wanted, before, over)?;
            let oldest = part.first().map(|candle| candle.open_time);
            let done = part.len() >= wanted || oldest.is_none_or(|oldest| oldest <= from);
            part.retain(|candle| candle.open_time >= from);
            part.append(&mut candles);
            candles = part;
            if done {
                return Ok((candles, true));
            }
            before = oldest;
        }
        Ok((candles, false))
    }

    /// Up to `limit` bars of one contract month. An expired one is asked from where it stopped:
    /// the program has nothing newer.
    pub(super) fn month_page(
        &self,
        product: &Product,
        month: Month,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let id = product.month_id(month);
        let listed = self.gateway.futures(product.root).map_err(provider_error)?;
        let today = self.today(product);
        let expired = listed
            .iter()
            .find(|listed| listed.month == month && listed.last_trade_day < today)
            .map(|listed| (listed.last_trade_day + 1) * DAY_MS);
        let over = expired.is_some();
        let before = match expired {
            Some(end) => Some(before.map_or(end, |before| before.min(end))),
            None => before,
        };
        self.bars_of(&id, base, limit, before, over)
    }

    /// What `query` names as a future, if it does.
    pub(super) fn typed_future(&self, query: &str) -> Option<(&'static Product, Option<Term>)> {
        let (year, ..) = civil_from_days(self.clock.now_ms().div_euclid(DAY_MS));
        cme::typed(query, u16::try_from(year).ok()?)
    }

    /// The futures a search for `query` finds: a root (`ES`) with its coming months, else the
    /// front months of the products its name or ticker matches.
    pub(super) fn matching_futures(&self, query: &str) -> Result<Vec<SearchResult>, ProviderError> {
        if let Some((product, term)) = self.typed_future(query) {
            return self.future_hits(product, term);
        }
        Ok(contract::matching(DataSource::Ibkr, query)
            .map(|contract| hit(contract.symbol, contract.name.to_owned()))
            .collect())
    }

    /// The hits of one product: what `term` names, or the front month and the coming ones.
    pub(super) fn future_hits(
        &self,
        product: &Product,
        term: Option<Term>,
    ) -> Result<Vec<SearchResult>, ProviderError> {
        let segments = self.chain(product)?;
        let today = front(&segments, self.today(product));
        let name = product.contract.name;
        let month_hit = |month: Month| {
            hit(
                &product.month_id(month),
                format!("{name} {}", month.label()),
            )
        };
        let continuous = || hit(product.continuous_id(), name.to_owned());
        Ok(match term {
            Some(Term::Continuous) => vec![continuous()],
            Some(Term::Month(month)) => {
                // Also one outside the roll's cycle, or past: the program has it or it has not.
                let listed = self.gateway.futures(product.root).map_err(provider_error)?;
                listed
                    .iter()
                    .any(|listed| listed.month == month)
                    .then(|| month_hit(month))
                    .into_iter()
                    .collect()
            }
            None => std::iter::once(continuous())
                .chain(
                    segments[today..]
                        .iter()
                        .take(MONTHS_OFFERED)
                        .map(|segment| month_hit(segment.listed.month)),
                )
                .collect(),
        })
    }
}

/// The index of the segment in front on `day`: the last for a day past every one.
fn front(segments: &[Segment], day: i64) -> usize {
    segments
        .iter()
        .position(|segment| segment.last_day >= day)
        .unwrap_or(segments.len().saturating_sub(1))
}

fn hit(id: &str, name: String) -> SearchResult {
    SearchResult::new(DataSource::Ibkr, format!("{id}{NAME_SEPARATOR}{name}"), id)
}
