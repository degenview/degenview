//! The Screener tab: a script from the indicator catalog run over a watchlist, one row per market,
//! filtered and sorted on the values it left on the last bar. The work is the host's
//! ([`crate::host::screener`]); this draws it. See `docs/pine-screener.md`.

mod bar;
mod filters;
mod picker;
mod states;
mod strip;
mod table;

use crate::host::screener::ScreenerHost;
use crate::i18n::tr;
use crate::model::watchlist::WatchlistInstrument;
use crate::service::notify::Notify;
use crate::service::work_queue::Pending;
use crate::store::SharedStore;
use crate::store::indicator_picker::PickerPlace;
use crate::store::watchlist::WatchlistStore;
use crate::ui::indicator_picker::IndicatorPicker;
use crate::ui::kit::{self, grid};
use crate::ui::theme;
use eframe::egui;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What the tab asks of the app.
#[derive(Clone, Debug, PartialEq)]
pub enum ScreenerAction {
    /// A market's chart in a tab of its own.
    OpenMarket(WatchlistInstrument),
}

/// A line the strip shows for a few seconds after something was done.
struct Notice {
    text: String,
    until: f64,
}

pub struct ScreenerTab {
    id: u64,
    host: ScreenerHost,
    picker: IndicatorPicker,
    /// The row highlighted, by its index in the host's rows.
    selected: Option<usize>,
    navigation: grid::Navigation,
    /// The filter whose editor is open, and the numbers being typed in it.
    editing: Option<filters::Editing>,
    notice: Option<Notice>,
    /// A CSV being saved: the file dialog waits on a worker.
    exporting: Option<Pending<Result<Option<PathBuf>, String>>>,
}

impl ScreenerTab {
    pub fn new(id: u64, store: SharedStore, watchlist: Arc<Mutex<WatchlistStore>>) -> Self {
        Self {
            id,
            picker: IndicatorPicker::new(
                store.clone(),
                PickerPlace::Screener,
                egui::Id::unique(("screener_picker", id)),
            ),
            host: ScreenerHost::new(store, watchlist),
            selected: None,
            navigation: grid::Navigation::default(),
            editing: None,
            notice: None,
            exporting: None,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn title(&self) -> &'static str {
        tr!("Screener")
    }

    fn say(&mut self, ctx: &egui::Context, text: String) {
        let now = ctx.input(|input| input.time);
        self.notice = Some(Notice {
            text,
            until: now + 6.0,
        });
        ctx.request_repaint_after(std::time::Duration::from_secs(6));
    }

    fn poll_export(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.exporting else {
            return;
        };
        match job.poll_or(|| Err(tr!("The file could not be saved.").to_owned())) {
            Some(Ok(Some(_))) => self.say(ctx, tr!("Saved the results.").to_owned()),
            Some(Ok(None)) => {}
            Some(Err(message)) => self.say(ctx, message),
            None => return,
        }
        self.exporting = None;
    }

    /// The current notice, until it has been up long enough.
    fn notice(&self, ctx: &egui::Context) -> Option<&str> {
        let notice = self.notice.as_ref()?;
        (ctx.input(|input| input.time) < notice.until).then_some(notice.text.as_str())
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) -> Vec<ScreenerAction> {
        let ctx = ui.ctx().clone();
        self.host.tick(&Notify::from(&ctx));
        self.poll_export(&ctx);
        let mut actions = Vec::new();

        egui::Panel::top(egui::Id::unique(("screener-bar", self.id)))
            .exact_size(kit::bar::HEIGHT)
            .frame(egui::Frame::new().fill(theme::chrome()))
            .show(ui, |ui| self.show_bar(ui));
        egui::Panel::top(egui::Id::unique(("screener-strip", self.id)))
            .exact_size(strip::HEIGHT)
            .frame(egui::Frame::new().fill(theme::chrome()))
            .show(ui, |ui| self.show_strip(ui));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ui, |ui| self.show_body(ui, &mut actions));

        self.show_picker(&ctx);
        self.show_filter_editor(&ctx);
        actions
    }
}
