//! Reading a formula's text, and telling a formula from a market's name.

use super::{Formula, FormulaError, MAX_BYTES, MAX_SYMBOLS, Node, Op};
use crate::market::grammar::{self, KNOWN_QUOTES, perpetual};
use crate::market::{crypto_cap, venue, well_known};
use crate::{DataSource, InstrumentId};

/// Reads `text` as a formula, with or without `FORMULA:` before it. A bare symbol is read as
/// [`venue::bare`] reads one, and `us_stocks` serves the US shares and exchanges' prefixes.
pub fn parse(text: &str, us_stocks: DataSource) -> Result<Formula, FormulaError> {
    Reader::new(text, us_stocks).formula()
}

/// How deep parentheses and powers may nest.
const MAX_DEPTH: usize = 32;

/// Whether `text` is meant as a formula, and the formula it is. `None` for anything that is a
/// market's name or a search: `BTC/USDT`, `BINANCE:BTC-USDT`, `COINBASE:BTC-USD`, `coca-cola`.
/// `Some(Err)` for text that names a venue and does arithmetic but cannot be read, so the reason
/// can be shown.
pub fn detect(text: &str, us_stocks: DataSource) -> Option<Result<Formula, FormulaError>> {
    let text = text.trim();
    if !text.contains(['+', '-', '*', '/', '^', '(']) || is_pair_spelling(text) {
        return None;
    }
    let mut reader = Reader::new(text, us_stocks);
    match reader.formula() {
        Ok(formula) if !formula.is_arithmetic() => None,
        // A hyphen before a word that is no market on its own is part of a name (`coca-cola`,
        // `OKX:BTC-USDT-SWAP`).
        Ok(_) if reader.completed && reader.operators.iter().all(|op| *op == Op::Sub) => None,
        Ok(formula) => Some(Ok(formula)),
        Err(error) => {
            let meant = reader.prefixed || error == FormulaError::TooLong;
            (meant && !reader.operators.is_empty()).then_some(Err(error))
        }
    }
}

/// `BTC/USDT`, `kraken:btc/usd`, `SOL/BNB`, `eth-usd`, `BTC/USDT.P`: one pair or its perpetual
/// written with a separator, which every venue reads as one market.
fn is_pair_spelling(text: &str) -> bool {
    let word = |part: &str| !part.is_empty() && part.chars().all(char::is_alphanumeric);
    // A venue before the whole text. In `1/COINBASE:BTC-USD` the colon is a later symbol's.
    let name = match text.split_once(':') {
        Some((prefix, name)) if word(prefix.trim()) => name.trim(),
        _ => text,
    };
    let Some((base, quote)) = name.split_once(['/', '-']) else {
        return false;
    };
    let base = base.trim();
    let quote = perpetual::split_market(quote.trim()).0.to_uppercase();
    // `TOTAL2/BTC` divides an index, which is no pair's asset.
    if crypto_cap::find(base).is_some() {
        return false;
    }
    // `BRK/B`, `BF-A`: a share class, written the same way. Two assets' names are a pair too,
    // whatever it is priced in (`SOL/BNB`, `XAU/XAG`).
    word(base)
        && word(&quote)
        && (is_quote(&quote)
            || matches!(quote.as_str(), "A" | "B")
            || (is_asset(base) && is_asset(&quote)))
}

/// An asset's own name (`SOL`, `XAG`, `JITOSOL`): a word that is no number, index or share, and
/// not already a pair, priced in money (`BTCUSDT`, `EURUSD`) or in a coin (`SOLBTC`).
fn is_asset(word: &str) -> bool {
    let upper = word.to_uppercase();
    let priced = || {
        (2..upper.len()).any(|at| {
            upper
                .get(at..)
                .is_some_and(|quote| quote.len() >= 3 && is_quote(quote))
        })
    };
    number(word).is_none()
        && crypto_cap::find(word).is_none()
        && well_known::company(word).is_none()
        && (is_money(&upper) || !priced())
}

fn is_quote(quote: &str) -> bool {
    is_money(quote) || matches!(quote, "BTC" | "ETH")
}

/// A currency or a coin pegged to one, as the exchanges here price their pairs.
fn is_money(code: &str) -> bool {
    const MORE: [&str; 30] = [
        "FDUSD", "BUSD", "TUSD", "DAI", "USD1", "RLUSD", "GUSD", "USDF", "USDS", "USDG", "USDD",
        "USDQ", "USDH", "AUSD", "XUSD", "U", "EURC", "EURCV", "EURI", "EUROP", "FIDD", "SOFID",
        "IDR", "AED", "THB", "ARS", "INR", "COP", "KZT", "BRL",
    ];
    (KNOWN_QUOTES.contains(&code) && !matches!(code, "BTC" | "ETH"))
        || crate::market::source::CURRENCIES.contains(&code)
        || MORE.contains(&code)
}

fn is_symbol_char(c: char) -> bool {
    // `&` is part of an Indian ticker (`M&M.NS`) and no operator.
    c.is_alphanumeric() || matches!(c, '.' | '_' | '!' | '=' | '@' | '$' | '&')
}

/// The length of the run of symbol characters that starts `text`. No symbol starts with a dot:
/// a US exchange's `.X` would be filed as Yahoo Finance's `-X`, which reads as a minus.
fn word_len(text: &str) -> usize {
    if text.starts_with('.') {
        return 0;
    }
    text.find(|c| !is_symbol_char(c)).unwrap_or(text.len())
}

/// Whether a DEXScreener symbol ends in an exchange's own tag, as some name their pools (`pcs`,
/// `near/refv1`), rather than in a pool's address: that is 32 characters or more, in base58 or
/// after `0x`.
fn is_pool_tag(symbol: &str) -> bool {
    let tag = symbol.rsplit('/').next().unwrap_or(symbol);
    tag.len() <= 16
        && tag.starts_with(|c: char| c.is_ascii_lowercase())
        && tag
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// How many bytes of `rest`, which follows a symbol of `source` that already reads `symbol`,
/// belong to it: a separator its venue writes and what comes after.
fn continuation(source: DataSource, symbol: &str, rest: &str) -> usize {
    let mut chars = rest.chars();
    let Some(separator @ ('-' | '/')) = chars.next() else {
        return 0;
    };
    let tail = chars.as_str();
    let length = word_len(tail);
    // dxFeed's pair, with the venue whose quotes they are: `BTC/USD:CXDXF`.
    if source == DataSource::DxFeed {
        // And its own statistic of one market's shares: `$TOP10L/Q` is Nasdaq's.
        let statistic = symbol.starts_with('$') && length == 1 && !tail[length..].starts_with(':');
        let pair = separator == '/'
            && !symbol.contains('/')
            && length > 0
            && (statistic || is_quote(&tail[..length].to_ascii_uppercase()));
        if !pair {
            return 0;
        }
        let venue = tail[length..]
            .strip_prefix(':')
            .map_or(0, |venue| 1 + word_len(venue));
        return 1 + length + venue;
    }
    // `-BINANCE:ETHUSDT` is the next operand.
    if length == 0 || tail[length..].starts_with(':') {
        return 0;
    }
    let part = &tail[..length];
    let taken = match source {
        // A coin's id is hyphenated any number of times.
        DataSource::CoinGecko => separator == '-',
        // A pool may be written `chain/address`, and some exchanges number theirs after a tag:
        // `refv1-4512`.
        DataSource::DexScreener if separator == '-' => {
            is_pool_tag(symbol) && part.bytes().all(|b| b.is_ascii_digit())
        }
        DataSource::DexScreener => !symbol.contains('/'),
        // A swap's id says so after the pair: `BTC-USDT-SWAP`.
        DataSource::Okx if separator == '-' && part.eq_ignore_ascii_case("SWAP") => true,
        // A spot pair is `PURR/USDC`; a perpetual is its asset alone.
        DataSource::Hyperliquid => {
            separator == '/' && !symbol.contains('/') && is_money(&part.to_ascii_uppercase())
        }
        // These write a hyphen inside a symbol before a share class or a warrant (`BRK-B`,
        // `NOVO-B.CO`), a currency (`BTC-USD`) or more of a name (`BAJAJ-AUTO.NS`). What is a
        // market of its own (`-MSFT`, `-100`, `-GC=F`) is the next operand.
        DataSource::Yahoo | DataSource::Alpaca | DataSource::Biquote => {
            let class = part.split('.').next().unwrap_or(part);
            let is_class =
                (1..=2).contains(&class.len()) && class.chars().all(|c| c.is_ascii_alphabetic());
            separator == '-'
                && (is_class
                    || is_quote(&part.to_ascii_uppercase())
                    || (!part.contains('=') && is_asset(part)))
        }
        _ => {
            !symbol.contains(separator)
                && grammar::of(source)
                    .pair_symbol("A", "B")
                    .is_some_and(|pair| pair.contains(separator))
                && is_pair_quote(source, symbol, part)
        }
    };
    if taken { 1 + length } else { 0 }
}

/// Whether `part`, after a pair venue's separator, is the quote of the pair `symbol` begins.
/// Money always is. Anything else is one only where `symbol` is not a whole pair already
/// (`BTCUSD-ETH` subtracts ether) and `part` is an asset's name: `BTCUSD-1` subtracts a number
/// and `XBTUSD/ETHUSDT` divides by a market.
fn is_pair_quote(source: DataSource, symbol: &str, part: &str) -> bool {
    let quote = perpetual::split_market(part).0.to_uppercase();
    is_money(&quote)
        || (grammar::of(source)
            .joined_pair(&symbol.to_uppercase())
            .is_none()
            && is_asset(&quote))
}

/// Whether writing `operator` and then `after` right behind the symbol `name` of `source` would be
/// read as part of the symbol.
pub(super) fn absorbs(source: DataSource, name: &str, operator: char, after: &str) -> bool {
    continuation(source, name, &format!("{operator}{after}")) > 0
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    us_stocks: DataSource,
    legs: Vec<InstrumentId>,
    /// Whether any symbol came with its venue.
    prefixed: bool,
    /// A bare word was no market's whole name and was given a quote (`ETH` read as `ETHUSDT`).
    completed: bool,
    operators: Vec<Op>,
    depth: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str, us_stocks: DataSource) -> Self {
        let own = format!("{}:", DataSource::Formula.watchlist_slug());
        let text = text.trim();
        let at = match text.get(..own.len()) {
            Some(start) if start.eq_ignore_ascii_case(&own) => own.len(),
            _ => 0,
        };
        Self {
            text,
            at,
            us_stocks,
            legs: Vec::new(),
            prefixed: false,
            completed: false,
            operators: Vec::new(),
            depth: 0,
        }
    }

    fn formula(&mut self) -> Result<Formula, FormulaError> {
        // `FORMULA:` is not counted: what is filed is the text without it.
        if self.text.len() - self.at > MAX_BYTES {
            return Err(FormulaError::TooLong);
        }
        let root = self.expression(1)?;
        self.skip_spaces();
        if self.at < self.text.len() {
            return Err(self.syntax());
        }
        if self.legs.is_empty() {
            return Err(FormulaError::NoSymbol);
        }
        let formula = Formula {
            root,
            legs: std::mem::take(&mut self.legs),
        };
        // It is filed under this text and read back from it.
        if formula.canonical().len() > MAX_BYTES {
            return Err(FormulaError::TooLong);
        }
        Ok(formula)
    }

    fn syntax(&self) -> FormulaError {
        FormulaError::Syntax { at: self.at }
    }

    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn skip_spaces(&mut self) {
        let rest = self.rest();
        self.at += rest.len() - rest.trim_start().len();
    }

    /// Operators that bind at least as tightly as `lowest`.
    fn expression(&mut self, lowest: u8) -> Result<Node, FormulaError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.syntax());
        }
        let mut left = self.operand()?;
        loop {
            self.skip_spaces();
            let op = match self.rest().chars().next() {
                Some('+') => Op::Add,
                Some('-') => Op::Sub,
                Some('*') => Op::Mul,
                Some('/') => Op::Div,
                Some('^') => Op::Pow,
                _ => break,
            };
            if op.precedence() < lowest {
                break;
            }
            self.at += 1;
            self.operators.push(op);
            let next = match op {
                Op::Pow => op.precedence(),
                _ => op.precedence() + 1,
            };
            let right = self.expression(next)?;
            left = Node::Binary(op, Box::new(left), Box::new(right));
        }
        self.depth -= 1;
        Ok(left)
    }

    /// A parenthesis, a number or a symbol. TradingView takes no leading sign, and neither does
    /// this.
    fn operand(&mut self) -> Result<Node, FormulaError> {
        self.skip_spaces();
        if self.rest().starts_with('(') {
            self.at += 1;
            let inner = self.expression(1)?;
            self.skip_spaces();
            if !self.rest().starts_with(')') {
                return Err(self.syntax());
            }
            self.at += 1;
            return Ok(inner);
        }
        let length = word_len(self.rest());
        if self.rest()[length..].starts_with(':') && length > 0 {
            return self.prefixed_symbol(length);
        }
        // `^GSPC`: where an operand is due, a caret cannot be a power.
        let caret = usize::from(self.rest().starts_with('^'));
        let length = caret + word_len(&self.rest()[caret..]);
        if length == caret {
            return Err(self.syntax());
        }
        let word = self.rest()[..length].to_owned();
        self.at += length;
        if let Some(number) = number(&word) {
            return Ok(Node::Number(number));
        }
        let (source, symbol) = venue::bare(&word, self.us_stocks);
        if source == DataSource::Binance {
            let whole = InstrumentId::new(source, &symbol).canonical_symbol();
            self.completed |= !whole.eq_ignore_ascii_case(&symbol);
        }
        self.leg(source, &symbol)
    }

    fn prefixed_symbol(&mut self, prefix_len: usize) -> Result<Node, FormulaError> {
        let prefix = self.rest()[..prefix_len].to_uppercase();
        if prefix == DataSource::Formula.watchlist_slug() {
            return Err(FormulaError::Nested);
        }
        let Some(source) = venue::source_for_prefix(&prefix, self.us_stocks) else {
            return Err(FormulaError::UnknownVenue(prefix));
        };
        self.prefixed = true;
        self.at += prefix_len + 1;
        self.skip_spaces();
        if source.is_line_chart() {
            return Err(FormulaError::NoCandles(source));
        }
        let caret = usize::from(self.rest().starts_with('^'));
        // dxFeed's futures open with a slash: `/ES:XCME`.
        let caret = if source == DataSource::DxFeed && self.rest().starts_with('/') {
            1
        } else {
            caret
        };
        let mut length = caret + word_len(&self.rest()[caret..]);
        if length == caret {
            return Err(self.syntax());
        }
        // A builder dex's market names its dex (`xyz:SP500`), and dxFeed's future its exchange.
        let names_venue = source == DataSource::Hyperliquid || self.rest().starts_with('/');
        if names_venue && self.rest()[length..].starts_with(':') {
            length += 1 + word_len(&self.rest()[length + 1..]);
        }
        loop {
            let more = continuation(source, &self.rest()[..length], &self.rest()[length..]);
            if more == 0 {
                break;
            }
            length += more;
        }
        let symbol = self.rest()[..length].to_owned();
        if venue::source_for_ticker(&prefix, &symbol, self.us_stocks).is_none() {
            return Err(FormulaError::UnknownVenue(format!("{prefix}:{symbol}")));
        }
        self.at += length;
        let listed = venue::listed_ticker(&prefix, source, &symbol);
        self.leg(source, &venue::pair_from_tradingview(source, listed))
    }

    /// The leg of `symbol` on `source`, the same one for every spelling of a market.
    fn leg(&mut self, source: DataSource, symbol: &str) -> Result<Node, FormulaError> {
        // Held as the id its venue is asked for: a bare `BTC` is `BTCUSDT` wherever it is read.
        let leg = InstrumentId::new(source, InstrumentId::new(source, symbol).canonical_symbol());
        let index = match self.legs.iter().position(|held| held.is_same_market(&leg)) {
            Some(index) => index,
            None if self.legs.len() == MAX_SYMBOLS => return Err(FormulaError::TooManySymbols),
            None => {
                self.legs.push(leg);
                self.legs.len() - 1
            }
        };
        Ok(Node::Symbol(index))
    }
}

/// `100`, `0.5`; not `1INCHUSDT` or `1e9`, which read as names, and not `.5`, which is nothing.
fn number(word: &str) -> Option<f64> {
    let digits = word.chars().all(|c| c.is_ascii_digit() || c == '.');
    (digits && word.starts_with(|c: char| c.is_ascii_digit()))
        .then(|| word.parse().ok())
        .flatten()
        .filter(|number: &f64| number.is_finite())
}
