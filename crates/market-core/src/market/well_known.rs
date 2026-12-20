//! The markets the app knows without asking anyone: what the new tab and the pickers offer before
//! anything is searched, and the companies of stocks no provider has named yet. Company and coin
//! names are market data, so they are never translated.

/// A coin offered before anything is searched.
#[derive(Clone, Copy, Debug)]
pub struct Coin {
    pub ticker: &'static str,
    pub name: &'static str,
}

/// A US stock or ETF offered before anything is searched.
#[derive(Clone, Copy, Debug)]
pub struct Stock {
    pub ticker: &'static str,
    /// The short name a tile has room for.
    pub name: &'static str,
    /// What the listing is called.
    pub company: &'static str,
    /// An exchange-traded fund rather than a company's share.
    pub etf: bool,
}

const fn coin(ticker: &'static str, name: &'static str) -> Coin {
    Coin { ticker, name }
}

const fn stock(ticker: &'static str, name: &'static str, company: &'static str) -> Stock {
    Stock {
        ticker,
        name,
        company,
        etf: false,
    }
}

const fn etf(ticker: &'static str, name: &'static str, company: &'static str) -> Stock {
    Stock {
        ticker,
        name,
        company,
        etf: true,
    }
}

pub const COINS: [Coin; 10] = [
    coin("BTC", "Bitcoin"),
    coin("ETH", "Ethereum"),
    coin("SOL", "Solana"),
    coin("BNB", "BNB"),
    coin("XRP", "XRP"),
    coin("ADA", "Cardano"),
    coin("DOGE", "Dogecoin"),
    coin("AVAX", "Avalanche"),
    coin("DOT", "Polkadot"),
    coin("LINK", "Chainlink"),
];

pub const STOCKS: [Stock; 12] = [
    stock("AAPL", "Apple", "Apple Inc."),
    stock("MSFT", "Microsoft", "Microsoft Corporation"),
    stock("NVDA", "NVIDIA", "NVIDIA Corporation"),
    stock("AMZN", "Amazon", "Amazon.com, Inc."),
    stock("GOOGL", "Alphabet", "Alphabet Inc. Class A"),
    stock("META", "Meta", "Meta Platforms, Inc."),
    stock("TSLA", "Tesla", "Tesla, Inc."),
    etf("SPY", "S&P 500", "SPDR S&P 500 ETF Trust"),
    etf("QQQ", "Nasdaq 100", "Invesco QQQ Trust"),
    stock("AMD", "AMD", "Advanced Micro Devices, Inc."),
    stock("MSTR", "Strategy", "Strategy Inc"),
    stock("SPCX", "SpaceX", "Space Exploration Technologies Corp."),
];

/// The funds the ETF tab offers before anything is searched, after the two among [`STOCKS`].
pub const ETFS: [Stock; 8] = [
    etf("VOO", "S&P 500", "Vanguard S&P 500 ETF"),
    etf("IWM", "Russell 2000", "iShares Russell 2000 ETF"),
    etf(
        "DIA",
        "Dow Jones",
        "SPDR Dow Jones Industrial Average ETF Trust",
    ),
    etf("VTI", "Total Market", "Vanguard Total Stock Market ETF"),
    etf("GLD", "Gold", "SPDR Gold Trust"),
    etf(
        "TLT",
        "Long Treasuries",
        "iShares 20+ Year Treasury Bond ETF",
    ),
    etf("ARKK", "ARK Innovation", "ARK Innovation ETF"),
    etf("IBIT", "Bitcoin", "iShares Bitcoin Trust ETF"),
];

/// The company listed under `ticker`, in any case, if it is a well-known one.
pub fn company(ticker: &str) -> Option<&'static str> {
    STOCKS
        .iter()
        .chain(ETFS.iter())
        .find(|stock| stock.ticker.eq_ignore_ascii_case(ticker))
        .map(|stock| stock.company)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_funds_among_the_well_known_markets_are_marked() {
        let funds: Vec<_> = STOCKS
            .iter()
            .chain(ETFS.iter())
            .filter(|stock| stock.etf)
            .map(|stock| stock.ticker)
            .collect();
        assert!(funds.starts_with(&["SPY", "QQQ"]));
        assert_eq!(funds.len(), 2 + ETFS.len());
        assert!(STOCKS.iter().filter(|stock| !stock.etf).count() > 0);
    }

    #[test]
    fn a_well_known_stock_names_its_company_in_any_case() {
        assert_eq!(company("aapl"), Some("Apple Inc."));
        assert_eq!(company("MSTR"), Some("Strategy Inc"));
        assert_eq!(
            company("SPCX"),
            Some("Space Exploration Technologies Corp.")
        );
        assert_eq!(company("gld"), Some("SPDR Gold Trust"));
        assert_eq!(company("ZZZZ"), None);
    }
}
