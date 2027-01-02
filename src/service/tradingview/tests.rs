use super::cache::testing::{self, Fake, Scratch};
use super::*;
use crate::model::tradingview::fixtures;

#[test]
fn only_layouts_drawings_watchlists_and_own_scripts_are_read() {
    for url in [
        "https://www.tradingview.com/chart/AbCd1234/",
        "https://www.tradingview.com/chart/",
        "https://de.tradingview.com/chart/AbCd1234/?symbol=A",
        "https://charts-storage.tradingview.com/charts-storage/get/layout/AbCd1234/sources?jwt=x",
        "https://charts-storage.tradingview.com/charts-storage/get/user/sources?layout_id=Ab&jwt=x",
        "https://charts-storage.tradingview.com/charts-storage/get/layout/Ab/sources/batch/symbol?layout_id=Ab",
        "https://charts-storage.tradingview.com/charts-storage/get/layout/Ab/sources/batch/base?layout_id=Ab",
        "https://www.tradingview.com/api/v1/symbols_list/all/",
        "https://www.tradingview.com/api/v1/symbols_list/custom/42",
        "https://pine-facade.tradingview.com/pine-facade/get/USER%3Babc/2.0",
        "https://pine-facade.tradingview.com/pine-facade/list/?filter=saved",
    ] {
        assert!(route(url).is_some(), "{url}");
    }
    for url in [
        "https://www.tradingview.com/api/v1/user/profile/me/",
        "https://www.tradingview.com/accounts/signin/",
        "https://www.tradingview.com/chart/-/XyZ12345/json/",
        "https://www.tradingview.com/api/v1/symbols_list/colored/",
        "https://pine-facade.tradingview.com/pine-facade/get/STD%3BSMA/last",
        "https://pine-facade.tradingview.com/pine-facade/list/?filter=standard",
        "https://evil.example/chart/AbCd1234/",
        "https://tradingview.com.evil.example/chart/AbCd1234/",
        "https://charts-storage.tradingview.com/charts-storage/get/user/sizes",
        "https://charts-storage.tradingview.com/charts-storage/layout/Ab/sizes",
        "https://charts-storage.tradingview.com/charts-storage/get/layout/Ab/sources/batch/other",
    ] {
        assert_eq!(route(url), None, "{url}");
    }
}

#[test]
fn a_drawings_address_says_what_its_answer_lists_all_of() {
    let base = "https://charts-storage.tradingview.com/charts-storage/get";
    let of = |path: &str| scope(&format!("{base}/{path}"));
    let market = |sets: &[&str]| {
        Some(Scope {
            sets: sets.iter().map(|set| (*set).to_owned()).collect(),
            of: Covered::Market(
                crate::model::tradingview::TvSymbol::read("BINANCE:BTCUSDT").expect("a symbol"),
            ),
        })
    };
    let indicators = |sets: &[&str], besides: &[&str]| {
        Some(Scope {
            sets: sets.iter().map(|set| (*set).to_owned()).collect(),
            of: Covered::Indicators {
                besides: besides.iter().map(|series| (*series).to_owned()).collect(),
            },
        })
    };
    assert_eq!(
        of("layout/Ab/sources?chart_id=_shared&symbol=BINANCE%3ABTCUSDT&jwt=t"),
        market(&["_shared"])
    );
    assert_eq!(
        of("layout/Ab/sources/batch/symbol?chart_id=1&symbol=BINANCE%3ABTCUSDT"),
        market(&["1", "_shared", "UserSync"])
    );
    assert_eq!(
        of("user/sources?symbol=BINANCE%3ABTCUSDT&jwt=t"),
        market(&["UserSync"])
    );
    assert_eq!(
        of("layout/Ab/sources?chart_id=1&excludeOwnerSource=_seriesId"),
        indicators(&["1"], &["_seriesId"])
    );
    assert_eq!(
        of("layout/Ab/sources/batch/base?ownerSourceCharts=%7B%221%22%3A%22_seriesId%22%7D"),
        indicators(&["1"], &["_seriesId"])
    );
    // An old layout's price series have ids of their own.
    assert_eq!(
        of(
            "layout/Ab/sources/batch/base?ownerSourceCharts=%7B%221%22%3A%22id6k4X%22%2C%222%22%3A%22Vb2%22%7D"
        ),
        indicators(&["1", "2"], &["id6k4X", "Vb2"])
    );
    for unknown in [
        "layout/Ab/sources?chart_id=1&symbol=",
        "layout/Ab/sources?symbol=BINANCE%3ABTCUSDT",
        "layout/Ab/sources?jwt=t",
        "layout/Ab/sources/batch/base?layout_id=Ab",
    ] {
        assert_eq!(of(unknown), None, "{unknown}");
    }
}

#[test]
fn a_chosen_folder_is_scanned_into_a_library() {
    let temp = Scratch::new();
    let sources = fixtures::sources("Ab", 1, &[fixtures::trend_line("a")]);
    let Document::Sources { json, .. } = sources.document else {
        unreachable!();
    };
    let batch = fixtures::layout_response(
        "Ab",
        2,
        serde_json::json!({"1": {"sources": fixtures::by_id(&[fixtures::trend_line("b")])}}),
    );
    let Document::Sources { json: batch, .. } = batch.document else {
        unreachable!();
    };
    testing::simple(
        &temp.path().join("Cache/Cache_Data"),
        &[
            Fake::gzipped(
                "https://charts-storage.tradingview.com/charts-storage/get/layout/Ab/sources?jwt=t",
                &json,
            ),
            Fake::gzipped(
                "https://charts-storage.tradingview.com/charts-storage/get/layout/Ab/sources/batch/symbol?layout_id=Ab",
                &batch,
            ),
        ],
    );
    let scan = scan(Some(temp.path())).unwrap();
    assert_eq!(scan.folder, temp.path());
    assert_eq!(scan.library.layouts[0].drawings.len(), 2);
}

#[test]
fn a_folder_without_a_cache_and_a_cache_without_charts_say_so() {
    let temp = Scratch::new();
    assert!(matches!(scan(Some(temp.path())), Err(ScanError::NotACache)));
    testing::simple(temp.path(), &[Fake::ok("https://www.tradingview.com/", "")]);
    assert!(matches!(
        scan(Some(temp.path())),
        Err(ScanError::NothingFound)
    ));
}

#[test]
fn a_sandbox_that_finds_nothing_says_to_point_at_the_folder() {
    assert!(matches!(nowhere(false, true), ScanError::Sandboxed));
    assert!(matches!(nowhere(false, false), ScanError::NotInstalled));
    assert!(matches!(nowhere(true, true), ScanError::NotACache));
    assert!(ScanError::Sandboxed.hint().contains(".config/TradingView"));
}
