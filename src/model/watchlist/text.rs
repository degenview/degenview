//! Plain-text watchlist exchange.
//!
//! One entry per line, `SOURCE:SYMBOL`, with `###Title` lines for sections:
//!
//! ```text
//! ###Majors
//! BINANCE:BTCUSDT
//! COINBASE:ETH-USD
//! DEXSCREENER:solana/<pair address>
//! POLYMARKET:<token id>|Will it happen?
//! ```
//!
//! A single line of comma-separated entries, as TradingView exports, is read too.
//! TradingView compatibility is best effort: exchange prefixes DegenView has no
//! provider for are reported as skipped, never guessed at.

use crate::i18n::{tr, tr_n};
use crate::model::labels;
use crate::model::watchlist::{
    MAX_NAME_CHARS, Watchlist, WatchlistEntry, WatchlistError, WatchlistInstrument,
    WatchlistSection,
};
use degenview_data_core::SeriesRef;
use degenview_market_core::market::formula::{self, Formula, FormulaError};
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::market::venue::{self, VenueQuery};
use degenview_market_core::market::{contract, crypto_cap, deriv, index, option, yahoo_listing};
use degenview_market_core::{DataSource, InstrumentId};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Row {
    Section(String),
    Instrument(WatchlistInstrument),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Skipped {
    /// 1-based line (or comma-separated item) in the pasted text.
    pub line: usize,
    pub text: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Parsed {
    pub rows: Vec<Row>,
    pub skipped: Vec<Skipped>,
    /// The text was longer than `MAX_IMPORT_BYTES` or `MAX_IMPORT_LINES`; the rest was left unread.
    pub truncated: bool,
}

/// The most text one import reads. A list holds at most 5,000 items, a line is short.
pub const MAX_IMPORT_BYTES: usize = 1 << 20;
/// The most lines (or comma-separated items) one import reads.
pub const MAX_IMPORT_LINES: usize = 10_000;
/// Skipped lines kept in a report; the rest are only counted.
const MAX_SKIPPED_SHOWN: usize = 200;

/// What an import did, shown once so nothing is dropped silently.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ImportReport {
    pub added: usize,
    pub duplicates: usize,
    pub sections_added: usize,
    pub skipped: Vec<Skipped>,
    /// Lines skipped beyond the `skipped` kept for display.
    pub skipped_not_shown: usize,
    /// Some of the text was not imported: it was too long, or the list filled up.
    pub truncated: bool,
}

impl ImportReport {
    pub fn summary(&self) -> String {
        let mut parts = vec![tr_n!(
            self.added,
            "Added {count} symbol",
            "Added {count} symbols"
        )];
        if self.sections_added > 0 {
            parts.push(tr_n!(
                self.sections_added,
                "{count} section",
                "{count} sections"
            ));
        }
        if self.duplicates > 0 {
            parts.push(tr!("{count} already in the list", count = self.duplicates));
        }
        let skipped = self.skipped.len() + self.skipped_not_shown;
        if skipped > 0 {
            parts.push(tr!("{skipped} skipped", skipped = skipped));
        }
        if self.truncated {
            parts.push(tr!("stopped early: too much to import").to_owned());
        }
        crate::i18n::join_list(&parts)
    }
}

// MARK: Export

/// A file name to suggest for exporting the list `name`: path separators, drive colons and
/// control characters become spaces, so the save dialog never opens on a stray folder or an
/// unusable name. The list keeps its own name.
pub fn export_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = cleaned.trim_start_matches('.').trim();
    let stem: String = cleaned.chars().take(100).collect();
    if stem.is_empty() {
        "Watchlist.txt".to_owned()
    } else {
        format!("{stem}.txt")
    }
}

pub fn export(list: &Watchlist) -> String {
    list.entries
        .iter()
        // A portfolio card is not a market, so it has no line to import back.
        .filter(|entry| !matches!(entry, WatchlistEntry::Instrument(item) if item.card.is_some()))
        .map(|entry| match entry {
            WatchlistEntry::Section(section) => format!("###{}", section.title),
            WatchlistEntry::Instrument(item) => line_for(item),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn line_for(item: &WatchlistInstrument) -> String {
    let id = &item.instrument;
    let qualified = format!("{}:{}", id.source.watchlist_slug(), id.symbol);
    if id.source.is_prediction_market() {
        let title = item
            .display_name
            .as_deref()
            .unwrap_or(&item.name)
            .replace('\n', " ");
        format!("{qualified}|{title}")
    } else {
        qualified
    }
}

// MARK: Import

/// `us_stocks` serves the lines that name a US exchange (`venue::source_for_prefix`).
pub fn parse(text: &str, us_stocks: DataSource) -> Parsed {
    let mut parsed = Parsed::default();
    let mut text = text;
    if text.len() > MAX_IMPORT_BYTES {
        let mut end = MAX_IMPORT_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text = &text[..end];
        parsed.truncated = true;
    }
    // One line holding commas is a comma-separated list; otherwise one item per line.
    let comma_list = text.contains(',')
        && text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .take(2)
            .count()
            == 1;
    let tokens: Box<dyn Iterator<Item = &str>> = if comma_list {
        Box::new(text.split(','))
    } else {
        Box::new(text.lines())
    };
    for (offset, raw) in tokens.enumerate() {
        if offset >= MAX_IMPORT_LINES {
            parsed.truncated = true;
            break;
        }
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        if let Some(title) = token.strip_prefix("###") {
            let title = Watchlist::sanitized_name(title);
            parsed.rows.push(Row::Section(
                if title.is_empty() { "Section" } else { &title }.to_owned(),
            ));
            continue;
        }
        match instrument_from(token, us_stocks) {
            Ok(item) => parsed.rows.push(Row::Instrument(item)),
            Err(reason) => parsed.skipped.push(Skipped {
                line: offset + 1,
                text: token.chars().take(MAX_NAME_CHARS).collect(),
                reason,
            }),
        }
    }
    parsed
}

/// The longest symbol a caller may name; real ones are well under this, a DEX pool aside.
const MAX_SYMBOL_LEN: usize = 128;
/// The longest DEXScreener pool id: a Sui pool is named by both coins' types, some 250 characters.
const MAX_POOL_LEN: usize = 512;
/// The longest pair a crypto venue's id joins (BingX's `NCSKAAPL2USDUSDT` is 16 characters).
const MAX_PAIR_LEN: usize = 40;

/// Checks that `symbol` is shaped like a market on `source` (the import rules) and returns its
/// normalised identity. The shape is all it can check: whether the market exists is only learned
/// when the chart fetches. Prediction markets and CoinMarketCap are not chartable by symbol alone.
pub fn validate_market(source: DataSource, symbol: &str) -> Result<InstrumentId, String> {
    market_item(source, symbol).map(|item| item.instrument)
}

/// [`validate_market`], keeping the row an import would make: the same labels the sidebar shows
/// for a market added from a text list.
pub fn market_item(source: DataSource, symbol: &str) -> Result<WatchlistInstrument, String> {
    let symbol = symbol.trim();
    if symbol.is_empty() {
        return Err("Missing symbol".to_owned());
    }
    // A formula names a venue before each market, and its parser says what it may hold. A bare
    // share in one is Yahoo's, which needs no key.
    if source == DataSource::Formula {
        return match formula::parse(symbol, DataSource::Yahoo) {
            Ok(formula) if formula.is_arithmetic() => Ok(formula_item(&formula)),
            // One market alone is not written wrong, and neither is a stray symbol explained
            // by where it stands.
            Ok(_) | Err(FormulaError::Syntax { .. }) => {
                Err("Not a formula like BINANCE:BTCUSDT/BINANCE:ETHUSDT".to_owned())
            }
            Err(error) => Err(labels::formula_problem(symbol, &error)),
        };
    }
    // A colon separates a venue from a symbol, except where the venue's own ids hold one: a
    // Hyperliquid market (`xyz:SP500`), dxFeed's venue (`/ESH27:XCME`), a DEX pool's coins.
    let colon_is_a_name = matches!(
        source,
        DataSource::Hyperliquid | DataSource::DxFeed | DataSource::DexScreener
    );
    let longest = match source {
        DataSource::DexScreener => MAX_POOL_LEN,
        _ => MAX_SYMBOL_LEN,
    };
    if symbol.chars().count() > longest
        || symbol
            .chars()
            .any(|c| c.is_control() || c == '|' || (c == ':' && !colon_is_a_name))
    {
        return Err("Symbol contains unsupported characters".to_owned());
    }
    if source.is_prediction_market() {
        return Err("Prediction markets need their event details; add them from search".to_owned());
    }
    // The venue's own shapes come first, then a formula. The caller names the venue, so who
    // serves the US exchanges does not enter into it.
    instrument_on(source, symbol.to_owned(), None, source).or_else(|reason| {
        let token = format!("{}:{symbol}", source.watchlist_slug());
        match formula::detect(&token, source) {
            Some(Ok(formula)) => Ok(formula_item(&formula)),
            _ => Err(reason),
        }
    })
}

fn instrument_from(token: &str, us_stocks: DataSource) -> Result<WatchlistInstrument, String> {
    // TradingView's lists write a spread as its formula.
    let (written, title) = token.split_once('|').unwrap_or((token, ""));
    if let Some(Ok(formula)) = formula::detect(written, us_stocks)
        && !written
            .trim()
            .to_uppercase()
            .starts_with(DataSource::Formula.watchlist_slug())
    {
        return Ok(formula_item(&formula));
    }
    let Some(VenueQuery {
        prefix,
        source,
        symbol: rest,
    }) = venue::parse(written, us_stocks)
    else {
        return Err("Missing exchange prefix, expected SOURCE:SYMBOL".to_owned());
    };
    let title = Some(Watchlist::sanitized_name(title)).filter(|title| !title.is_empty());
    if rest.is_empty() {
        return Err("Missing symbol".to_owned());
    }

    let Some(source) = source else {
        if yahoo_listing::is_index_ticker(&prefix, &rest) {
            return Err(tr!("Not an index DegenView charts").to_owned());
        }
        if yahoo_listing::is_shared_exchange(&prefix) {
            return Err(
                tr!("Not a Paris, Amsterdam or Brussels listing DegenView knows").to_owned(),
            );
        }
        return Err(format!("Unsupported exchange {prefix}"));
    };
    instrument_on(source, rest, title, us_stocks)
}

/// The row of `rest`, a symbol written as `source` writes it, or why it is not one. It accepts
/// every shape the venue's search lists, and nothing that would read as more than a name in the
/// venue's address: most of them put it there as it is.
fn instrument_on(
    source: DataSource,
    rest: String,
    title: Option<String>,
    us_stocks: DataSource,
) -> Result<WatchlistInstrument, String> {
    match source {
        // A broker's name, in its own case: `EURUSD.r`, `#AAPL`, `Volatility 75 Index`.
        DataSource::MetaTrader => {
            if rest.chars().count() > 64 || rest.chars().any(char::is_control) {
                return Err(tr!("Not a MetaTrader 5 symbol like EURUSD").to_owned());
            }
            Ok(item(source, &rest, &rest, &rest))
        }
        DataSource::Custom => {
            let Ok(name) = SeriesRef::parse(&rest) else {
                return Err(
                    tr!("Not a custom data symbol like CUSTOM:NAME or CUSTOM:NAME.FIELD")
                        .to_owned(),
                );
            };
            let symbol = name.to_string();
            Ok(item(source, &symbol, &symbol, &symbol))
        }
        DataSource::Deriv => {
            let code = |c: char| c.is_ascii_alphanumeric() || c == '_';
            if !(2..=30).contains(&rest.len()) || !rest.chars().all(code) {
                return Err(
                    tr!("Deriv indices are written by their code, like R_75 or BOOM1000")
                        .to_owned(),
                );
            }
            let name = deriv::find(&rest).map_or(rest.as_str(), |index| index.name);
            Ok(item(source, &rest, name, &rest))
        }
        DataSource::Binance | DataSource::Bybit | DataSource::Bitget | DataSource::BingX => {
            let symbol = rest.to_uppercase();
            // A perpetual's open interest (`BTCUSDT.P_OI`) is named after the perpetual.
            let perpetual = source.open_interest_of(&symbol).unwrap_or(&symbol);
            if !is_pair_name(split_market(perpetual).0, "") {
                return Err(tr!(
                    "Not a {exchange} symbol like BTCUSDT or BTCUSDT.P (dated futures aren't supported)",
                    exchange = source.display_name()
                )
                .to_string());
            }
            Ok(item(source, &symbol, &symbol, &symbol))
        }
        DataSource::Mexc | DataSource::Bitstamp => {
            let symbol = rest.to_uppercase();
            // MEXC names tokenized assets after what backs them: `GOLD(XAUT)USDT`.
            let marks = if source == DataSource::Mexc { "()" } else { "" };
            if !is_pair_name(&symbol, marks) {
                return Err(tr!(
                    "Not a {exchange} spot symbol (perpetuals and futures aren't supported)",
                    exchange = source.display_name()
                )
                .to_string());
            }
            Ok(item(source, &symbol, &symbol, &symbol))
        }
        DataSource::Coinbase
        | DataSource::Okx
        | DataSource::KuCoin
        | DataSource::Bitvavo
        | DataSource::Bitpanda
        | DataSource::Robinhood => {
            let symbol = rest.to_uppercase();
            let valid = symbol.split_once('-').is_some_and(|(base, quote)| {
                [base, quote]
                    .iter()
                    .all(|part| !part.is_empty() && part.chars().all(is_listed_letter))
            });
            if !valid {
                return Err(match source {
                    DataSource::Okx => "OKX spot markets are written BASE-QUOTE, like BTC-USDT",
                    DataSource::Bitvavo => {
                        tr!("Bitvavo markets are written BASE-QUOTE, like BTC-EUR")
                    }
                    DataSource::KuCoin => {
                        tr!("KuCoin markets are written BASE-QUOTE, like BTC-USDT")
                    }
                    DataSource::Bitpanda => {
                        tr!("Bitpanda markets are written BASE-QUOTE, like BTC-EUR")
                    }
                    DataSource::Robinhood => {
                        tr!("Robinhood markets are written BASE-QUOTE, like BTC-USD")
                    }
                    _ => "Coinbase products are written BASE-QUOTE, like BTC-USD",
                }
                .to_owned());
            }
            Ok(item(source, &symbol, &symbol.replace('-', "/"), &symbol))
        }
        DataSource::Gate => {
            let symbol = rest.to_uppercase();
            let valid = symbol.split_once('_').is_some_and(|(base, quote)| {
                [base, quote]
                    .iter()
                    .all(|part| !part.is_empty() && part.chars().all(is_listed_letter))
            });
            if !valid {
                return Err("Gate.io markets are written BASE_QUOTE, like BTC_USDT".to_owned());
            }
            Ok(item(source, &symbol, &symbol.replace('_', "/"), &symbol))
        }
        DataSource::Oanda => {
            let symbol = rest.to_uppercase();
            let valid = symbol.split_once('_').is_some_and(|(base, quote)| {
                [base, quote]
                    .iter()
                    .all(|part| !part.is_empty() && part.chars().all(is_listed_letter))
            });
            if !valid {
                return Err(
                    tr!("Oanda instruments are written BASE_QUOTE, like EUR_USD").to_owned(),
                );
            }
            Ok(item(source, &symbol, &symbol.replace('_', "/"), &symbol))
        }
        DataSource::Tiingo => {
            let symbol = source.display_symbol(&rest);
            if source.quote_asset(&rest).is_none() {
                return Err(tr!("Tiingo instruments are written like EURUSD or XAUUSD").to_owned());
            }
            Ok(item(source, &symbol, &symbol, &symbol))
        }
        DataSource::TwelveData => {
            let symbol = source.display_symbol(&rest);
            if !symbol
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-'))
                || !symbol.chars().any(|c| c.is_ascii_alphanumeric())
            {
                return Err(
                    tr!("Twelve Data markets are written like AAPL, EUR/USD or BTC/USD").to_owned(),
                );
            }
            Ok(item(source, &symbol, &symbol, &symbol))
        }
        DataSource::DxFeed => {
            let symbol = source.display_symbol(&rest);
            // Braces would set attributes of the candles asked for (`AAPL{=d}`).
            if symbol
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '{' | '}'))
            {
                return Err(
                    tr!("dxFeed symbols are written like AAPL, SPX or BTC/USD:CXDXF").to_owned(),
                );
            }
            Ok(item(source, &symbol, &symbol, &symbol))
        }
        DataSource::Biquote => {
            let symbol = source.display_symbol(&rest);
            if !symbol
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return Err(
                    tr!("biquote markets are written like EURUSD, US500 or AAPL").to_owned(),
                );
            }
            Ok(item(source, &symbol, &symbol, &symbol))
        }
        DataSource::Kraken => {
            let valid = rest.split_once('/').is_some_and(|(base, quote)| {
                [base, quote]
                    .iter()
                    .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()))
            });
            if !valid {
                return Err("Kraken markets are written BASE/QUOTE, like BTC/USD".to_owned());
            }
            let symbol = InstrumentId::new(source, rest.as_str()).canonical_symbol();
            Ok(item(source, &symbol, &symbol, &symbol))
        }
        // Names are case-sensitive and kept as typed.
        DataSource::Hyperliquid => {
            if !is_hyperliquid_name(&rest) {
                return Err(tr!(
                    "Hyperliquid markets are written like BTC, xyz:SP500 or PURR/USDC"
                )
                .to_owned());
            }
            Ok(item(source, &rest, &rest, &rest))
        }
        DataSource::Vci => {
            let symbol = source.display_symbol(&rest);
            if !(3..=20).contains(&symbol.len())
                || !symbol.chars().all(|c| c.is_ascii_alphanumeric())
            {
                return Err(tr!("VCI markets are written like FPT or VNINDEX").to_owned());
            }
            Ok(item(source, &symbol, &symbol, &symbol))
        }
        DataSource::Moex => {
            let symbol = source.display_symbol(&rest);
            if !(1..=12).contains(&symbol.len())
                || !symbol.chars().all(|c| c.is_ascii_alphanumeric())
            {
                return Err(tr!("MOEX markets are written like SBER or GAZP").to_owned());
            }
            Ok(item(source, &symbol, &symbol, &symbol))
        }
        DataSource::Yahoo if rest.starts_with('^') => stock_index(&rest),
        DataSource::Yahoo if rest.contains('=') => yahoo_contract(&rest),
        DataSource::Alpaca | DataSource::Yahoo | DataSource::Ibkr => stock(source, &rest),
        DataSource::CoinGecko => {
            let id = rest.to_lowercase();
            if !is_address_word(&id, "-_.") {
                return Err(tr!(
                    "CoinGecko coins are written by their id, like bitcoin or wrapped-bitcoin"
                )
                .to_owned());
            }
            let name = id
                .split('-')
                .filter(|word| !word.is_empty())
                .map(capitalized)
                .collect::<Vec<_>>()
                .join(" ");
            Ok(item(source, &id, &name, &id.to_uppercase()))
        }
        DataSource::DexScreener => {
            // `chain/address`: the address alone is the identity; the chain is looked up.
            let address = match rest.split_once('/') {
                Some((chain, address))
                    if !address.is_empty()
                        && !chain.is_empty()
                        && chain.chars().all(|c| {
                            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-'
                        }) =>
                {
                    address.to_owned()
                }
                _ => rest.clone(),
            };
            if !is_address_word(&address, "-_.:") {
                return Err(tr!(
                    "DEXScreener markets are written as a pool address, like solana/ADDRESS"
                )
                .to_owned());
            }
            Ok(item(source, &address, &address, &address))
        }
        DataSource::Polymarket | DataSource::Kalshi => {
            let Some(title) = title else {
                return Err(
                    "Prediction markets need a title after |; add them from search instead"
                        .to_owned(),
                );
            };
            let mut found = WatchlistInstrument::new(
                InstrumentId::new(source, rest.clone()),
                title.clone(),
                "",
            );
            found.display_name = Some(title);
            Ok(found)
        }
        DataSource::CryptoCap => crypto_cap::find(&rest)
            .map(|cap| item(source, cap.symbol, cap.name, cap.symbol))
            .ok_or_else(|| {
                tr!("Crypto market caps are written TOTAL, TOTAL2, TOTAL3, BTC.D, ETH.D or USDT.D")
                    .to_owned()
            }),
        DataSource::CoinMarketCap => Err("CoinMarketCap index charts aren't markets".to_owned()),
        DataSource::Formula => formula::parse(&rest, us_stocks)
            .map(|formula| formula_item(&formula))
            .map_err(|error| labels::formula_problem(&rest, &error)),
    }
}

/// A formula's row, named by it without the venues.
fn formula_item(formula: &Formula) -> WatchlistInstrument {
    let (id, title) = (formula.canonical(), formula.title());
    item(DataSource::Formula, &id, &title, &title)
}

/// Whether `name` is shaped like a market Hyperliquid lists: a perpetual (`BTC`, `xyz:SP500`) or
/// a spot pair (`PURR/USDC`, `@107`). A `.P` suffix is another venue's way to write a perpetual.
fn is_hyperliquid_name(name: &str) -> bool {
    name.len() <= 40
        && !name.ends_with(".P")
        && name.chars().any(|c| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ":/@-_.".contains(c))
}

/// A letter or digit of an upper-cased market name, in any script: exchanges list coins with
/// Chinese names (`币安人生USDT`).
fn is_listed_letter(c: char) -> bool {
    c.is_alphanumeric() && !c.is_lowercase()
}

/// Whether `pair` is shaped like a pair a venue joins into one id; `marks` are what the venue
/// writes in it besides letters and digits.
fn is_pair_name(pair: &str, marks: &str) -> bool {
    (3..=MAX_PAIR_LEN).contains(&pair.chars().count())
        && pair
            .chars()
            .all(|c| is_listed_letter(c) || marks.contains(c))
}

/// Whether `text` can go into an address as it is: ASCII letters, digits and `marks`, and not
/// dots alone, which would name a directory.
fn is_address_word(text: &str, marks: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii_alphanumeric() || marks.contains(c))
        && text.chars().any(|c| c != '.')
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// A US stock ticker or option contract (`AAPL261218C00200000`), or on Yahoo Finance a listing
/// outside the US that it charts (`RY.TO`, `DCAM.PA`), which Alpaca does not list.
fn stock(source: DataSource, symbol: &str) -> Result<WatchlistInstrument, String> {
    // Interactive Brokers writes a share class with a dot, as Alpaca does.
    let upper = if source == DataSource::Ibkr {
        symbol.to_uppercase().replace('-', ".")
    } else {
        symbol.to_uppercase()
    };
    let abroad = source == DataSource::Yahoo && yahoo_listing::find(&upper).is_some();
    if !abroad && option::parse(&upper).is_none() && !is_us_ticker(source, &upper) {
        return Err("Not a US stock ticker".to_owned());
    }
    Ok(item(source, &upper, &upper, &upper))
}

/// 1-5 letters, then optionally a share class (`BRK.B`, `BF-B`), or what marks a preferred
/// share, warrant, unit or right: Yahoo Finance writes it after a hyphen (`BAC-PK`), Alpaca and
/// Interactive Brokers after a dot (`BAC.PRK`, `BAC.PR.K`, `AMBC.WS`).
fn is_us_ticker(source: DataSource, upper: &str) -> bool {
    let capitals = |part: &str, most: usize| {
        (1..=most).contains(&part.len()) && part.chars().all(|c| c.is_ascii_uppercase())
    };
    let Some((head, class)) = upper.split_once(['.', '-']) else {
        return capitals(upper, 5);
    };
    let issue = if source == DataSource::Yahoo {
        upper[head.len()..].starts_with('-')
            && (matches!(class, "WT" | "WS" | "UN" | "RT")
                || class.strip_prefix('P').is_some_and(|of| capitals(of, 1)))
    } else {
        let (kind, series) = class.split_once('.').unwrap_or((class, ""));
        upper[head.len()..].starts_with('.')
            && (series.is_empty() || capitals(series, 1))
            && (matches!(kind, "PR" | "WS" | "WT" | "UN" | "RT")
                || kind.strip_prefix("PR").is_some_and(|of| capitals(of, 1)))
    };
    capitals(head, 5) && (capitals(class, 1) || issue)
}

/// `^GSPC`: one of the indices Yahoo charts here.
fn stock_index(symbol: &str) -> Result<WatchlistInstrument, String> {
    let index =
        index::find(symbol).ok_or_else(|| tr!("Not an index DegenView charts").to_owned())?;
    Ok(item(
        DataSource::Yahoo,
        index.symbol,
        index.name,
        index.symbol,
    ))
}

/// `GC=F`, `EURUSD=X`: one of the futures and currency pairs Yahoo charts here.
fn yahoo_contract(symbol: &str) -> Result<WatchlistInstrument, String> {
    let contract = contract::find(DataSource::Yahoo, symbol)
        .ok_or_else(|| tr!("Not a future or currency pair DegenView charts").to_owned())?;
    Ok(item(
        DataSource::Yahoo,
        contract.symbol,
        contract.name,
        contract.symbol,
    ))
}

fn item(source: DataSource, symbol: &str, name: &str, label: &str) -> WatchlistInstrument {
    WatchlistInstrument::new(InstrumentId::new(source, symbol), name, label)
}

/// Adds every valid row of `parsed` to `list`. Sections are reused by title, instruments
/// already present are counted, bad rows are reported and never block good ones.
pub fn import_into(list: &mut Watchlist, parsed: &Parsed) -> Result<ImportReport, WatchlistError> {
    let mut skipped = parsed.skipped.clone();
    let not_shown = skipped.len().saturating_sub(MAX_SKIPPED_SHOWN);
    skipped.truncate(MAX_SKIPPED_SHOWN);
    let mut report = ImportReport {
        skipped,
        skipped_not_shown: not_shown,
        truncated: parsed.truncated,
        ..ImportReport::default()
    };
    let mut current_section = None;
    let mut keys: std::collections::HashSet<String> = list
        .instruments()
        .map(|item| item.instrument.key())
        .collect();
    for row in &parsed.rows {
        let outcome = match row {
            Row::Section(title) => {
                let existing: Option<&WatchlistSection> = list
                    .sections()
                    .find(|section| section.title.to_lowercase() == title.to_lowercase());
                if let Some(existing) = existing {
                    current_section = Some(existing.id);
                    Ok(())
                } else {
                    list.add_section(title, None).map(|section| {
                        current_section = Some(section.id);
                        report.sections_added += 1;
                    })
                }
            }
            Row::Instrument(item) => {
                if !keys.insert(item.instrument.key()) {
                    report.duplicates += 1;
                    Ok(())
                } else {
                    list.add_checked(item.clone(), current_section).map(|()| {
                        report.added += 1;
                    })
                }
            }
        };
        match outcome {
            Ok(()) => {}
            // A full list keeps what fit and says so.
            Err(WatchlistError::ListFull) => {
                report.truncated = true;
                break;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list read with Alpaca serving the US exchanges.
    fn parse(text: &str) -> Parsed {
        super::parse(text, DataSource::Alpaca)
    }

    #[test]
    fn a_portfolio_card_is_left_out_of_the_text_export() {
        use crate::model::portfolio::card::{CardKind, PortfolioCard};
        let mut list = Watchlist::new("Mixed");
        list.add(
            WatchlistInstrument::new(
                InstrumentId::new(DataSource::Binance, "BTCUSDT"),
                "BTC",
                "BTC",
            ),
            None,
        )
        .unwrap();
        list.add(
            WatchlistInstrument::for_card(PortfolioCard::new(CardKind::Allocation, None), "All"),
            None,
        )
        .unwrap();
        let text = export(&list);
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.ends_with("BTCUSDT"), "{text}");
    }

    fn instruments(parsed: &Parsed) -> Vec<(String, String)> {
        parsed
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Instrument(item) => Some((
                    item.instrument.source.watchlist_slug().to_owned(),
                    item.instrument.symbol.clone(),
                )),
                Row::Section(_) => None,
            })
            .collect()
    }

    #[test]
    fn a_yahoo_index_imports_under_its_name_and_exports_as_it_came() {
        let parsed = parse("YAHOO:^gspc\nYAHOO:^TNX\nALPACA:^GSPC");
        assert_eq!(
            instruments(&parsed),
            [("YAHOO".to_owned(), "^GSPC".to_owned())]
        );
        assert_eq!(parsed.skipped.len(), 2, "{:?}", parsed.skipped);
        let Row::Instrument(index) = &parsed.rows[0] else {
            panic!("expected the index row");
        };
        assert_eq!(index.name, "S&P 500");
        assert_eq!(line_for(index), "YAHOO:^GSPC");
    }

    #[test]
    fn a_yahoo_future_or_currency_pair_imports_under_its_name_and_exports_as_it_came() {
        let parsed = parse("YAHOO:gc=f\nYAHOO:EURUSD=X\nYAHOO:LE=F\nALPACA:GC=F");
        assert_eq!(
            instruments(&parsed),
            [("YAHOO", "GC=F"), ("YAHOO", "EURUSD=X")]
                .map(|(source, symbol)| (source.to_owned(), symbol.to_owned()))
        );
        assert_eq!(parsed.skipped.len(), 2, "{:?}", parsed.skipped);
        let Row::Instrument(gold) = &parsed.rows[0] else {
            panic!("expected the future's row");
        };
        assert_eq!(gold.name, "Gold");
        assert_eq!(line_for(gold), "YAHOO:GC=F");
    }

    #[test]
    fn a_yahoo_listing_abroad_imports_and_exports_as_yahoo_writes_it() {
        let text = "YAHOO:ry.to\nYAHOO:asml.as\nXETR:SAP\n\
                    YAHOO:DCAM.PA\nYAHOO:AP-UN.TO\nYAHOO:3USL.MI\n\
                    TSX:ENB\ntsx:bbd.b\nTSXV:DEF\nYAHOO:ECOPETROL.CL\nBVC:ECOPETROL\n\
                    TWSE:2330\nYAHOO:6488.two\nYAHOO:^n225";
        let expected = "YAHOO:RY.TO\nYAHOO:ASML.AS\nYAHOO:SAP.DE\n\
                        YAHOO:DCAM.PA\nYAHOO:AP-UN.TO\nYAHOO:3USL.MI\n\
                        YAHOO:ENB.TO\nYAHOO:BBD-B.TO\nYAHOO:DEF.V\nYAHOO:ECOPETROL.CL\n\
                        YAHOO:2330.TW\nYAHOO:6488.TWO\nYAHOO:^N225";
        let mut list = Watchlist::new("L");
        let report = import_into(&mut list, &parse(text)).unwrap();
        assert!(report.skipped.is_empty(), "{:?}", report.skipped);
        assert_eq!(export(&list), expected);
        let mut copy = Watchlist::new("Copy");
        import_into(&mut copy, &parse(&export(&list))).unwrap();
        assert_eq!(export(&copy), expected);
        // The MCP tools and alerts read a symbol the same way.
        assert_eq!(
            validate_market(DataSource::Yahoo, "ry.to").map(|id| id.symbol),
            Ok("RY.TO".to_owned())
        );
        assert_eq!(
            validate_market(DataSource::Yahoo, "ecopetrol.cl").map(|id| id.symbol),
            Ok("ECOPETROL.CL".to_owned())
        );
        // A title after the ticker leaves the ticker its suffix, and an exchange's index is skipped.
        let titled = parse("XETR:SAP|SAP SE\nXETR:DAX\nSIX:SMI|Swiss\nTWSE:TAIEX|Taiwan");
        assert_eq!(
            instruments(&titled),
            [("YAHOO", "SAP.DE"), ("YAHOO", "^TWII")]
                .map(|(source, symbol)| (source.to_owned(), symbol.to_owned()))
        );
        assert_eq!(titled.skipped.len(), 2, "{:?}", titled.skipped);
        // TradingView's one name for Paris, Amsterdam and Brussels: the ticker says which, and one
        // the app's list lacks is skipped with why.
        let euronext = parse("EURONEXT:ASML\nEURONEXT:MC\nEURONEXT:NOSUCH");
        assert_eq!(
            instruments(&euronext),
            [
                ("YAHOO".to_owned(), "ASML.AS".to_owned()),
                ("YAHOO".to_owned(), "MC.PA".to_owned())
            ]
        );
        assert_eq!(euronext.skipped.len(), 1, "{:?}", euronext.skipped);
        // Alpaca lists none of them, and an exchange Yahoo has no support for here is refused.
        assert!(validate_market(DataSource::Alpaca, "RY.TO").is_err());
        assert!(validate_market(DataSource::Yahoo, "SAP.ST").is_err());
        assert!(validate_market(DataSource::Yahoo, "7203.T").is_err());
        assert!(validate_market(DataSource::Yahoo, "^KS11").is_err());
        assert!(validate_market(DataSource::Yahoo, ".TO").is_err());
    }

    #[test]
    fn hyperliquid_names_keep_their_case_and_their_colon() {
        let parsed = parse(
            "HYPERLIQUID:kPEPE\nHYPERLIQUID:xyz:SP500\nHYPERLIQUID:PURR/USDC\n\
             HYPERLIQUID:@107\nHYPERLIQUID:BTCUSDC.P",
        );
        assert_eq!(
            instruments(&parsed),
            [
                ("HYPERLIQUID", "kPEPE"),
                ("HYPERLIQUID", "xyz:SP500"),
                ("HYPERLIQUID", "PURR/USDC"),
                ("HYPERLIQUID", "@107"),
            ]
            .map(|(source, symbol)| (source.to_owned(), symbol.to_owned()))
        );
        assert_eq!(parsed.skipped.len(), 1, "{:?}", parsed.skipped);
        assert_eq!(
            validate_market(DataSource::Hyperliquid, "xyz:SP500").map(|id| id.symbol),
            Ok("xyz:SP500".to_owned())
        );
        assert!(validate_market(DataSource::Binance, "xyz:SP500").is_err());
    }

    #[test]
    fn parses_each_documented_form() {
        let parsed = parse(
            "###Majors\nBINANCE:btcusdt\nCOINBASE:eth-usd\nDEXSCREENER:solana/PairAddr1\n\
             COINGECKO:Bitcoin-Cash\nPOLYMARKET:123456|Will it happen?\nNASDAQ:aapl\nALPACA:brk.b",
        );
        assert!(parsed.skipped.is_empty(), "{:?}", parsed.skipped);
        assert_eq!(parsed.rows[0], Row::Section("Majors".to_owned()));
        assert_eq!(
            instruments(&parsed),
            [
                ("BINANCE", "BTCUSDT"),
                ("COINBASE", "ETH-USD"),
                ("DEXSCREENER", "PairAddr1"),
                ("COINGECKO", "bitcoin-cash"),
                ("POLYMARKET", "123456"),
                ("ALPACA", "AAPL"),
                ("ALPACA", "BRK.B"),
            ]
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
        );
        let Row::Instrument(cash) = &parsed.rows[4] else {
            panic!("expected CoinGecko row");
        };
        assert_eq!(cash.name, "Bitcoin Cash");
        assert_eq!(cash.label, "BITCOIN-CASH");
        let Row::Instrument(market) = &parsed.rows[5] else {
            panic!("expected Polymarket row");
        };
        assert_eq!(market.display_name.as_deref(), Some("Will it happen?"));
    }

    #[test]
    fn a_moscow_exchange_share_is_imported_by_its_ticker() {
        let parsed = parse("MOEX:sber\nMOEX:SBERP\nMOEX:T\nMOEX:bad ticker!\nMOEX:ABCDEFGHIJKLM");
        assert_eq!(
            instruments(&parsed),
            [("MOEX", "SBER"), ("MOEX", "SBERP"), ("MOEX", "T")]
                .map(|(a, b)| (a.to_owned(), b.to_owned()))
        );
        assert_eq!(parsed.skipped.len(), 2, "{:?}", parsed.skipped);
    }

    #[test]
    fn a_single_comma_separated_line_is_read_as_tradingview_exports_it() {
        let parsed = parse("###Tech,NASDAQ:AAPL,NYSE:KO,BINANCE:BTCUSDT");
        assert_eq!(parsed.rows.len(), 4);
        assert!(parsed.skipped.is_empty());
        // Several lines with a comma inside one are not split.
        let multi = parse("BINANCE:BTCUSDT\nPOLYMARKET:1|Yes, maybe");
        assert_eq!(multi.rows.len(), 2);
    }

    #[test]
    fn a_perpetual_is_imported_and_exported_as_it_is_written() {
        let parsed = parse("BINANCE:BTCUSDT.P\nbinance:ethusdt.p\nMEXC:BTCUSDT.P");
        let symbols: Vec<String> = parsed
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Instrument(item) => Some(line_for(item)),
                Row::Section(_) => None,
            })
            .collect();
        assert_eq!(symbols, ["BINANCE:BTCUSDT.P", "BINANCE:ETHUSDT.P"]);
        assert_eq!(parsed.skipped.len(), 1, "MEXC has no perpetuals here");
    }

    #[test]
    fn unsupported_rows_are_reported_with_their_line_and_never_block_good_ones() {
        let parsed = parse(
            "BINANCE:BTCUSDT\nCME:ES1!\nBTC\nBINANCE:BTCUSDT_261225\nCOINBASE:BTCUSD\nPOLYMARKET:9\n\
             CMC:fear\nNASDAQ:TOOLONGX\nBINANCE:\n\nBINANCE:ETHUSDT",
        );
        assert_eq!(parsed.rows.len(), 2);
        let reasons: Vec<(usize, &str)> = parsed
            .skipped
            .iter()
            .map(|skipped| (skipped.line, skipped.reason.as_str()))
            .collect();
        assert_eq!(
            reasons,
            [
                (2, "Unsupported exchange CME"),
                (3, "Missing exchange prefix, expected SOURCE:SYMBOL"),
                (
                    4,
                    "Not a Binance symbol like BTCUSDT or BTCUSDT.P (dated futures aren't supported)"
                ),
                (5, "Coinbase products are written BASE-QUOTE, like BTC-USD"),
                (
                    6,
                    "Prediction markets need a title after |; add them from search instead"
                ),
                (7, "CoinMarketCap index charts aren't markets"),
                (8, "Not a US stock ticker"),
                (9, "Missing symbol"),
            ]
        );
    }

    #[test]
    fn okx_rows_are_spot_pairs_written_base_dash_quote() {
        let parsed = parse("OKX:btc-usdt\nOKX:BTCUSDT\nOKX:BTC-USDT-SWAP");
        assert_eq!(parsed.rows.len(), 1);
        let Row::Instrument(item) = &parsed.rows[0] else {
            panic!("an instrument");
        };
        assert_eq!(item.instrument.key(), "OKX:BTC-USDT");
        assert_eq!(item.name, "BTC/USDT");
        let reasons: Vec<&str> = parsed
            .skipped
            .iter()
            .map(|skipped| skipped.reason.as_str())
            .collect();
        assert_eq!(
            reasons,
            ["OKX spot markets are written BASE-QUOTE, like BTC-USDT"; 2]
        );
    }

    #[test]
    fn mexc_rows_are_spot_symbols_written_without_a_separator() {
        let parsed = parse("MEXC:btcusdt\nMEXC:BTCUSDT.P\nMEXC:BTC_USDT");
        assert_eq!(parsed.rows.len(), 1);
        let Row::Instrument(item) = &parsed.rows[0] else {
            panic!("an instrument");
        };
        assert_eq!(item.instrument.key(), "MEXC:BTCUSDT");
        assert_eq!(
            parsed
                .skipped
                .iter()
                .map(|skipped| skipped.reason.as_str())
                .collect::<Vec<_>>(),
            ["Not a MEXC spot symbol (perpetuals and futures aren't supported)"; 2]
        );
    }

    #[test]
    fn a_bitstamp_perpetual_is_refused_as_no_spot_symbol() {
        let parsed = parse("BITSTAMP:BTCUSD.P");
        assert!(parsed.rows.is_empty());
        assert_eq!(
            parsed.skipped[0].reason,
            "Not a Bitstamp spot symbol (perpetuals and futures aren't supported)"
        );
    }

    #[test]
    fn oanda_rows_are_instruments_written_base_underscore_quote() {
        let parsed = parse("OANDA:eur_usd\nOANDA:EURUSD\nOANDA:EUR-USD\nOANDA:EUR_USD_PERP");
        assert_eq!(parsed.rows.len(), 1);
        let Row::Instrument(item) = &parsed.rows[0] else {
            panic!("an instrument");
        };
        assert_eq!(item.instrument.key(), "OANDA:EUR_USD");
        assert_eq!(item.name, "EUR/USD");
        assert_eq!(
            parsed
                .skipped
                .iter()
                .map(|skipped| skipped.reason.as_str())
                .collect::<Vec<_>>(),
            ["Oanda instruments are written BASE_QUOTE, like EUR_USD"; 3]
        );
    }

    #[test]
    fn gate_rows_are_spot_pairs_written_base_underscore_quote() {
        let parsed =
            parse("GATEIO:btc_usdt\nGATEIO:BTCUSDT\nGATEIO:BTC_USDT_PERP\nGATEIO:BTC-USDT");
        assert_eq!(parsed.rows.len(), 1);
        let Row::Instrument(item) = &parsed.rows[0] else {
            panic!("an instrument");
        };
        assert_eq!(item.instrument.key(), "GATEIO:BTC_USDT");
        assert_eq!(item.name, "BTC/USDT");
        assert_eq!(
            parsed
                .skipped
                .iter()
                .map(|skipped| skipped.reason.as_str())
                .collect::<Vec<_>>(),
            ["Gate.io markets are written BASE_QUOTE, like BTC_USDT"; 3]
        );
    }

    #[test]
    fn bybit_rows_are_spot_symbols_and_perpetuals_written_without_a_separator() {
        let parsed = parse("BYBIT:btcusdt\nBYBIT:BTCUSDT.P\nBYBIT:BTC-USDT");
        assert_eq!(parsed.rows.len(), 2);
        let Row::Instrument(item) = &parsed.rows[0] else {
            panic!("an instrument");
        };
        assert_eq!(item.instrument.key(), "BYBIT:BTCUSDT");
        let Row::Instrument(perp) = &parsed.rows[1] else {
            panic!("an instrument");
        };
        assert_eq!(perp.instrument.key(), "BYBIT:BTCUSDT.P");
        assert_eq!(
            parsed
                .skipped
                .iter()
                .map(|skipped| skipped.reason.as_str())
                .collect::<Vec<_>>(),
            ["Not a Bybit symbol like BTCUSDT or BTCUSDT.P (dated futures aren't supported)"]
        );
    }

    #[test]
    fn kraken_rows_are_spot_pairs_written_base_slash_quote() {
        let parsed = parse("KRAKEN:xbt/usd\nKRAKEN:ETH/EUR\nKRAKEN:BTCUSD\nKRAKEN:BTC-USD");
        let keys: Vec<String> = parsed
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Instrument(item) => Some(item.instrument.key()),
                Row::Section(_) => None,
            })
            .collect();
        assert_eq!(keys, ["KRAKEN:BTC/USD", "KRAKEN:ETH/EUR"]);
        assert_eq!(
            parsed
                .skipped
                .iter()
                .map(|skipped| skipped.reason.as_str())
                .collect::<Vec<_>>(),
            ["Kraken markets are written BASE/QUOTE, like BTC/USD"; 2]
        );
    }

    #[test]
    fn an_empty_section_title_gets_a_default() {
        assert_eq!(parse("###  ").rows, [Row::Section("Section".to_owned())]);
    }

    #[test]
    fn export_then_parse_round_trips_order_and_sections() {
        let expected = "BINANCE:BTCUSDT\n###Majors\nCOINBASE:ETH-USD\nPOLYMARKET:42|Rain tomorrow?\nALPACA:AAPL";
        let mut list = Watchlist::new("L");
        let report = import_into(&mut list, &parse(expected)).unwrap();
        assert_eq!((report.added, report.sections_added), (4, 1));
        let text = export(&list);
        assert_eq!(text, expected);
        let mut copy = Watchlist::new("Copy");
        import_into(&mut copy, &parse(&text)).unwrap();
        assert_eq!(export(&copy), text);
    }

    #[test]
    fn import_reuses_sections_by_title_and_counts_duplicates() {
        let mut list = Watchlist::new("L");
        import_into(&mut list, &parse("###Majors\nBINANCE:BTCUSDT")).unwrap();
        let report = import_into(
            &mut list,
            &parse("###majors\nBINANCE:btcusdt\nBINANCE:ETHUSDT\nXX:Y"),
        )
        .unwrap();
        assert_eq!(
            (
                report.added,
                report.duplicates,
                report.sections_added,
                report.skipped.len()
            ),
            (1, 1, 0, 1)
        );
        assert_eq!(list.sections().count(), 1);
        assert_eq!(
            report.summary(),
            "Added 1 symbol, 1 already in the list, and 1 skipped"
        );
        // The new market landed inside the reused section.
        let eth = list
            .instruments()
            .find(|item| item.instrument.symbol == "ETHUSDT")
            .unwrap()
            .id;
        assert_eq!(list.owning_section(eth).unwrap().title, "Majors");
    }

    #[test]
    fn summary_pluralises() {
        let report = ImportReport {
            added: 2,
            sections_added: 2,
            ..ImportReport::default()
        };
        assert_eq!(report.summary(), "Added 2 symbols and 2 sections");
        assert_eq!(
            ImportReport {
                added: 1,
                sections_added: 1,
                ..ImportReport::default()
            }
            .summary(),
            "Added 1 symbol and 1 section"
        );
    }

    /// The id a formula's chart reports is one a caller can hand back.
    #[test]
    fn a_formula_that_names_its_venues_is_a_market() {
        let id = "BINANCE:ETHUSDT/COINBASE:BTC-USD";
        let formula = |text: &str| validate_market(DataSource::Formula, text).map(|id| id.symbol);
        assert_eq!(formula(id), Ok(id.to_owned()));
        assert_eq!(
            formula("AAPL/BTCUSDT"),
            Ok("YAHOO:AAPL/BINANCE:BTCUSDT".to_owned())
        );
        assert!(formula("BINANCE:BTCUSDT").is_err());
        assert!(formula("BINANCE:BTCUSDT/").is_err());
    }

    #[test]
    fn validate_market_normalises_and_rejects_by_source() {
        let binance = validate_market(DataSource::Binance, " btcusdt ").unwrap();
        assert_eq!(binance, InstrumentId::new(DataSource::Binance, "BTCUSDT"));
        let coinbase = validate_market(DataSource::Coinbase, "btc-usd").unwrap();
        assert_eq!(coinbase.symbol, "BTC-USD");
        assert_eq!(
            validate_market(DataSource::Alpaca, "aapl").unwrap().symbol,
            "AAPL"
        );
        assert!(validate_market(DataSource::Binance, "BTC-USD").is_err());
        assert!(validate_market(DataSource::Coinbase, "BTCUSD").is_err());
        assert!(validate_market(DataSource::Binance, "").is_err());
    }

    /// Ids as the venues' searches and listings give them. What search offers, every tool and
    /// every text list takes, under the same id.
    const LISTED_SHAPES: &[(DataSource, &[&str])] = {
        use DataSource as S;
        &[
            (
                S::Binance,
                &[
                    "BTCUSDT",
                    "BTCUSDT.P",
                    "BTCUSDT.P_OI",
                    "币安人生USDT",
                    "我踏马来了USDT.P",
                    "龙虾USDT.P_OI",
                ],
            ),
            (S::Bybit, &["BTCUSDT.P_OI", "1000000BABYDOGEUSDT"]),
            (S::Bitget, &["龙虾USDT.P", "哈基米USDT.P"]),
            (S::BingX, &["NCSKAAPL2USDUSDT.P", "NCCO1OILWTI2USDUSDT.P"]),
            (S::Mexc, &["GOLD(XAUT)USDT", "奶蛙USDT", "我踏马来了USDT"]),
            (S::Bitstamp, &["BTCUSD"]),
            (S::Coinbase, &["USELESS-USD"]),
            (S::Okx, &["BTC-USDT"]),
            (S::KuCoin, &["BTC-USDT"]),
            (S::Bitvavo, &["LIGHTER-EUR"]),
            (S::Bitpanda, &["BTC-EUR"]),
            (S::Robinhood, &["SWARMS-USD"]),
            (S::Gate, &["牛来_USDT", "ACN3S_USDT"]),
            (S::Kraken, &["1INCH/EUR"]),
            (S::Hyperliquid, &["kPEPE", "xyz:SP500", "PURR/USDC", "@107"]),
            (S::CoinGecko, &["bitcoin", "croak_on_linea", "01-token"]),
            (
                S::DexScreener,
                &[
                    "43554C5400000000000000000000000000000000.rCULtAKrKbQjk1Tpmg5hkw4dpcf9S9KCs_XRP",
                    "refv1-1910:2",
                    "pcs-1",
                    "EQCk6tGPlFoQ_1TgZJjuiulfSJz5aoJgnyy29eLsXtOmeYDw",
                    "0xfd3f72a5285b0fe46be4930bde4fa4746505b7b7783ddfc56fea640efae7a905-\
                     0x5d4b302506645c37ff133b98c4b50a5ae14841659738d6d733d59d0d217a93bf::coin::\
                     COIN-0xf325ce1300e8dac124071d3152c5c5ee6174914f8bc2161e88329cf579246efc::\
                     afsui::AFSUI",
                ],
            ),
            (
                S::DxFeed,
                &[
                    "AAPL",
                    "/ESH27:XCME",
                    "BTC/USD:CXDXF",
                    "EUR/USD",
                    "HSI:HK",
                    "$TICK",
                    "$TOP10L/Q",
                    "$SP500#45",
                ],
            ),
            (S::Biquote, &["US500", "EURTRY_HKN"]),
            (S::TwelveData, &["AAPL", "BTC/USD", "ABR.PR.D"]),
            (S::Tiingo, &["EURUSD"]),
            (S::Oanda, &["SPX500_USD"]),
            (S::Deriv, &["R_75", "1HZ100V"]),
            (S::Vci, &["VNINDEX", "VN30F1M"]),
            (S::Moex, &["SBER"]),
            (S::MetaTrader, &["EURUSD.r", "#AAPL", "Volatility 75 Index"]),
            (
                S::Alpaca,
                &[
                    "BRK.B",
                    "BAC.PRK",
                    "ABR.PR.D",
                    "AMBC.WS",
                    "AAPL261218C00200000",
                ],
            ),
            (
                S::Yahoo,
                &[
                    "BRK-B",
                    "BAC-PK",
                    "AAC-WT",
                    "AAC-UN",
                    "M&M.NS",
                    "^GSPC",
                    "GC=F",
                    "AAPL261218C00200000",
                ],
            ),
            (S::Ibkr, &["BRK.B", "BAC.PR.K", "AAPL261218C00200000"]),
            (S::CryptoCap, &["TOTAL2"]),
        ]
    };

    #[test]
    fn every_shape_search_lists_is_a_market() {
        for (source, symbols) in LISTED_SHAPES {
            for symbol in *symbols {
                let market = validate_market(*source, symbol);
                assert_eq!(
                    market.map(|id| (id.source, id.symbol)),
                    Ok((*source, (*symbol).to_owned())),
                    "{source:?} {symbol}"
                );
            }
        }
    }

    #[test]
    fn a_listed_market_is_read_back_from_the_list_it_was_written_to() {
        let mut list = Watchlist::new("L");
        for (source, symbols) in LISTED_SHAPES {
            for symbol in *symbols {
                let item = market_item(*source, symbol).unwrap();
                list.add_checked(item, None).unwrap();
            }
        }
        let text = export(&list);
        let mut copy = Watchlist::new("Copy");
        let report = import_into(&mut copy, &parse(&text)).unwrap();
        assert!(report.skipped.is_empty(), "{:?}", report.skipped);
        assert_eq!(export(&copy), text);
    }

    #[test]
    fn a_symbol_that_would_be_more_than_a_name_in_an_address_is_refused() {
        use DataSource as S;
        for source in DataSource::ALL {
            // What a venue's address is built with, and the text format's own separator.
            for text in ["A?B=1", "A&B=1", "..", "a|b", "A%2F..%2Fb"] {
                // A MetaTrader name is the terminal's, which takes no address.
                if source == S::MetaTrader && !text.contains('|') {
                    continue;
                }
                // dxFeed is asked over its socket, in JSON.
                if source == S::DxFeed && !text.contains('|') {
                    continue;
                }
                assert!(
                    validate_market(source, text).is_err(),
                    "{source:?} {text:?}"
                );
            }
        }
        // Some venues drop a typed space or read it as a pair's separator (`BTC USDT` is
        // biquote's `BTCUSDT`), and none keeps it.
        for source in DataSource::ALL {
            let Ok(market) = validate_market(source, "BTC USDT") else {
                continue;
            };
            if source != S::MetaTrader && source != S::DxFeed {
                assert!(!market.symbol.contains(' '), "{source:?} {}", market.symbol);
            }
        }
        for (source, text) in [
            (S::Binance, "BTCUSDT&limit=1"),
            (S::Binance, "BTCUSDT_OI"),
            (S::Binance, "BTCUSDT.P_OI/.."),
            (S::Bitget, "BTCUSDT.P_OI"),
            (S::Mexc, "BTC#USDT"),
            (S::CoinGecko, "bitcoin/../../ping"),
            (S::CoinGecko, "bitcoin?x=1"),
            (S::DexScreener, "solana/../x"),
            (S::DexScreener, "0xabc#frag"),
            (S::DexScreener, "0xabc?q=1"),
            (S::DxFeed, "AAPL{=d}"),
            (S::DxFeed, "/ES Z27"),
            (S::Alpaca, "RY.TO"),
            (S::Alpaca, "BAC-PK"),
            (S::Yahoo, "SAP.ST"),
            (S::Yahoo, "BAC.PRK"),
            (S::Coinbase, "BTC-USD/../x"),
        ] {
            assert!(
                validate_market(source, text).is_err(),
                "{source:?} {text:?}"
            );
        }
        let long = "A".repeat(MAX_SYMBOL_LEN + 1);
        assert!(validate_market(S::DxFeed, &long).is_err());
        assert!(validate_market(S::DexScreener, &"a".repeat(MAX_POOL_LEN + 1)).is_err());
    }

    #[test]
    fn a_crypto_market_cap_is_a_row_under_tradingviews_exchange_for_it() {
        let parsed = parse("CRYPTOCAP:TOTAL\ncryptocap: btc.d\nCRYPTOCAP:TOTAL4");
        let rows: Vec<(String, String)> = parsed
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Instrument(item) => Some((item.instrument.key(), item.name.clone())),
                Row::Section(_) => None,
            })
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "CRYPTOCAP:TOTAL".to_owned(),
                    "Crypto Total Market Cap".to_owned()
                ),
                ("CRYPTOCAP:BTC.D".to_owned(), "Bitcoin Dominance".to_owned()),
            ]
        );
        assert_eq!(
            parsed
                .skipped
                .iter()
                .map(|skipped| skipped.reason.as_str())
                .collect::<Vec<_>>(),
            ["Crypto market caps are written TOTAL, TOTAL2, TOTAL3, BTC.D, ETH.D or USDT.D"]
        );
        // A list holding them is written back as it was read.
        let mut list = Watchlist::new("L");
        import_into(&mut list, &parse("CRYPTOCAP:TOTAL\nCRYPTOCAP:btc.d")).unwrap();
        assert_eq!(export(&list), "CRYPTOCAP:TOTAL\nCRYPTOCAP:BTC.D");
        assert_eq!(
            validate_market(DataSource::CryptoCap, "etH.d").unwrap(),
            InstrumentId::new(DataSource::CryptoCap, "ETH.D")
        );
    }

    #[test]
    fn validate_market_refuses_what_symbols_alone_cannot_chart() {
        assert!(validate_market(DataSource::Polymarket, "0xabc").is_err());
        assert!(validate_market(DataSource::Kalshi, "SERIES/MARKET").is_err());
        assert!(validate_market(DataSource::CoinMarketCap, "total").is_err());
        // The text format's own separators must not smuggle in a title or another source.
        assert!(validate_market(DataSource::Binance, "BTCUSDT|x").is_err());
        assert!(validate_market(DataSource::Binance, "COINBASE:BTC-USD").is_err());
        assert!(validate_market(DataSource::Binance, "BTC\nUSDT").is_err());
    }

    #[test]
    fn an_oversize_import_reads_what_it_may_and_says_so() {
        let many: String = (0..MAX_IMPORT_LINES + 5)
            .map(|index| format!("BINANCE:S{index}USDT\n"))
            .collect();
        let parsed = parse(&many);
        assert!(parsed.truncated);
        assert_eq!(parsed.rows.len(), MAX_IMPORT_LINES);

        let huge = format!("BINANCE:BTCUSDT\n{}", "é".repeat(MAX_IMPORT_BYTES));
        let parsed = parse(&huge);
        assert!(parsed.truncated);
        assert_eq!(
            parsed.rows.len(),
            1,
            "cut on a character boundary, no panic"
        );

        let fine = parse("BINANCE:BTCUSDT\nBINANCE:ETHUSDT");
        assert!(!fine.truncated);
        let commas = parse("BINANCE:BTCUSDT,BINANCE:ETHUSDT");
        assert_eq!(commas.rows.len(), 2);
    }

    #[test]
    fn imported_titles_are_made_fit_for_a_name() {
        let long = "t".repeat(MAX_NAME_CHARS + 50);
        let parsed = parse(&format!("###\u{7}Ma\tjors\nPOLYMARKET:abc|{long}"));
        assert_eq!(parsed.rows[0], Row::Section("Ma jors".to_owned()));
        let Row::Instrument(item) = &parsed.rows[1] else {
            panic!("a prediction market row")
        };
        assert_eq!(
            item.display_name.as_deref().map(str::len),
            Some(MAX_NAME_CHARS)
        );
    }

    #[test]
    fn the_suggested_export_name_is_a_safe_file_name() {
        assert_eq!(export_file_name("Swing"), "Swing.txt");
        assert_eq!(export_file_name("a/b\\c:d"), "a b c d.txt");
        assert_eq!(export_file_name("  ..hidden "), "hidden.txt");
        assert_eq!(export_file_name("///"), "Watchlist.txt");
        assert_eq!(export_file_name("bell\u{7}"), "bell.txt");
        assert_eq!(export_file_name(&"x".repeat(500)).chars().count(), 104);
    }
}
