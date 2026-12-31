//! A saved layout changed underneath an open tab: another Mac's edit, stored by iCloud Sync.

use crate::model::SavedView;
use crate::workspace::ChartWorkspace;
use crate::workspace::test_support::{chart_with_drawings, empty_workspace};
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, Timeframe};
use eframe::egui;

/// Another Mac's edit of the one saved layout, as iCloud Sync stores it.
fn store_remote(workspace: &ChartWorkspace, edit: impl FnOnce(&mut SavedView)) {
    let mut views = workspace.load_saved_views();
    edit(&mut views[0]);
    lock(&workspace.store).replace_saved_views(&views).unwrap();
}

fn saved_tab() -> (ChartWorkspace, u64) {
    let mut workspace = empty_workspace(8);
    let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
    assert!(workspace.save_named("Nico".to_owned(), Some(true)));
    (workspace, chart)
}

/// What another Mac changed: a symbol, the timeframe, an indicator, and a second chart.
fn elsewhere(view: &mut SavedView) {
    view.timeframe = Timeframe::HOUR_1;
    view.charts[0].symbol = "ETHUSDT".into();
    view.charts[0].indicators.show_volume = !view.charts[0].indicators.show_volume;
    let mut added = view.charts[0].clone();
    added.id = 40;
    added.symbol = "SOLUSDT".into();
    view.charts.push(added);
    view.columns = None;
}

fn symbols(view: &SavedView) -> Vec<&str> {
    view.charts.iter().map(|c| c.symbol.as_str()).collect()
}

#[test]
fn an_open_layout_takes_what_another_mac_changed_instead_of_saving_over_it() {
    let (mut workspace, _) = saved_tab();
    store_remote(&workspace, elsewhere);
    let theirs = workspace.load_saved_views()[0].clone();

    workspace.merge_stored_layout();

    assert!(!workspace.is_dirty(), "it is already stored");
    assert!(workspace.save_active(true));
    let stored = workspace.load_saved_views()[0].clone();
    assert_eq!(symbols(&stored), ["ETHUSDT", "SOLUSDT"]);
    assert_eq!(stored.timeframe, Timeframe::HOUR_1);
    assert_eq!(
        stored.charts[0].indicators.show_volume,
        theirs.charts[0].indicators.show_volume
    );
}

#[test]
fn a_save_keeps_both_this_tabs_edit_and_another_macs() {
    let (mut workspace, chart) = saved_tab();
    workspace.charts[0].scale_inverted = true;
    store_remote(&workspace, elsewhere);

    assert!(workspace.save_active(true));

    let stored = workspace.load_saved_views()[0].clone();
    assert_eq!(symbols(&stored), ["ETHUSDT", "SOLUSDT"]);
    assert_eq!(stored.timeframe, Timeframe::HOUR_1);
    let first = stored.charts.iter().find(|c| c.id == chart).unwrap();
    assert!(first.scale_inverted, "the edit made here");
}

#[test]
fn a_chart_added_here_and_one_added_elsewhere_under_the_same_id_both_stay() {
    let (mut workspace, _) = saved_tab();
    let mine = chart_with_drawings(&mut workspace, "DOGEUSDT", &[]);
    store_remote(&workspace, |view| {
        let mut added = view.charts[0].clone();
        added.id = mine;
        added.symbol = "SOLUSDT".into();
        view.charts.push(added);
        view.columns = None;
    });

    assert!(workspace.save_active(true));

    let stored = workspace.load_saved_views()[0].clone();
    let mut found = symbols(&stored);
    found.sort_unstable();
    assert_eq!(found, ["BTCUSDT", "DOGEUSDT", "SOLUSDT"]);
    let mut ids: Vec<u64> = stored.charts.iter().map(|c| c.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 3);
}

#[test]
fn a_chart_removed_elsewhere_leaves_an_open_layout_unless_it_was_edited_here() {
    for edited in [false, true] {
        let (mut workspace, _) = saved_tab();
        let second = chart_with_drawings(&mut workspace, "SOLUSDT", &[]);
        assert!(workspace.save_active(true));
        if edited {
            let chart = workspace.charts.iter_mut().find(|c| c.id == second);
            chart.unwrap().scale_inverted = true;
        }
        store_remote(&workspace, |view| {
            view.charts.retain(|c| c.id != second);
            view.columns = None;
        });

        assert!(workspace.save_active(true));

        let stored = workspace.load_saved_views()[0].charts.len();
        assert_eq!(stored, if edited { 2 } else { 1 }, "edited: {edited}");
    }
}

#[test]
fn a_tab_restored_from_an_old_session_does_not_bring_back_the_old_structure() {
    let (workspace, _) = saved_tab();
    let session = workspace.persisted();
    store_remote(&workspace, elsewhere);

    let mut restored = ChartWorkspace::restored(
        session,
        workspace.watchlist.clone(),
        workspace.quote_book.clone(),
        workspace.quote_coordinator.clone(),
        workspace.store.clone(),
        &egui::Context::default(),
    );

    assert!(!restored.is_dirty());
    assert!(restored.save_active(true));
    assert_eq!(
        symbols(&restored.load_saved_views()[0]),
        ["ETHUSDT", "SOLUSDT"]
    );
}

#[test]
fn a_market_opened_into_the_last_layout_is_not_taken_back_by_another_macs_edit() {
    let (first, _) = saved_tab();
    let mut workspace = empty_workspace(9);
    workspace.store = first.store.clone();
    workspace.open_in_last_layout(
        &degenview_market_core::InstrumentId::new(DataSource::Binance, "PEPEUSDT"),
        &egui::Context::default(),
    );
    assert!(!workspace.is_dirty());
    store_remote(&workspace, |view| view.timeframe = Timeframe::HOUR_1);

    workspace.merge_stored_layout();

    assert_eq!(workspace.charts[0].symbol, "PEPEUSDT");
    assert_eq!(workspace.timeframe(), Timeframe::HOUR_1);
    assert!(!workspace.is_dirty(), "as before the other Mac's edit");
}
