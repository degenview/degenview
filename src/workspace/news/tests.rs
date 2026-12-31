use super::*;
use crate::model::watchlist::WatchlistInstrument;
use crate::workspace::test_support::empty_workspace;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;

#[test]
fn the_watchlist_scope_asks_about_the_listed_markets() {
    let mut workspace = empty_workspace(1);
    let list = {
        let mut store = lock(&workspace.watchlist);
        let list = store.create_list("News", None).expect("a list");
        for (source, symbol) in [
            (DataSource::Alpaca, "AAPL"),
            (DataSource::Polymarket, "0xabc"),
        ] {
            let row = WatchlistInstrument::new(InstrumentId::new(source, symbol), symbol, symbol);
            store.add_to_list(list, row).expect("added");
        }
        list
    };
    workspace.watchlist_pane.select_list(list);
    // A prediction market has no news to ask for.
    assert_eq!(
        workspace.news_query(Scope::Watchlist, None),
        Query::about([Subject::Share {
            ticker: "AAPL".to_owned()
        }])
    );
    assert_eq!(workspace.news_query(Scope::Symbol, None), None);
}
