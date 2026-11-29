//! What a value history says when it leaves assets out or starts late: the "Incomplete" badge
//! beside a chart or strip, the sentences its tooltip reads, and the empty chart's own reason.
//!
//! The sentences are one per reason (and per venue where the remedy is the venue's), each naming
//! the assets it is about and what the person can do. A badge is laid out in the room it is given:
//! the whole badge when it fits, a dot when it does not, so it never covers a title.

use crate::i18n::{join_list, tr, tr_n};
use crate::model::portfolio::gaps::{HistoryGap, UnpricedAsset};
use crate::ui::kit::time_text::date_text;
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

/// Whether the person can remap the asset: only the Holdings page offers it, and it lists what is
/// held now.
fn can_remap(item: &UnpricedAsset) -> bool {
    item.gap == HistoryGap::NotListed && item.is_held
}

/// Whether two assets are told in one sentence: the same reason, and the same venue, day and
/// remedy where the sentence says them.
fn share_a_sentence(a: &UnpricedAsset, b: &UnpricedAsset) -> bool {
    a.gap == b.gap
        && (!names_the_venue(a.gap) || a.asset.source == b.asset.source)
        && a.since == b.since
        && can_remap(a) == can_remap(b)
}

/// The assets told in one sentence each, the most actionable reason first.
fn groups(unpriced: &[UnpricedAsset]) -> Vec<Vec<&UnpricedAsset>> {
    let mut groups: Vec<Vec<&UnpricedAsset>> = Vec::new();
    for item in unpriced {
        match groups
            .iter_mut()
            .find(|members| share_a_sentence(members[0], item))
        {
            Some(members) => members.push(item),
            None => groups.push(vec![item]),
        }
    }
    groups
}

/// One sentence per reason (and per venue, day and remedy, where the sentence says them), the most
/// actionable first. Empty when nothing is left out.
pub(super) fn lines(unpriced: &[UnpricedAsset]) -> Vec<String> {
    groups(unpriced)
        .iter()
        .map(|members| sentence(members))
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

fn sentence(members: &[&UnpricedAsset]) -> String {
    let first = members[0];
    let gap = first.gap;
    let count = members.len();
    let assets = join_list(&names(members, gap));
    let venue = first.asset.source.display_name();
    let date = first.since.map(date_text).unwrap_or_default();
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
        HistoryGap::Blocked => tr!(
            "{venue} refused the request for {assets}: it is not available in every country, and it refuses a client that asks too often. DegenView tries again later.",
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
        HistoryGap::CutShort => tr_n!(
            count,
            "Prices for {assets} could only be loaded from {date} on, so this history leaves out the days you held it before then. DegenView tries again later.",
            "Prices for {assets} could only be loaded from {date} on, so this history leaves out the days you held them before then. DegenView tries again later.",
            assets = assets,
            date = date
        ),
        HistoryGap::NotListed if can_remap(first) => tr_n!(
            count,
            "{venue} has no daily prices for {assets}. Remap it in Holdings.",
            "{venue} has no daily prices for {assets}. Remap them in Holdings.",
            venue = venue,
            assets = assets
        ),
        HistoryGap::NotListed => tr_n!(
            count,
            "{venue} has no daily prices for {assets}, so this history cannot value it.",
            "{venue} has no daily prices for {assets}, so this history cannot value them.",
            venue = venue,
            assets = assets
        ),
        HistoryGap::StartsLate => tr_n!(
            count,
            "{venue} has no prices for {assets} before {date}, so this history leaves out the days you held it before then.",
            "{venue} has no prices for {assets} before {date}, so this history leaves out the days you held them before then.",
            venue = venue,
            assets = assets,
            date = date
        ),
    }
}

/// The reason an empty history is empty: the first sentence, for the picture's one line. The
/// badge beside the chart holds the rest.
pub(super) fn why_empty(unpriced: &[UnpricedAsset]) -> Option<String> {
    groups(unpriced).first().map(|members| sentence(members))
}

/// What the badge is drawn as in the room it is given.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fit {
    /// The whole badge, with its label.
    Badge(Rect),
    /// Only a dot: the label does not fit.
    Dot(Rect),
}

/// How a badge `full` wide fits in `room`, at the `side` end of it: whole when it fits, a dot when
/// only that does, and not at all when not even that does, so it never covers what is beside it.
fn fit(full: Vec2, room: Rect, side: Align) -> Option<Fit> {
    let (size, dot) = if full.x <= room.width() {
        (full, false)
    } else if DOT_BOX <= room.width() {
        (Vec2::splat(DOT_BOX), true)
    } else {
        return None;
    };
    let left = match side {
        Align::Min => room.left(),
        _ => room.right() - size.x,
    };
    let rect = Rect::from_min_size(pos2(left, room.center().y - size.y / 2.0), size);
    Some(if dot {
        Fit::Dot(rect)
    } else {
        Fit::Badge(rect)
    })
}

/// The "Incomplete" badge, in `room`, its tooltip naming what is left out (written only while it
/// is shown: the badge is drawn every frame). `side` is the end of `room` it sits at (see [`fit`]).
/// Nothing when every asset is priced.
pub(super) fn badge(ui: &Ui, room: Rect, side: Align, unpriced: &[UnpricedAsset]) {
    if unpriced.is_empty() {
        return;
    }
    let label = tr!("Incomplete");
    let Some(fit) = fit(kit::status_badge_size(ui, label), room, side) else {
        return;
    };
    let rect = match fit {
        Fit::Badge(rect) => {
            kit::paint_status_badge(ui, rect.right(), rect.center().y, label, Tone::Warning);
            rect
        }
        Fit::Dot(rect) => {
            ui.painter()
                .circle_filled(rect.center(), DOT_RADIUS, Tone::Warning.dot());
            rect
        }
    };
    ui.interact(rect, ui.id().with("unpriced-history"), Sense::hover())
        .on_hover_ui(|ui| {
            ui.label(lines(unpriced).join("\n"));
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DataSource;
    use crate::model::portfolio::{PortfolioAsset, PortfolioCurrency};
    use HistoryGap::{Blocked, CutShort, NoKey, NotListed, StartsLate, Unreachable};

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
            is_held: true,
            since: gap.begins_late().then_some(DAY),
        }
    }

    /// 2025-03-05, which the dated sentences name.
    const DAY: i64 = 1_741_132_800_000;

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
    fn a_blocked_venue_is_told_apart_from_a_refused_key() {
        let found = [item("gate:XUSDT", "X/USDT", DataSource::Gate, Blocked)];
        let text = lines(&found).remove(0);
        assert_eq!(
            text,
            "Gate.io refused the request for X: it is not available in every country, and it refuses a client that asks too often. DegenView tries again later."
        );
        assert!(!text.contains("key"), "{text}");
    }

    #[test]
    fn an_asset_that_is_not_held_any_more_is_not_sent_to_holdings() {
        let mut sold = item(
            "binance:OLDUSDT",
            "OLD/USDT",
            DataSource::Binance,
            NotListed,
        );
        sold.is_held = false;
        let text = lines(&[sold.clone()]).remove(0);
        assert_eq!(
            text,
            "Binance has no daily prices for OLD, so this history cannot value it."
        );
        assert!(!text.contains("Holdings"), "{text}");
        // Held and not held are different advice, so two sentences.
        let held = item(
            "binance:NEWUSDT",
            "NEW/USDT",
            DataSource::Binance,
            NotListed,
        );
        assert_eq!(lines(&[held, sold]).len(), 2);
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
    fn a_history_that_begins_late_names_the_day_and_what_it_leaves_out() {
        let cut = [item(
            "binance:BTCUSDT",
            "BTC/USDT",
            DataSource::Binance,
            CutShort,
        )];
        let text = lines(&cut).remove(0);
        assert_eq!(
            text,
            "Prices for BTC could only be loaded from Mar 5, 2025 on, so this history leaves out the days you held it before then. DegenView tries again later."
        );
        assert_eq!(why_empty(&cut), Some(text));
        assert_eq!(why_empty(&[]), None);

        let late = [
            item("mexc:NEWUSDT", "NEW/USDT", DataSource::Mexc, StartsLate),
            item("mexc:ALSOUSDT", "ALSO/USDT", DataSource::Mexc, StartsLate),
        ];
        assert_eq!(
            lines(&late),
            [
                "MEXC has no prices for NEW and ALSO before Mar 5, 2025, so this history leaves out the days you held them before then."
            ]
        );
        // Another day is another sentence.
        let mut earlier = late[1].clone();
        earlier.since = Some(DAY - 86_400_000);
        assert_eq!(lines(&[late[0].clone(), earlier]).len(), 2);
    }

    fn room(width: f32) -> Rect {
        Rect::from_min_size(pos2(100.0, 10.0), Vec2::new(width, 20.0))
    }

    #[test]
    fn the_badge_is_whole_when_it_fits_a_dot_when_only_that_does_and_nothing_otherwise() {
        let full = Vec2::new(74.0, 18.0);
        let Some(Fit::Badge(whole)) = fit(full, room(200.0), Align::Max) else {
            panic!("fits whole")
        };
        assert_eq!(whole.size(), full);
        assert_eq!(whole.right(), 300.0, "at the end it was given");
        assert_eq!(whole.center().y, 20.0);

        let Some(Fit::Badge(left)) = fit(full, room(74.0), Align::Min) else {
            panic!("exactly its width fits")
        };
        assert_eq!(left.left(), 100.0);

        let Some(Fit::Dot(dot)) = fit(full, room(73.9), Align::Max) else {
            panic!("a dot fits")
        };
        assert_eq!(dot.size(), Vec2::splat(DOT_BOX));
        assert!(room(73.9).contains_rect(dot), "never outside the room");

        assert_eq!(fit(full, room(DOT_BOX - 0.1), Align::Max), None);
        assert_eq!(fit(full, room(0.0), Align::Min), None);
    }
}
