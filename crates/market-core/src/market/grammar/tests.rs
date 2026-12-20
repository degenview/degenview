//! Pins how every venue names its markets: the identity that saved charts, watchlists, drawings and
//! synced layouts are filed by must not change when the rules move. The values are in `pinned`.

use super::of;
use super::pinned::{
    EXPECTED, FACETS, PAIRS, RE_BASED, RE_READ, SPELLINGS, STORED_KEYS, UNTRIMMED,
};
use crate::{DataSource, InstrumentId, VenueSymbol};

fn spellings() -> Vec<(DataSource, &'static str)> {
    SPELLINGS
        .iter()
        .flat_map(|(source, typed)| typed.iter().map(|text| (*source, *text)))
        .collect()
}

fn id_of(key: &str) -> &str {
    key.split_once(':').map_or(key, |(_, id)| id)
}

#[test]
fn every_spelling_has_a_row_of_each_table() {
    let rows: Vec<_> = EXPECTED.iter().map(|row| (row.0, row.1)).collect();
    assert_eq!(spellings(), rows, "every spelling has its row, in order");
    let facets: Vec<_> = FACETS.iter().map(|row| (row.0, row.1)).collect();
    assert_eq!(
        spellings(),
        facets,
        "every spelling has its facets, in order"
    );
}

#[test]
fn every_venue_names_its_markets_as_it_always_has() {
    for (source, typed, key, display, base, quote) in EXPECTED {
        let instrument = InstrumentId::new(*source, *typed);
        let context = format!("{source:?} {typed:?}");
        assert_eq!(instrument.key(), *key, "key of {context}");
        assert_eq!(
            source.display_symbol(typed),
            *display,
            "display of {context}"
        );
        let re_based = RE_BASED
            .iter()
            .find(|row| (row.0, row.1) == (*source, *typed));
        let base = re_based.map_or(*base, |row| row.3);
        assert_eq!(source.base_asset(typed), base, "base of {context}");
        assert_eq!(
            source.quote_asset(typed).as_deref(),
            *quote,
            "quote of {context}"
        );
    }
}

#[test]
fn what_a_venue_is_asked_for_is_what_its_market_is_filed_under() {
    for (source, typed, key, ..) in EXPECTED {
        let symbol = VenueSymbol::new(*source, typed);
        assert_eq!(symbol.as_str(), id_of(key), "{source:?} {typed:?}");
    }
}

#[test]
fn a_market_is_the_one_its_id_names_however_it_was_typed() {
    for (source, typed, was_market, was_short_name, _) in FACETS {
        let re_read = RE_READ
            .iter()
            .find(|row| (row.0, row.1) == (*source, *typed));
        let (market, short_name) =
            re_read.map_or((*was_market, *was_short_name), |row| (row.4, row.5));
        let instrument = InstrumentId::new(*source, *typed);
        let context = format!("{source:?} {typed:?}");
        assert_eq!(instrument.market(), market, "market of {context}");
        assert_eq!(
            VenueSymbol::new(*source, typed).market(),
            market,
            "venue market of {context}"
        );
        assert_eq!(
            instrument.short_name(&source.base_asset(typed)),
            short_name,
            "short name of {context}"
        );
    }
}

#[test]
fn a_market_that_was_re_read_is_pinned_as_it_was_and_as_it_is() {
    for (source, typed, was_market, was_short_name, ..) in RE_READ {
        let facets = FACETS
            .iter()
            .find(|row| (row.0, row.1) == (*source, *typed))
            .expect("a re-read spelling is one of the pinned spellings");
        assert_eq!(
            (facets.2, facets.3),
            (*was_market, *was_short_name),
            "{source:?} {typed:?}: FACETS keeps what the old code read"
        );
    }
}

#[test]
fn a_market_whose_asset_changed_is_pinned_as_it_was() {
    for (source, typed, was, _) in RE_BASED {
        let row = EXPECTED
            .iter()
            .find(|row| (row.0, row.1) == (*source, *typed))
            .expect("a re-based spelling is one of the pinned spellings");
        assert_eq!(
            row.4, *was,
            "{source:?} {typed:?}: EXPECTED keeps what the old code read"
        );
    }
}

#[test]
fn a_ticker_splits_where_it_always_did() {
    for (source, typed, _, _, split) in FACETS {
        let ticker = typed.to_uppercase();
        assert_eq!(
            of(*source).split_pair(&ticker),
            *split,
            "{source:?} {ticker:?}"
        );
    }
}

#[test]
fn a_pair_is_written_as_the_venue_always_wrote_it() {
    for (source, base, quote, symbol) in PAIRS {
        assert_eq!(
            of(*source).pair_symbol(base, quote).as_deref(),
            *symbol,
            "{source:?} {base}/{quote}"
        );
    }
}

#[test]
fn a_stored_key_is_respelled_and_read_as_it_always_was() {
    for (stored, respelled, current) in STORED_KEYS {
        assert_eq!(
            InstrumentId::rekey(stored).as_deref(),
            *respelled,
            "rekey of {stored}"
        );
        assert_eq!(
            InstrumentId::current_key(stored).as_deref(),
            *current,
            "current key of {stored}"
        );
    }
    for (_, _, key, ..) in EXPECTED {
        assert_eq!(InstrumentId::rekey(key).as_deref(), Some(*key), "{key}");
    }
}

#[test]
fn a_stored_instrument_is_trimmed_where_it_is_read() {
    for (source, padded, _, key) in UNTRIMMED {
        let stored = serde_json::json!({ "source": source, "symbol": padded });
        let read: InstrumentId = serde_json::from_value(stored).expect("an instrument");
        assert_eq!(read.key(), *key, "{source:?} {padded:?}");
        assert_eq!(read, InstrumentId::new(*source, *padded));
    }
}

#[test]
fn a_search_looks_for_what_the_venue_lists_under_its_legacy_names() {
    let kraken = of(DataSource::Kraken);
    assert_eq!(kraken.listed_as("XBTUSD"), "BTCUSD");
    assert_eq!(kraken.listed_as("XDGXBT"), "DOGEBTC");
    assert_eq!(kraken.listed_as("ETHUSD"), "ETHUSD");
    // Only Kraken writes them: elsewhere the letters are part of an asset's name.
    assert_eq!(of(DataSource::Binance).listed_as("XBTUSDT"), "XBTUSDT");
}

#[test]
fn kraken_is_asked_for_nano_by_its_own_name() {
    let kraken = of(DataSource::Kraken);
    // Nano's ticker is `XNO`; Kraken lists it as `NANO` and does not know `XNO`.
    assert_eq!(
        kraken.pair_symbol("XNO", "USD").as_deref(),
        Some("NANO/USD")
    );
    assert_eq!(kraken.id("xno/eur"), "NANO/EUR");
    assert_eq!(kraken.id("XNO"), "NANO/USD");
    assert_eq!(kraken.id("NANO/USD"), "NANO/USD");
    assert_eq!(kraken.listed_as("XNOUSD"), "NANOUSD");
    // Elsewhere `XNO` is Nano's name and stays.
    assert_eq!(of(DataSource::Binance).listed_as("XNOUSDT"), "XNOUSDT");
}

#[test]
fn kraken_is_asked_for_luna_classic_as_luna() {
    let kraken = of(DataSource::Kraken);
    assert_eq!(
        kraken.pair_symbol("LUNC", "USD").as_deref(),
        Some("LUNA/USD")
    );
    assert_eq!(kraken.id("lunc/eur"), "LUNA/EUR");
    assert_eq!(kraken.id("LUNA/USD"), "LUNA/USD");
    assert_eq!(kraken.listed_as("LUNCUSD"), "LUNAUSD");
    assert_eq!(of(DataSource::Binance).listed_as("LUNCUSDT"), "LUNCUSDT");
}

#[test]
fn a_market_kraken_lists_under_its_own_name_wears_the_coin_the_coin_lists_know() {
    let kraken = DataSource::Kraken;
    assert_eq!(kraken.multiple_of("NANO/USD").as_deref(), Some("XNO"));
    assert_eq!(kraken.multiple_of("nano/eur").as_deref(), Some("XNO"));
    assert_eq!(kraken.multiple_of("NANO").as_deref(), Some("XNO"));
    assert_eq!(kraken.multiple_of("LUNA/USD").as_deref(), Some("LUNC"));
    assert_eq!(kraken.multiple_of("LUNA2/USD").as_deref(), Some("LUNA"));
    let bitvavo = DataSource::Bitvavo;
    assert_eq!(bitvavo.multiple_of("LUNA-EUR").as_deref(), Some("LUNC"));
    assert_eq!(bitvavo.multiple_of("LUNA2-EUR").as_deref(), Some("LUNA"));
    assert_eq!(bitvavo.multiple_of("BTC-EUR"), None);
    // The market keeps its own name.
    assert_eq!(kraken.base_asset("NANO/USD"), "NANO");
    assert_eq!(kraken.base_asset("LUNA/USD"), "LUNA");
    for own in ["BTC/USD", "ETH/BTC", "NANOX/USD", "USD/NANO", ""] {
        assert_eq!(kraken.multiple_of(own), None, "{own}");
    }
    // Elsewhere `LUNA` is the new Terra.
    assert_eq!(DataSource::Binance.multiple_of("LUNAUSDT"), None);
    assert_eq!(DataSource::Binance.multiple_of("XNOUSDT"), None);
}
