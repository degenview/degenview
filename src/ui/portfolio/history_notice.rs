//! What a value history says when it leaves assets out or starts late: the "Incomplete" badge
//! beside a chart or strip, the sentences its tooltip reads, and the empty chart's own reason.
//!
//! The sentences are one per reason (and per venue where the remedy is the venue's), each naming
//! the assets it is about and what the person can do. A badge is laid out in the room it is given:
//! the whole badge when it fits, a dot when it does not, so it never covers a title.

use crate::i18n::{join_list, tr, tr_n};
use crate::model::portfolio::gaps::{HistoryGap, UnpricedAsset};
use crate::ui::kit::{self, Tone};
use eframe::egui::{Align, Rect, Sense, Ui, Vec2, pos2};

/// The space between a dot and the hover area around it.
const DOT_BOX: f32 = 16.0;
const DOT_RADIUS: f32 = 4.0;

/// Whether a reason's sentence already names the venue, which is then not repeated when two
/// markets share a ticker.
fn names_the_venue(gap: HistoryGap) -> bool {
    !matches!(gap, HistoryGap::Unreachable | HistoryGap::CutShort)
}

/// One sentence per reason (and per venue, where the sentence names it), the most actionable
/// first. Empty when nothing is left out.
pub(super) fn lines(unpriced: &[UnpricedAsset]) -> Vec<String> {
    let mut groups: Vec<(HistoryGap, Vec<&UnpricedAsset>)> = Vec::new();
    for item in unpriced {
        let same = |(gap, members): &(HistoryGap, Vec<&UnpricedAsset>)| {
            *gap == item.gap
                && (!names_the_venue(*gap) || members[0].asset.source == item.asset.source)
        };
        match groups.iter_mut().find(|group| same(group)) {
            Some((_, members)) => members.push(item),
            None => groups.push((item.gap, vec![item])),
        }
    }
    groups
        .iter()
        .map(|(gap, members)| sentence(*gap, members))
        .collect()
}

/// The tickers of `members`; where two share one, the market, and its venue when the sentence
/// does not already name it.
fn names(members: &[&UnpricedAsset], gap: HistoryGap) -> Vec<String> {
    let tickers: Vec<String> = members
        .iter()
        .map(|item| item.asset.display_ticker())
        .collect();
    members
        .iter()
        .zip(&tickers)
        .map(|(item, ticker)| {
            if tickers.iter().filter(|other| *other == ticker).count() == 1 {
                ticker.clone()
            } else if names_the_venue(gap) {
                item.asset.symbol.clone()
            } else {
                tr!(
                    "{market} on {venue}",
                    market = item.asset.symbol,
                    venue = item.asset.source.display_name()
                )
            }
        })
        .collect()
}

fn sentence(gap: HistoryGap, members: &[&UnpricedAsset]) -> String {
    let count = members.len();
    let assets = join_list(&names(members, gap));
    let venue = members[0].asset.source.display_name();
    match gap {
        HistoryGap::NoKey => tr!(
            "Add your {venue} key in Settings to price {assets}.",
            venue = venue,
            assets = assets
        ),
        HistoryGap::Denied => tr!(
            "{venue} refused the request for {assets}. Check your key and plan in Settings.",
            venue = venue,
            assets = assets
        ),
        HistoryGap::Unreachable => tr_n!(
            count,
            "Prices for {assets} could not be loaded, so this history leaves it out. DegenView tries again later.",
            "Prices for {assets} could not be loaded, so this history leaves them out. DegenView tries again later.",
            assets = assets
        ),
        HistoryGap::Refused => tr!(
            "{venue} could not give prices for {assets}. DegenView tries again later.",
            venue = venue,
            assets = assets
        ),
        HistoryGap::CutShort => tr!(
            "Only the newest prices of {assets} could be loaded, so this history starts after the first purchase. DegenView tries again later.",
            assets = assets
        ),
        HistoryGap::NotListed => tr_n!(
            count,
            "{venue} has no daily prices for {assets}. Remap it in Holdings.",
            "{venue} has no daily prices for {assets}. Remap them in Holdings.",
            venue = venue,
            assets = assets
        ),
        HistoryGap::StartsLate => tr!(
            "{venue} has no older prices for {assets}, so this history starts after the first purchase.",
            venue = venue,
            assets = assets
        ),
    }
}

/// The reason an empty history is empty: the first sentence, for the picture's one line. The
/// badge beside the chart holds the rest.
pub(super) fn why_empty(unpriced: &[UnpricedAsset]) -> Option<String> {
    lines(unpriced).into_iter().next()
}

/// The "Incomplete" badge, in `room`, its tooltip naming what is left out. The whole badge when
/// it fits, a dot when only that does, nothing when not even that does. `side` is the end of
/// `room` it sits at. Nothing when every asset is priced.
pub(super) fn badge(ui: &Ui, room: Rect, side: Align, unpriced: &[UnpricedAsset]) {
    if unpriced.is_empty() {
        return;
    }
    let label = tr!("Incomplete");
    let full = kit::status_badge_size(ui, label);
    let size = if full.x <= room.width() {
        full
    } else if DOT_BOX <= room.width() {
        Vec2::splat(DOT_BOX)
    } else {
        return;
    };
    let left = match side {
        Align::Min => room.left(),
        _ => room.right() - size.x,
    };
    let rect = Rect::from_min_size(pos2(left, room.center().y - size.y / 2.0), size);
    if size == full {
        kit::paint_status_badge(ui, rect.right(), rect.center().y, label, Tone::Warning);
    } else {
        ui.painter()
            .circle_filled(rect.center(), DOT_RADIUS, Tone::Warning.dot());
    }
    ui.interact(rect, ui.id().with("unpriced-history"), Sense::hover())
        .on_hover_text(lines(unpriced).join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DataSource;
    use crate::model::portfolio::{PortfolioAsset, PortfolioCurrency};
    use HistoryGap::{CutShort, NoKey, NotListed, Unreachable};

    fn item(key: &str, symbol: &str, source: DataSource, gap: HistoryGap) -> UnpricedAsset {
        UnpricedAsset {
            asset: PortfolioAsset {
                key: key.into(),
                symbol: symbol.into(),
                name: symbol.into(),
                source,
                quote_currency: PortfolioCurrency::Usd,
                metadata: Default::default(),
            },
            gap,
        }
    }

    #[test]
    fn each_reason_is_one_sentence_that_says_what_to_do() {
        let found = [
            item("alpaca:AAPL", "AAPL", DataSource::Alpaca, NoKey),
            item(
                "binance:BTCUSDT",
                "BTC/USDT",
                DataSource::Binance,
                Unreachable,
            ),
            item(
                "binance:ETHUSDT",
                "ETH/USDT",
                DataSource::Binance,
                Unreachable,
            ),
            item(
                "binance:OLDUSDT",
                "OLD/USDT",
                DataSource::Binance,
                NotListed,
            ),
        ];
        assert_eq!(
            lines(&found),
            [
                "Add your Alpaca (IEX) key in Settings to price AAPL.",
                "Prices for BTC and ETH could not be loaded, so this history leaves them out. DegenView tries again later.",
                "Binance has no daily prices for OLD. Remap it in Holdings.",
            ]
        );
    }

    #[test]
    fn a_sentence_that_names_the_venue_is_one_per_venue() {
        let found = [
            item(
                "binance:OLDUSDT",
                "OLD/USDT",
                DataSource::Binance,
                NotListed,
            ),
            item("okx:GONE", "GONE/USDT", DataSource::Okx, NotListed),
            item("okx:ALSO", "ALSO/USDT", DataSource::Okx, NotListed),
        ];
        assert_eq!(
            lines(&found),
            [
                "Binance has no daily prices for OLD. Remap it in Holdings.",
                "OKX has no daily prices for GONE and ALSO. Remap them in Holdings.",
            ]
        );
    }

    #[test]
    fn two_markets_with_one_ticker_are_told_apart() {
        let found = [
            item(
                "binance:BTCUSDT",
                "BTC/USDT",
                DataSource::Binance,
                Unreachable,
            ),
            item(
                "coinbase:BTC-USD",
                "BTC/USD",
                DataSource::Coinbase,
                Unreachable,
            ),
        ];
        assert_eq!(
            lines(&found),
            [
                "Prices for BTC/USDT on Binance and BTC/USD on Coinbase could not be loaded, so this history leaves them out. DegenView tries again later."
            ]
        );
        // The sentence that names the venue needs no venue beside the market.
        let same_venue = [
            item(
                "binance:BTCUSDT",
                "BTC/USDT",
                DataSource::Binance,
                NotListed,
            ),
            item(
                "binance:BTCUSDC",
                "BTC/USDC",
                DataSource::Binance,
                NotListed,
            ),
        ];
        assert_eq!(
            lines(&same_venue),
            ["Binance has no daily prices for BTC/USDT and BTC/USDC. Remap them in Holdings."]
        );
    }

    #[test]
    fn a_history_cut_short_says_it_starts_late_and_will_be_asked_again() {
        let found = [item(
            "binance:BTCUSDT",
            "BTC/USDT",
            DataSource::Binance,
            CutShort,
        )];
        let text = lines(&found).remove(0);
        assert!(text.contains("starts after the first purchase"), "{text}");
        assert!(text.contains("tries again later"), "{text}");
        assert_eq!(why_empty(&found), Some(text));
        assert_eq!(why_empty(&[]), None);
    }
}
