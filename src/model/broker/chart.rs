//! Whether a chart can place live orders, and why not when it cannot. Pure.
//!
//! A chart is tradable at a broker only when all of this holds: it is a market chart whose data
//! comes from the broker's own market-data source (so its symbol *is* the broker's market; nothing
//! is substituted), the connection is live, the credential may trade, the broker lists the market
//! and says it can be traded, and the chart is not in replay (a replay's prices are history; a click
//! on one must never become a live order).

use degenview_brokers::{
    Broker, BrokerSnapshot, MarketRef, OrderBlock, ProductId, ProductResolution,
};

/// Why a chart cannot place live orders. The sentences are shown to the user.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unavailable {
    NotAMarket,
    OtherSource,
    UnknownMarket,
    NotConnected,
    NotLive,
    NeedsAttention,
    /// The record of orders waiting for confirmation cannot be read, so an order that may be live
    /// could be missing from it.
    JournalUnreadable,
    ViewOnly,
    RulesNotRead,
    /// The broker's market list is loaded and this market is not on it.
    MarketNotOffered,
    /// The broker's own words for why this market cannot be traded with this account.
    MarketNotTradable(&'static str),
    InReplay,
    /// The venue is only read: nothing is ordered through it.
    ReadOnly,
}

impl Unavailable {
    pub fn text(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Self::NotAMarket => tr!("This chart has no market to trade."),
            Self::OtherSource => {
                tr!(
                    "This chart's data is not from this broker, so it is not its market. Open the broker's own chart of the market."
                )
            }
            Self::UnknownMarket => tr!("This is not a market the broker can trade."),
            Self::NotConnected => tr!("The broker is not connected."),
            Self::NotLive => {
                tr!("Waiting for the broker's connection. Orders are paused until it is back.")
            }
            Self::NeedsAttention => tr!("The broker needs attention. Open Settings ▸ Brokers."),
            Self::JournalUnreadable => {
                tr!(
                    "New orders are paused: the record of orders waiting for confirmation cannot be read. Cancelling still works."
                )
            }
            Self::ViewOnly => tr!("This key can view but not trade."),
            Self::RulesNotRead => tr!("Reading the market's rules…"),
            Self::MarketNotOffered => {
                tr!("This broker does not offer this market, so it cannot be traded here.")
            }
            Self::MarketNotTradable(reason) => reason,
            Self::InReplay => tr!("Not available during replay."),
            Self::ReadOnly => tr!("This connection only reads. Orders are not placed from here."),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChartTrading {
    Ready { product: ProductId },
    Unavailable(Unavailable),
}

impl ChartTrading {
    pub fn reason(&self) -> Option<Unavailable> {
        match self {
            Self::Ready { .. } => None,
            Self::Unavailable(reason) => Some(*reason),
        }
    }
}

/// The market a chart shows, as far as a broker can tell, and whether it may be traded now.
pub fn chart_trading(
    broker: &dyn Broker,
    market: Option<&MarketRef>,
    snapshot: Option<&BrokerSnapshot>,
    replay: bool,
) -> ChartTrading {
    let Some(market) = market else {
        return ChartTrading::Unavailable(Unavailable::NotAMarket);
    };
    let product = match broker.resolve_market(market) {
        ProductResolution::Market(product) => product,
        ProductResolution::OtherSource { .. } => {
            return ChartTrading::Unavailable(Unavailable::OtherSource);
        }
        ProductResolution::Unrecognised => {
            return ChartTrading::Unavailable(Unavailable::UnknownMarket);
        }
    };
    if broker.descriptor().read_only {
        return ChartTrading::Unavailable(Unavailable::ReadOnly);
    }
    let Some(snapshot) = snapshot else {
        return ChartTrading::Unavailable(Unavailable::NotConnected);
    };
    // The connection, the record of unconfirmed orders, the key's permission and the market's
    // rules are the crate's ladder; the first thing wrong is the reason.
    if let Some(block) = snapshot.order_block(&product) {
        return ChartTrading::Unavailable(match block {
            OrderBlock::NotLive => Unavailable::NotLive,
            OrderBlock::NeedsAttention => Unavailable::NeedsAttention,
            OrderBlock::JournalUnreadable => Unavailable::JournalUnreadable,
            OrderBlock::ViewOnly => Unavailable::ViewOnly,
            OrderBlock::RulesNotRead => Unavailable::RulesNotRead,
            OrderBlock::MarketNotOffered => Unavailable::MarketNotOffered,
            OrderBlock::MarketNotTradable(reason) => Unavailable::MarketNotTradable(reason),
        });
    }
    if replay {
        return ChartTrading::Unavailable(Unavailable::InReplay);
    }
    ChartTrading::Ready { product }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_brokers::{Status, registry};

    fn market(source: &str, symbol: &str) -> MarketRef {
        MarketRef {
            source: source.to_owned(),
            symbol: symbol.to_owned(),
        }
    }

    /// A broker trades the charts of the market source it names, and that name is one the app's
    /// own market data answers to: otherwise its charts could never offer a ticket.
    #[test]
    fn every_broker_names_a_market_source_the_app_charts() {
        for broker in registry::all() {
            let descriptor = broker.descriptor();
            let source =
                degenview_market_core::DataSource::from_watchlist_slug(descriptor.market_source);
            assert!(
                source.is_some(),
                "{} names the market source {:?}, which the app does not chart",
                descriptor.display_name,
                descriptor.market_source
            );
        }
    }

    /// Bitvavo's charts are `BTC-EUR`-style markets of the `bitvavo` source: the chart's own
    /// symbol is the broker's product, an euro chart is never a USDC market, and another venue's
    /// chart is not Bitvavo's.
    #[test]
    fn a_bitvavo_chart_is_the_same_named_bitvavo_market() {
        let broker =
            registry::by_id(degenview_brokers::bitvavo::ID).expect("Bitvavo is compiled in");
        // The app's own name for the source is upper case; the broker's is the lower-case slug a
        // chart's market carries, and both name one source.
        let source = broker.descriptor().market_source;
        assert!(
            degenview_market_core::DataSource::Bitvavo
                .watchlist_slug()
                .eq_ignore_ascii_case(source)
        );
        for (symbol, product) in [("BTC-EUR", "BTC-EUR"), ("btc-usdc", "BTC-USDC")] {
            assert_eq!(
                broker.resolve_market(&market(source, symbol)),
                ProductResolution::Market(ProductId::new(product)),
                "{symbol}"
            );
        }
        assert_eq!(
            chart_trading(broker, Some(&market("coinbase", "BTC-EUR")), None, false).reason(),
            Some(Unavailable::OtherSource)
        );
        assert_eq!(
            chart_trading(broker, Some(&market(source, "BTCEUR")), None, false).reason(),
            Some(Unavailable::UnknownMarket)
        );
    }

    /// Hyperliquid's spot pairs and perpetuals are one source here and two venues: each chart goes
    /// to its own under the very name it has, and is refused by the other.
    #[test]
    fn a_hyperliquid_chart_goes_to_the_venue_of_its_kind() {
        use degenview_brokers::hyperliquid;
        let source = degenview_market_core::DataSource::Hyperliquid.watchlist_slug();
        for (symbol, own, other) in [
            ("@107", hyperliquid::ID, hyperliquid::PERP_ID),
            ("PURR/USDC", hyperliquid::ID, hyperliquid::PERP_ID),
            ("BTC", hyperliquid::PERP_ID, hyperliquid::ID),
            ("xyz:SP500", hyperliquid::PERP_ID, hyperliquid::ID),
        ] {
            let resolve = |id| {
                registry::by_id(id)
                    .expect("Hyperliquid is compiled in")
                    .resolve_market(&market(source, symbol))
            };
            assert_eq!(
                resolve(own),
                ProductResolution::Market(ProductId::new(symbol)),
                "{symbol}"
            );
            assert_eq!(resolve(other), ProductResolution::Unrecognised, "{symbol}");
        }
    }

    #[test]
    fn the_reasons_are_checked_in_order_and_each_has_a_sentence() {
        let broker = registry::all()[0];
        let source = broker.descriptor().market_source;
        let reason =
            |market: Option<&MarketRef>| chart_trading(broker, market, None, false).reason();
        assert_eq!(reason(None), Some(Unavailable::NotAMarket));
        assert_eq!(
            reason(Some(&market("elsewhere", "BTC-USD"))),
            Some(Unavailable::OtherSource)
        );
        assert_eq!(
            reason(Some(&market(source, "not a symbol"))),
            Some(Unavailable::UnknownMarket)
        );
        // A good market, nothing connected.
        assert_eq!(
            reason(Some(&market(source, "BTC-USD"))),
            Some(Unavailable::NotConnected)
        );
        for reason in [
            Unavailable::NotAMarket,
            Unavailable::OtherSource,
            Unavailable::UnknownMarket,
            Unavailable::NotConnected,
            Unavailable::NotLive,
            Unavailable::NeedsAttention,
            Unavailable::ViewOnly,
            Unavailable::RulesNotRead,
            Unavailable::MarketNotOffered,
            Unavailable::MarketNotTradable(degenview_brokers::runtime::NOT_TRADABLE),
            Unavailable::InReplay,
            Unavailable::ReadOnly,
        ] {
            assert!(
                reason.text().ends_with('.') || reason.text().ends_with('…'),
                "{reason:?}"
            );
        }
    }

    /// A venue that is only read offers no order entry, connected or not.
    #[test]
    fn a_read_only_venue_is_never_tradable() {
        let broker = registry::by_id(degenview_brokers::bingx::perp::ID)
            .expect("BingX futures is compiled in");
        let chart = market(broker.descriptor().market_source, "BTCUSDT.P");
        assert_eq!(
            chart_trading(broker, Some(&chart), None, false).reason(),
            Some(Unavailable::ReadOnly)
        );
    }

    fn snapshot(
        status: Status,
        can_trade: bool,
        product: Option<&str>,
        tradable: bool,
    ) -> BrokerSnapshot {
        use degenview_brokers::{
            AccountId, AccountKind, AccountRef, Capabilities, OrderType, Permissions, Session,
            TifKind, Tradability,
        };
        let mut capabilities = std::collections::HashMap::new();
        if let Some(product) = product {
            capabilities.insert(
                ProductId::new(product),
                Capabilities {
                    tradable: if tradable {
                        Tradability::Yes
                    } else {
                        Tradability::No("no".to_owned())
                    },
                    order_types: vec![OrderType::Limit],
                    tif: vec![TifKind::GoodTilCancelled],
                    stop_limit_tif: vec![],
                    post_only: false,
                    quote_sized_market: false,
                    native_edit: true,
                    atomic_replace: false,
                    brackets: false,
                    margin: None,
                },
            );
        }
        let account = AccountRef {
            id: AccountId::new("a"),
            label: "Main".to_owned(),
            kind: AccountKind::Spot,
        };
        BrokerSnapshot {
            positions: Vec::new(),
            margin: Vec::new(),
            positions_ms: None,
            revision: 1,
            generation: 1,
            connected: 1,
            broker: registry::all()[0].descriptor().id,
            status,
            session: Some(Session {
                permissions: Permissions {
                    can_view: true,
                    can_trade,
                    trade_unstated: false,
                    can_transfer: false,
                },
                accounts: vec![account.clone()],
            }),
            account: Some(account),
            held_elsewhere: 0,
            balances: Vec::new(),
            balances_ms: None,
            orders: Vec::new(),
            fills: Vec::new(),
            pending: Vec::new(),
            products: std::sync::Arc::new(Vec::new()),
            capabilities: std::sync::Arc::new(capabilities),
            fees: None,
            last_sync_ms: None,
            last_error: None,
            journal_error: None,
        }
    }

    #[test]
    fn a_chart_is_tradable_only_when_every_condition_holds_and_the_first_failure_is_the_reason() {
        let broker = registry::all()[0];
        let source = broker.descriptor().market_source;
        let btc = market(source, "BTC-USD");
        let check = |snapshot: Option<&BrokerSnapshot>, replay: bool| {
            chart_trading(broker, Some(&btc), snapshot, replay)
        };

        let good = snapshot(Status::Live, true, Some("BTC-USD"), true);
        assert_eq!(
            check(Some(&good), false),
            ChartTrading::Ready {
                product: ProductId::new("BTC-USD")
            }
        );

        assert_eq!(check(None, false).reason(), Some(Unavailable::NotConnected));
        for status in [
            Status::Connecting,
            Status::Syncing,
            Status::Reconnecting {
                since_ms: 0,
                reason: "x".to_owned(),
            },
        ] {
            assert_eq!(
                check(Some(&snapshot(status, true, Some("BTC-USD"), true)), false).reason(),
                Some(Unavailable::NotLive)
            );
        }
        let failed = snapshot(
            Status::Failed(degenview_brokers::BrokerError::invalid("no")),
            true,
            Some("BTC-USD"),
            true,
        );
        assert_eq!(
            check(Some(&failed), false).reason(),
            Some(Unavailable::NeedsAttention)
        );
        // An unreadable record of unconfirmed orders pauses new orders, whatever else is true.
        let mut unreadable = snapshot(Status::Live, true, Some("BTC-USD"), true);
        unreadable.journal_error = Some(degenview_brokers::BrokerError::invalid("cannot be read"));
        assert_eq!(
            check(Some(&unreadable), false).reason(),
            Some(Unavailable::JournalUnreadable)
        );
        assert!(!unreadable.can_send_orders());
        assert_eq!(
            check(
                Some(&snapshot(Status::Live, false, Some("BTC-USD"), true)),
                false
            )
            .reason(),
            Some(Unavailable::ViewOnly)
        );
        assert_eq!(
            check(Some(&snapshot(Status::Live, true, None, true)), false).reason(),
            Some(Unavailable::RulesNotRead)
        );
        // A loaded market list that lacks this market says so, rather than "reading" for ever.
        assert_eq!(
            check(
                Some(&snapshot(Status::Live, true, Some("ETH-USD"), true)),
                false
            )
            .reason(),
            Some(Unavailable::MarketNotOffered)
        );
        // The broker's own words are what the user reads, not a generic sentence.
        let blocked = check(
            Some(&snapshot(Status::Live, true, Some("BTC-USD"), false)),
            false,
        )
        .reason();
        assert!(
            matches!(blocked, Some(Unavailable::MarketNotTradable(text)) if !text.is_empty()),
            "{blocked:?}"
        );
        // A replay refuses even a fully tradable market.
        assert_eq!(
            check(Some(&good), true).reason(),
            Some(Unavailable::InReplay)
        );
    }
}
