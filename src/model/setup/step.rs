use std::collections::BTreeSet;

/// A set of steps, for example the ones already set up.
pub type StepSet = BTreeSet<StepKey>;

/// One thing the assistant can set up.
///
/// A step is added here when a feature needs a key, an account or a permission. The strings from
/// [`key`](Self::key) are saved as "seen" and are never renamed or reused, even when a step is
/// removed: an old string would otherwise mark a new step as seen.
///
/// Retired keys, which no step may ever use again: `"ai"` (the AI Assistant step),
/// `"bitpanda"` (the Bitpanda data key, set up in Settings ▸ Market Data ▸ Bitpanda only) and `"twelvedata"`
/// (the Twelve Data key, set up in Settings ▸ Market Data ▸ Twelve Data only). All were removed before
/// release; saved `setup.seen` lists may still hold them, and [`StepKey::parse`] reads
/// them as unknown.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum StepKey {
    Alpaca,
    Oanda,
    Tiingo,
    DxFeed,
    CoinMarketCap,
    MetaTrader,
    MetaTraderTrading,
    SecEdgar,
    Sync,
    TradingView,
}

impl StepKey {
    /// Every step, in the order the assistant shows them. TradingView is last: it is not a setting
    /// but an offer to bring a whole account over, which is best done once the rest is ready.
    pub const ORDER: [Self; 10] = [
        Self::Alpaca,
        Self::Oanda,
        Self::Tiingo,
        Self::DxFeed,
        Self::CoinMarketCap,
        Self::MetaTrader,
        Self::MetaTraderTrading,
        Self::SecEdgar,
        Self::Sync,
        Self::TradingView,
    ];

    /// The saved name of the step. Stable: never rename it, never reuse it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Alpaca => "alpaca",
            Self::Oanda => "oanda",
            Self::Tiingo => "tiingo",
            Self::DxFeed => "dxfeed",
            Self::CoinMarketCap => "coinmarketcap",
            Self::MetaTrader => "metatrader",
            Self::MetaTraderTrading => "metatrader-trading",
            Self::SecEdgar => "sec-edgar",
            Self::Sync => "icloud-sync",
            Self::TradingView => "tradingview",
        }
    }

    /// The step a saved name stands for. A name this build does not know is `None`: it was
    /// written by a newer build.
    pub fn parse(key: &str) -> Option<Self> {
        Self::ORDER.into_iter().find(|step| step.key() == key)
    }

    /// Whether the step is something to do rather than something to configure. It is never done:
    /// its button ends the assistant, so it is always worth a page.
    pub fn is_action(self) -> bool {
        matches!(self, Self::TradingView)
    }
}
