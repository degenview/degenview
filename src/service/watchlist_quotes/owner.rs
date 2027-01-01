//! Who asks the quote feed for markets. Each asker's demand is held under an id: two with one id
//! would replace and release each other's, so every id is made here.

/// The bits an owner's own number has; the ones above say what kind of owner it is.
const NUMBER_BITS: u32 = 48;

/// Something that asks for quotes. Those there are several of carry a number.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuoteOwner {
    /// A window's watchlist sidebar, or the Portfolio tab, by tab id. The id is the tab's own.
    Tab(u64),
    /// A symbol picker of a script, which has no tab.
    ScriptPicker(u64),
    /// The market states of a workspace's charts.
    MarketStates(u64),
    /// The extended-hours prices of a workspace's charts.
    ExtendedHours(u64),
    /// The paper prices of a workspace's charts.
    PaperCharts(u64),
    /// A workspace's symbol picker.
    SymbolPicker(u64),
    /// The price alert sheet open in a workspace.
    AlertSheet(u64),
    PortfolioCard(u64),
    /// A request of an MCP client.
    McpRequest(u64),
    /// The markets the tab strips show.
    TabStrips,
    /// The Financials window.
    Financials,
    /// The alert runtime.
    Alerts,
    /// The price alert sheet in the Alerts window.
    AlertsWindow,
    /// The paper orders and positions no chart on screen prices.
    PaperFeed,
}

impl QuoteOwner {
    pub const fn id(self) -> u64 {
        let (kind, number) = match self {
            Self::Tab(number) => (0, number),
            Self::ScriptPicker(number) => (1, number),
            Self::MarketStates(number) => (2, number),
            Self::ExtendedHours(number) => (3, number),
            Self::PaperCharts(number) => (4, number),
            Self::SymbolPicker(number) => (5, number),
            Self::AlertSheet(number) => (6, number),
            Self::PortfolioCard(number) => (7, number),
            Self::McpRequest(number) => (8, number),
            Self::TabStrips => (9, 0),
            Self::Financials => (10, 0),
            Self::Alerts => (11, 0),
            Self::AlertsWindow => (12, 0),
            Self::PaperFeed => (13, 0),
        };
        (kind << NUMBER_BITS) | number
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn no_two_owners_share_an_id() {
        let mut ids = vec![
            QuoteOwner::TabStrips.id(),
            QuoteOwner::Financials.id(),
            QuoteOwner::Alerts.id(),
            QuoteOwner::AlertsWindow.id(),
            QuoteOwner::PaperFeed.id(),
        ];
        for number in [0, 1, 7, (1 << NUMBER_BITS) - 1] {
            ids.extend([
                QuoteOwner::Tab(number).id(),
                QuoteOwner::ScriptPicker(number).id(),
                QuoteOwner::MarketStates(number).id(),
                QuoteOwner::ExtendedHours(number).id(),
                QuoteOwner::PaperCharts(number).id(),
                QuoteOwner::SymbolPicker(number).id(),
                QuoteOwner::AlertSheet(number).id(),
                QuoteOwner::PortfolioCard(number).id(),
                QuoteOwner::McpRequest(number).id(),
            ]);
        }
        let distinct: HashSet<u64> = ids.iter().copied().collect();
        assert_eq!(distinct.len(), ids.len());
        assert_eq!(QuoteOwner::Tab(7).id(), 7);
    }
}
