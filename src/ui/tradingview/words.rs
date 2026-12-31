//! What the TradingView import's sheets say. Pure, so the words are tested without drawing.

use crate::i18n::{tr, tr_n};
use crate::model::tradingview::library::StudyKind;
use crate::model::tradingview::plan::{LeftOut, Unmatched, Usage};

/// The things of a list as one line: `OKX \u{00B7} 3 drawings`.
fn dotted(parts: &[String]) -> String {
    parts.join(" \u{00B7} ")
}

pub fn drawings(count: usize) -> String {
    tr_n!(count, "{count} drawing", "{count} drawings")
}

pub fn charts(count: usize) -> String {
    tr_n!(count, "{count} chart", "{count} charts")
}

pub fn markets(count: usize) -> String {
    tr_n!(count, "{count} market", "{count} markets")
}

pub fn layouts(count: usize) -> String {
    tr_n!(count, "{count} layout", "{count} layouts")
}

pub fn watchlists(count: usize) -> String {
    tr_n!(count, "{count} watchlist", "{count} watchlists")
}

pub fn scripts(count: usize) -> String {
    tr_n!(count, "{count} script", "{count} scripts")
}

pub fn lines(count: usize) -> String {
    tr_n!(count, "{count} line", "{count} lines")
}

/// How much of each kind there is to add, as one line.
pub fn selected(layouts: usize, watchlists: usize, scripts: usize) -> String {
    let parts: Vec<String> = [
        (layouts, self::layouts as fn(usize) -> String),
        (watchlists, self::watchlists),
        (scripts, self::scripts),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, words)| words(count))
    .collect();
    if parts.is_empty() {
        tr!("Nothing selected").to_owned()
    } else {
        dotted(&parts)
    }
}

/// What uses a symbol.
pub fn usage(exchange: &str, usage: Usage) -> String {
    let mut parts = vec![exchange.to_owned()];
    if usage.charts > 0 {
        parts.push(charts(usage.charts));
    }
    if usage.drawings > 0 {
        parts.push(drawings(usage.drawings));
    }
    // The row has room for what the symbol is on in a layout, or else which lists hold it.
    if parts.len() == 1 && usage.watchlists > 0 {
        parts.push(watchlists(usage.watchlists));
    }
    dotted(&parts)
}

pub fn unmatched(why: Unmatched) -> &'static str {
    match why {
        Unmatched::Derivative => tr!("This perpetual or future isn\u{2019}t available"),
        Unmatched::Venue => tr!("No exchange here lists it"),
        Unmatched::NotFound => tr!("Not found on any exchange"),
        Unmatched::Expression => tr!("A formula, not a single market"),
        Unmatched::NeedsKey => tr!("Not on Yahoo Finance; try Alpaca"),
        Unmatched::Unreachable => tr!("Couldn\u{2019}t reach the exchanges"),
    }
}

/// Something left out or changed, as a sentence of the preview.
pub fn left_out(entry: &LeftOut) -> String {
    match entry {
        LeftOut::NoChart => {
            tr!("None of its charts has a market, so it isn\u{2019}t imported").to_owned()
        }
        LeftOut::Chart { symbol, count } => tr_n!(
            *count,
            "{count} chart of {symbol}, which has no market",
            "{count} charts of {symbol}, which has no market",
            symbol = symbol.as_str()
        ),
        LeftOut::StandIn {
            symbol,
            source,
            market,
        } => tr!(
            "The {symbol} chart: its symbol has no market, so it opens on {market} ({exchange}), \
             where most of the drawings are",
            symbol = symbol.as_str(),
            market = market.as_str(),
            exchange = source.display_name()
        ),
        LeftOut::Comparison(symbol) => tr!(
            "The comparison with {symbol}: it has no market",
            symbol = symbol.as_str()
        ),
        LeftOut::DrawingsOfMarket { symbol, count } => tr_n!(
            *count,
            "{count} drawing on {symbol}, which has no market",
            "{count} drawings on {symbol}, which has no market",
            symbol = symbol.as_str()
        ),
        LeftOut::DrawingsOfTool { class, count } => tr_n!(
            *count,
            "{count} {tool} drawing can\u{2019}t be brought over",
            "{count} {tool} drawings can\u{2019}t be brought over",
            tool = class.as_str()
        ),
        LeftOut::Pictures(count) => tr_n!(
            *count,
            "{count} picture: TradingView keeps it online",
            "{count} pictures: TradingView keeps them online"
        ),
        LeftOut::PositionsWithoutPriceStep(count) => tr_n!(
            *count,
            "{count} position whose price step is unknown",
            "{count} positions whose price step is unknown"
        ),
        LeftOut::BrokenDrawings(count) => tr_n!(
            *count,
            "{count} drawing that couldn\u{2019}t be read",
            "{count} drawings that couldn\u{2019}t be read"
        ),
        LeftOut::CutText(count) => tr_n!(
            *count,
            "Text of {count} drawing is shortened",
            "Text of {count} drawings is shortened"
        ),
        LeftOut::Indicator { name, count: 1 } => {
            tr!("The {name} indicator", name = name.as_str())
        }
        LeftOut::Indicator { name, count } => tr_n!(
            *count,
            "{count} indicator named {name}",
            "{count} indicators named {name}",
            name = name.as_str()
        ),
        LeftOut::UnnamedIndicators(kind, count) => match kind {
            StudyKind::Own => tr_n!(
                *count,
                "{count} script of your own",
                "{count} scripts of your own"
            ),
            StudyKind::Community => {
                tr_n!(
                    *count,
                    "{count} community script",
                    "{count} community scripts"
                )
            }
            StudyKind::Financial => tr_n!(
                *count,
                "{count} financial metric",
                "{count} financial metrics"
            ),
            StudyKind::Other => tr_n!(
                *count,
                "{count} indicator whose name isn\u{2019}t known",
                "{count} indicators whose names aren\u{2019}t known"
            ),
        },
        LeftOut::IndicatorSettings { name, count: 1 } => tr!(
            "{name} is added with its default settings",
            name = name.as_str()
        ),
        LeftOut::IndicatorSettings { name, count } => tr_n!(
            *count,
            "{count} indicator named {name} is added with its default settings",
            "{count} indicators named {name} are added with their default settings",
            name = name.as_str()
        ),
        LeftOut::HiddenCharts(count) => tr_n!(
            *count,
            "{count} chart TradingView keeps but doesn\u{2019}t show",
            "{count} charts TradingView keeps but doesn\u{2019}t show"
        ),
        LeftOut::ChartStyle => {
            tr!("A chart type DegenView doesn\u{2019}t draw: your usual one is used").to_owned()
        }
        LeftOut::Unserved { source, timeframe } => tr!(
            "{source} has no {interval} candles",
            source = source.display_name(),
            interval = timeframe.label()
        ),
        LeftOut::Interval(interval) => tr!(
            "The {interval} interval isn\u{2019}t a timeframe here",
            interval = interval.as_str()
        ),
        LeftOut::SameMarket(count) => tr_n!(
            *count,
            "{count} symbol that is the same market as another",
            "{count} symbols that are the same market as others"
        ),
        LeftOut::ListFull(count) => tr_n!(
            *count,
            "{count} symbol that doesn\u{2019}t fit in one watchlist",
            "{count} symbols that don\u{2019}t fit in one watchlist"
        ),
        LeftOut::OtherMarket {
            source,
            symbol,
            count,
        } => tr_n!(
            *count,
            "{count} drawing is on {symbol} ({exchange}): switch the chart to that market to see it",
            "{count} drawings are on {symbol} ({exchange}): switch the chart to that market to see them",
            symbol = symbol.as_str(),
            exchange = source.display_name()
        ),
        LeftOut::SyncedInLayout(count) => tr_n!(
            *count,
            "{count} drawing is synced in the layout, as in TradingView: every chart of its market shows it",
            "{count} drawings are synced in the layout, as in TradingView: every chart of their market shows them"
        ),
        LeftOut::AlreadyHere(count) => tr_n!(
            *count,
            "{count} drawing was imported before and isn\u{2019}t added again",
            "{count} drawings were imported before and aren\u{2019}t added again"
        ),
        LeftOut::HiddenDrawings(count) => tr_n!(
            *count,
            "{count} drawing is hidden, as in TradingView: show it from the Object tree",
            "{count} drawings are hidden, as in TradingView: show them from the Object tree"
        ),
        LeftOut::HiddenOnInterval(count) => tr_n!(
            *count,
            "{count} drawing isn\u{2019}t shown on its chart\u{2019}s interval, as in TradingView",
            "{count} drawings aren\u{2019}t shown on their chart\u{2019}s interval, as in TradingView"
        ),
        LeftOut::Pinned(count) => tr_n!(
            *count,
            "{count} drawing pinned to the screen can\u{2019}t be brought over",
            "{count} drawings pinned to the screen can\u{2019}t be brought over"
        ),
        LeftOut::PostsEstimated(count) => tr_n!(
            *count,
            "{count} post is placed at an estimated height",
            "{count} posts are placed at an estimated height"
        ),
        LeftOut::PostsPlacing(count) => tr_n!(
            *count,
            "{count} post is still being placed",
            "{count} posts are still being placed"
        ),
        LeftOut::PostsUnplaced(count) => tr_n!(
            *count,
            "{count} post whose place on the chart couldn\u{2019}t be worked out",
            "{count} posts whose place on the chart couldn\u{2019}t be worked out"
        ),
        LeftOut::PercentBands(count) => tr_n!(
            *count,
            "{count} anchored VWAP loses its percentage bands",
            "{count} anchored VWAPs lose their percentage bands"
        ),
        LeftOut::DefaultLevels(count) => tr_n!(
            *count,
            "{count} Fibonacci or Gann drawing uses DegenView\u{2019}s levels",
            "{count} Fibonacci or Gann drawings use DegenView\u{2019}s levels"
        ),
        LeftOut::NoMarket => {
            tr!("None of its symbols has a market, so it isn\u{2019}t imported").to_owned()
        }
        LeftOut::Markets(count) => tr_n!(
            *count,
            "{count} symbol without a market",
            "{count} symbols without a market"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tradingview::TvSymbol;

    #[test]
    fn left_out_things_read_as_sentences() {
        let symbol = TvSymbol::read("A:B").unwrap();
        assert_eq!(
            left_out(&LeftOut::DrawingsOfMarket { symbol, count: 2 }),
            "2 drawings on A:B, which has no market"
        );
        assert_eq!(
            left_out(&LeftOut::DrawingsOfTool {
                class: "Emoji".into(),
                count: 1
            }),
            "1 Emoji drawing can\u{2019}t be brought over"
        );
    }

    #[test]
    fn usage_lists_only_what_there_is() {
        let used = Usage {
            charts: 0,
            drawings: 3,
            watchlists: 1,
        };
        assert_eq!(usage("OKX", used), "OKX \u{00B7} 3 drawings");
        let listed = Usage {
            drawings: 0,
            ..used
        };
        assert_eq!(usage("OKX", listed), "OKX \u{00B7} 1 watchlist");
    }
}
