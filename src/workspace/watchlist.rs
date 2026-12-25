//! The watchlist sidebar: drawing it and acting on what it reports.

use super::ChartWorkspace;
use super::alerts::AlertRequest;
use crate::i18n::tr;
use crate::model::alert::AlertAsset;
use crate::model::chart::events::new_york;
use crate::model::watchlist::text::ImportReport;
use crate::model::watchlist::{EntryId, WatchlistError, WatchlistInstrument, WatchlistNotice};
use crate::service::system::file_dialog;
use crate::service::work_queue::{self, Pending};
use crate::ui::fundamentals::financials::Place;
use crate::ui::watchlist::sidebar::{
    self, WatchlistAction, WatchlistSidebarInput, WatchlistSidebarState,
};
use degenview_fundamentals::{Part, Priority};
use degenview_market_core::DataSource;
use degenview_market_core::InstrumentId;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::Arc;

/// Shows why a change was refused. A failed save already shows the store's own message.
fn report_watchlist(slot: &mut Option<WatchlistNotice>, result: Result<(), WatchlistError>) {
    match result {
        Ok(()) | Err(WatchlistError::SaveFailed) => {}
        Err(error) => *slot = Some(error.notice()),
    }
}

/// Asks for a file of watchlist symbols and reads it, on the workers that wait on the user. The
/// answer is `None` when the user cancels.
fn read_import_file(ctx: &egui::Context) -> Pending<Result<Option<String>, String>> {
    work_queue::SNAPSHOTS.start(Some(ctx.into()), || {
        file_dialog::choose_csv(tr!("Choose watchlist symbols")).and_then(|path| {
            path.map(|path| {
                file_dialog::read_text_up_to(&path, crate::model::watchlist::text::MAX_IMPORT_BYTES)
            })
            .transpose()
        })
    })
}

/// Asks where to save the watchlist `name` and writes `text` there, on the workers that wait on
/// the user.
fn export_to_file(ctx: &egui::Context, name: &str, text: String) -> Pending<Result<(), String>> {
    let file_name = crate::model::watchlist::text::export_file_name(name);
    work_queue::SNAPSHOTS.start(Some(ctx.into()), move || {
        file_dialog::choose_save_path(tr!("Export watchlist"), &file_name)
            .and_then(|path| {
                path.map(|path| file_dialog::write_text(&path, &text))
                    .transpose()
            })
            .map(|_| ())
    })
}

/// The watchlist sidebar's side of a tab: whether it shows, its own view state, what it last had
/// to say, and the requests it hands to the rest of the tab (a list for the symbol picker to add
/// to, a market to open in a new tab).
#[derive(Default)]
pub(super) struct WatchlistPane {
    /// Saved with the tab and its layouts.
    visible: bool,
    sidebar: WatchlistSidebarState,
    import_report: Option<ImportReport>,
    /// Why the last change was refused, until dismissed.
    notice: Option<WatchlistNotice>,
    /// The export being written.
    file_result: Option<Pending<Result<(), String>>>,
    /// The list a list's plus opened the symbol picker for; a pick is added to it.
    picker_target: Option<EntryId>,
    /// A row asked to open in a new tab; the app opens it after the frame.
    open_in_new_tab: Option<WatchlistInstrument>,
    /// A button under the detail card asked for the Financials window.
    open_financials: Option<(InstrumentId, Place)>,
    /// The detail card asked for the SEC settings.
    open_sec_settings: bool,
}

impl WatchlistPane {
    pub(super) fn is_visible(&self) -> bool {
        self.visible
    }

    pub(super) fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    pub(super) fn selected_list_id(&self) -> Option<EntryId> {
        self.sidebar.selected_list_id()
    }

    pub(super) fn restore_selected_list(&mut self, id: Option<EntryId>) {
        self.sidebar.restore_selected_list(id);
    }

    #[cfg(test)]
    pub(super) fn shown_list<'a>(
        &self,
        lists: &'a [crate::model::watchlist::Watchlist],
    ) -> Option<&'a crate::model::watchlist::Watchlist> {
        self.sidebar.shown_list(lists)
    }

    #[cfg(test)]
    pub(super) fn select_list(&mut self, id: EntryId) {
        self.sidebar.select_list(id);
    }

    pub(super) fn toggle(&mut self) {
        self.visible = !self.visible;
    }

    /// Shows why a change was refused (a failed save shows the store's own message).
    pub(super) fn report(&mut self, result: Result<(), WatchlistError>) {
        report_watchlist(&mut self.notice, result);
    }

    /// The list the open symbol picker adds to, if it was opened for one.
    pub(super) fn picker_target(&self) -> Option<EntryId> {
        self.picker_target
    }

    /// The picker closed: a list is only its target while it is open.
    pub(super) fn clear_picker_target(&mut self) {
        self.picker_target = None;
    }

    #[cfg(test)]
    pub(super) fn set_picker_target(&mut self, list: Option<EntryId>) {
        self.picker_target = list;
    }

    /// The stock and place the detail card asked the Financials window for, once.
    pub(super) fn take_financials_request(&mut self) -> Option<(InstrumentId, Place)> {
        self.open_financials.take()
    }

    /// Whether the detail card asked for the SEC settings, once.
    pub(super) fn take_sec_settings_request(&mut self) -> bool {
        std::mem::take(&mut self.open_sec_settings)
    }

    /// The market a row asked to open in a new tab, once.
    pub(super) fn take_new_tab_request(&mut self) -> Option<WatchlistInstrument> {
        self.open_in_new_tab.take()
    }

    /// Whether the detail card under the watchlist rows is shown.
    pub(super) fn shows_detail(&self) -> bool {
        self.sidebar.shows_detail()
    }

    /// Sets whether the detail card under the watchlist rows is shown.
    pub(super) fn set_shows_detail(&mut self, shows: bool) {
        self.sidebar.set_shows_detail(shows);
    }
}

impl ChartWorkspace {
    /// The sidebar at the right while it is shown; hidden, its quote demand stops.
    pub(super) fn show_watchlist_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if !self.watchlist_pane.visible {
            self.suspend_watchlist_demand();
            return;
        }
        let minimum_width = self
            .watchlist
            .lock()
            .ok()
            .map(|store| self.watchlist_pane.sidebar.minimum_width(store.lists()))
            .unwrap_or(286.0);
        egui::Panel::right("watchlist")
            .default_size(minimum_width.max(270.0))
            .min_size(minimum_width)
            .max_size(640.0)
            .frame(
                egui::Frame::new()
                    .fill(crate::ui::theme::chrome())
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ui, |ui| self.show_watchlist(ui, ctx));
    }

    fn show_watchlist(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some(export) = &mut self.watchlist_pane.file_result {
            if let Some(Err(error)) = export.poll() {
                self.watchlist_pane.notice = Some(WatchlistNotice::new(tr!("File Error"), error));
            }
            if !export.is_pending() {
                self.watchlist_pane.file_result = None;
            }
        }
        let (actions, selected) = {
            let watchlist = Arc::clone(&self.watchlist);
            let store = lock(&watchlist);
            let lists = store.lists();
            let flags = store.flags();
            let (book, now_ms) = (&self.quote_book, crate::clock::now_ms());
            let quote = |id: &InstrumentId| book.get_at_chart(id, now_ms);
            let trends = crate::service::month_trends().snapshot();
            let focused_market = self
                .resolved_focused_id()
                .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
                .map(|chart| InstrumentId::new(chart.source, &chart.symbol));
            let store_notice = store
                .last_error()
                .map(|message| WatchlistNotice::new(tr!("Couldn\u{2019}t Save"), message));
            let host = self.fundamentals.as_ref();
            let fundamentals = |id: &InstrumentId| {
                let parts = [Part::Actions, Part::Filings, Part::Facts];
                host.and_then(|host| host.view(ctx, id, &parts, Priority::Interactive))
            };
            let volume = |id: &InstrumentId| crate::service::month_trends().volume(&id.key());
            let input = WatchlistSidebarInput {
                volume: &volume,
                fundamentals: &fundamentals,
                today: new_york(crate::clock::now_ms()).0,
                lists,
                flags,
                quote: &quote,
                trends: &trends,
                focused_market: focused_market.as_ref(),
                load_failed: store.load_failed(),
                error: self
                    .watchlist_pane
                    .notice
                    .as_ref()
                    .or(store_notice.as_ref()),
                import_report: self.watchlist_pane.import_report.as_ref(),
            };
            let actions = sidebar::show(ui, &mut self.watchlist_pane.sidebar, &input);
            // The row the sidebar just drew lit: the only stock a focused socket follows.
            let selected = self
                .watchlist_pane
                .sidebar
                .shown_list(lists)
                .and_then(|list| self.watchlist_pane.sidebar.selected_instrument(list));
            (actions, selected)
        };
        // Only the rows on screen ask for prices, not every list in the library.
        self.quote_coordinator.set_sidebar_demand(
            self.id,
            self.watchlist_pane.sidebar.quote_demand().to_vec(),
            true,
        );
        self.quote_coordinator.set_sidebar_focus(self.id, selected);
        let repaint = ctx.clone();
        let arrived: Arc<dyn Fn() + Send + Sync> = Arc::new(move || repaint.request_repaint());
        crate::service::month_trends().request(
            self.watchlist_pane.sidebar.trend_demand(),
            Arc::clone(&arrived),
        );
        // The card's volume comes from the same daily candles as a row's chart.
        if let Some(market) = self.watchlist_pane.sidebar.detail_demand() {
            crate::service::month_trends().request(std::slice::from_ref(market), arrived);
        }
        self.apply_watchlist_actions(actions, ctx);
    }

    /// Closing the sidebar stops its quote demand at once; a background tab or a covered
    /// window never reaches here and is covered by the demand's lease.
    pub(super) fn suspend_watchlist_demand(&self) {
        self.quote_coordinator
            .set_sidebar_demand(self.id, Vec::new(), false);
        self.quote_coordinator.set_sidebar_focus(self.id, None);
    }

    fn apply_watchlist_actions(&mut self, actions: Vec<WatchlistAction>, ctx: &egui::Context) {
        let mut opens: Vec<(bool, WatchlistInstrument)> = Vec::new();
        {
            let mut store = lock(&self.watchlist);
            for action in actions {
                match action {
                    WatchlistAction::Open(item) => opens.push((true, item)),
                    WatchlistAction::AddChart(item) => opens.push((false, item)),
                    WatchlistAction::OpenInNewTab(item) => {
                        // Hand off after the store lock is released.
                        self.watchlist_pane.open_in_new_tab = Some(item);
                    }
                    WatchlistAction::AddSymbol { list } => {
                        if let Some(list_id) = list
                            && let Some(name) = store
                                .lists()
                                .iter()
                                .find(|candidate| candidate.id == list_id)
                                .map(|candidate| candidate.name.clone())
                        {
                            self.watchlist_pane.picker_target = Some(list_id);
                            self.symbol_picker.open_for_watchlist(&name);
                        }
                    }
                    WatchlistAction::OpenFinancials { instrument, place } => {
                        self.watchlist_pane.open_financials = Some((instrument, place));
                    }
                    WatchlistAction::OpenSecSettings => {
                        self.watchlist_pane.open_sec_settings = true;
                    }
                    WatchlistAction::CreateAlert(item) => {
                        self.alerts.request(AlertRequest::market(AlertAsset::new(
                            item.instrument.clone(),
                            item.instrument
                                .short_name(&crate::ui::watchlist::rows::icon_base_symbol(&item)),
                            item.shown_name().to_owned(),
                        )));
                    }
                    WatchlistAction::CreateList { name, with } => {
                        let result = store.create_list(&name, with).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::RenameList { id, name } => {
                        let result = store.rename_list(id, &name).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::DuplicateList { id, name } => {
                        let result = store.duplicate_list(id, &name).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::DeleteList(id) => {
                        let result = store.delete_list(id).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::AddToList { list, item } => {
                        let result = store.add_to_list(list, item).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::RemoveFromList { list, instrument } => {
                        let result = store.remove_from_list(list, &instrument).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::RemoveEntry { list, entry } => {
                        let result = store.remove_entry(list, entry).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::MoveToSection {
                        list,
                        entry,
                        section,
                    } => {
                        let result = store.move_instruments(list, &[entry], section).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::Move { list, mv } => {
                        let result = store.move_entries(list, &mv.ids, mv.before).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::MoveToSectionByDrop { list, mv } => {
                        let result = store
                            .move_instruments(list, &mv.ids, mv.section)
                            .map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::AddSection { list, title } => {
                        let result = store.add_section(list, &title).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::RenameSection {
                        list,
                        section,
                        title,
                    } => {
                        let result = store.rename_section(list, section, &title).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::DeleteSection { list, section } => {
                        let result = store.delete_section(list, section).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::SetSectionCollapsed {
                        list,
                        section,
                        collapsed,
                    } => {
                        let result = store
                            .set_section_collapsed(list, section, collapsed)
                            .map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::SetSort { list, sort } => {
                        let result = store.set_sort(list, sort).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::SetColumn {
                        list,
                        column,
                        visible,
                    } => {
                        let result = store.set_column(list, column, visible).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::SetShowsDescription { list, shows } => {
                        let result = store.set_shows_description(list, shows).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::SetShowsChart { list, shows } => {
                        let result = store.set_shows_chart(list, shows).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::SetSymbolDisplay { list, display } => {
                        let result = store.set_symbol_display(list, display).map(|_| ());
                        report_watchlist(&mut self.watchlist_pane.notice, result);
                    }
                    WatchlistAction::SetFlag { instrument, flag } => {
                        store.set_flag(&instrument, flag);
                    }
                    WatchlistAction::Import { list, text } => {
                        let stocks = crate::service::keychain::api_keys::stock_source();
                        match store.import_into(list, &text, stocks) {
                            Ok(report) => {
                                self.watchlist_pane.import_report = Some(report);
                                self.watchlist_pane.notice = None;
                            }
                            Err(error) => {
                                report_watchlist(&mut self.watchlist_pane.notice, Err(error))
                            }
                        }
                    }
                    WatchlistAction::BeginImport => self.watchlist_pane.import_report = None,
                    WatchlistAction::ChooseImportFile => {
                        self.watchlist_pane
                            .sidebar
                            .read_import_file(read_import_file(ctx));
                    }
                    WatchlistAction::ImportLocalSource {
                        list,
                        add_to_favorites,
                    } => {
                        self.watchlist_pane
                            .sidebar
                            .set_importing(list, add_to_favorites);
                    }
                    WatchlistAction::ImportSource {
                        draft,
                        list: _,
                        add_to_favorites,
                    } => {
                        let id = format!("file-{:x}", getrandom::u64().unwrap_or(0));
                        let Some((source, series)) = draft.build(&id) else {
                            report_watchlist(
                                &mut self.watchlist_pane.notice,
                                Err(WatchlistError::PersistenceUnavailable),
                            );
                            continue;
                        };
                        if crate::host::custom::DataSourcesHost::save_and_activate_catalog(
                            &lock(&self.store),
                            source,
                            series,
                        )
                        .is_err()
                        {
                            report_watchlist(
                                &mut self.watchlist_pane.notice,
                                Err(WatchlistError::SaveFailed),
                            );
                            continue;
                        }
                        if add_to_favorites && let Some(first) = store.data_series().last() {
                            let instrument =
                                InstrumentId::new(DataSource::Custom, first.code.clone());
                            let item = WatchlistInstrument::new(
                                instrument,
                                first.name.clone(),
                                first.code.clone(),
                            );
                            let favorites = store.favorites();
                            let result = store.add_to_list(favorites, item).map(|_| ());
                            report_watchlist(&mut self.watchlist_pane.notice, result);
                        }
                    }
                    WatchlistAction::Export { list } => {
                        if let Some(text) = store.export(list) {
                            let name = store
                                .lists()
                                .iter()
                                .find(|candidate| candidate.id == list)
                                .map(|candidate| candidate.name.clone())
                                .unwrap_or_else(|| tr!("Watchlist").to_owned());
                            self.watchlist_pane.file_result =
                                Some(export_to_file(ctx, &name, text));
                        }
                    }
                    WatchlistAction::CopyText(text) => ctx.copy_text(text),
                    WatchlistAction::DismissError => {
                        self.watchlist_pane.notice = None;
                        store.clear_error();
                    }
                }
            }
        }
        for (open, item) in opens {
            if open {
                self.open_watchlist_instrument(&item, ctx);
            } else {
                self.add_chart_from_instrument(&item, ctx);
            }
        }
    }

    pub(super) fn open_watchlist_instrument(
        &mut self,
        item: &WatchlistInstrument,
        ctx: &egui::Context,
    ) {
        // A card is not a market: show the one already here, else add it beside the others
        // (never replace the focused chart's market with it).
        if let Some(card) = item.card {
            self.add_card(card);
            return;
        }
        let instrument = &item.instrument;
        // With symbols linked the charts here move to the row's market, whether or not one of
        // them shows it already.
        let linked = self.linked_target(instrument.source);
        if linked.is_none()
            && let Some(existing) = self.charts.iter().position(|chart| {
                InstrumentId::new(chart.source, &chart.symbol).is_same_market(instrument)
            })
        {
            let chart_id = self.charts[existing].id;
            self.charts[existing].apply_watchlist_metadata(item);
            self.focus_chart(chart_id);
            // The focused market is the tab's leader: this is a change of it like any other.
            self.announce_market(item);
            return;
        }
        // Only a market chart is given the market: a focused portfolio card keeps its own.
        let focused = self.focused_market_chart().map(|chart| chart.id);
        if let Some(target) = linked.or(focused) {
            self.replace_chart_market(target, item, None, ctx);
            self.announce_market(item);
        } else {
            self.add_chart_from_instrument(item, ctx);
        }
    }

    pub(super) fn add_chart_from_instrument(
        &mut self,
        item: &WatchlistInstrument,
        ctx: &egui::Context,
    ) {
        if let Some(card) = item.card {
            self.add_card(card);
            return;
        }
        let was_empty = self.charts.is_empty();
        let outcome = self.add_chart_for(&item.instrument, ctx);
        if let Some(chart) = self
            .charts
            .iter_mut()
            .find(|chart| chart.id == outcome.chart_id)
        {
            chart.apply_watchlist_metadata(item);
        }
        if was_empty && self.layout.active_view_id().is_some() && self.sync.symbol {
            self.follow_symbol(outcome.chart_id, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::host::paper::PaperHost;
    use crate::host::tradingview::{Providers, Start, Targets, TradingViewImport};
    use crate::model::watchlist::WatchlistInstrument;
    use crate::service::tradingview::cache::testing::Scratch;
    use crate::store::{SharedStore, Store};
    use crate::workspace::ChartWorkspace;
    use crate::workspace::test_support::empty_workspace;
    use degenview_market_core::{DataSource, InstrumentId};
    use eframe::egui;
    use std::sync::{Arc, Mutex};

    fn frame(
        ctx: &egui::Context,
        workspace: &mut ChartWorkspace,
        paper: &Arc<Mutex<PaperHost>>,
        events: Vec<egui::Event>,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            events,
            focused: true,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            workspace.ui(ui, paper);
        });
        output.textures_delta.clear();
    }

    fn delete() -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key: egui::Key::Delete,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    /// The watchlist is drawn before the import's sheet, and must still not act under it.
    #[test]
    fn delete_does_not_reach_the_watchlist_under_the_import() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        let paper_store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let paper = Arc::new(Mutex::new(PaperHost::load(paper_store)));
        let item = WatchlistInstrument::new(
            InstrumentId::new(DataSource::Binance, "BTCUSDT"),
            "BTCUSDT",
            "BTCUSDT",
        );
        let (entry, list) = (
            item.id,
            degenview_market_core::lock::lock(&workspace.watchlist).lists()[0].id,
        );
        let add = |workspace: &ChartWorkspace| {
            degenview_market_core::lock::lock(&workspace.watchlist)
                .add_to_list(list, item.clone())
                .unwrap();
        };
        let entries = |workspace: &ChartWorkspace| {
            degenview_market_core::lock::lock(&workspace.watchlist).lists()[0]
                .instruments()
                .count()
        };
        workspace.watchlist_pane.set_visible(true);
        add(&workspace);
        let select = |ctx: &egui::Context, workspace: &mut ChartWorkspace| {
            frame(ctx, workspace, &paper, Vec::new());
            workspace.watchlist_pane.sidebar.select_entry(entry);
            frame(ctx, workspace, &paper, Vec::new());
        };

        // With nothing over it, the key removes the row: the harness does reach the list.
        select(&ctx, &mut workspace);
        frame(&ctx, &mut workspace, &paper, delete());
        assert_eq!(entries(&workspace), 0);

        add(&workspace);
        select(&ctx, &mut workspace);
        let folder = Scratch::new();
        let targets = Targets {
            store: workspace.store.clone(),
            watchlist: Arc::clone(&workspace.watchlist),
            scripts: Arc::new(|| None),
        };
        let providers = Providers {
            search: Arc::new(|_, _| Ok(Vec::new())),
            candles: Arc::new(|_| None),
        };
        workspace.tradingview = Some(TradingViewImport::with_providers(
            targets,
            providers,
            Some(folder.path().to_owned()),
            Start::Choose,
            &ctx,
        ));
        for _ in 0..2 {
            frame(&ctx, &mut workspace, &paper, Vec::new());
        }
        frame(&ctx, &mut workspace, &paper, delete());
        assert_eq!(entries(&workspace), 1);
    }
}
