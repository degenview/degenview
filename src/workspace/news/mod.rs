//! This tab's news: the panel beside the charts, which follows the focused chart, the watchlist or
//! everything, and the newest story each chart marks.

#[cfg(test)]
mod tests;

use super::ChartWorkspace;
use crate::clock::now_ms;
use crate::host::news::NewsHost;
use crate::model::news::{NewsFilters, Query, Scope, Subject, feed};
use crate::service::discovery::names::stock_company;
use crate::ui::news::Mark;
use crate::ui::news::panel::{self, Action, PanelState};
use crate::ui::{self, ChartCard, NewsRequest};
use degenview_market_core::InstrumentId;
use eframe::egui;

/// What the feeds can be asked about `instrument`.
fn subject_of(instrument: &InstrumentId) -> Option<Subject> {
    let company = stock_company(instrument.source, &instrument.symbol);
    crate::model::news::subject(instrument.source, &instrument.symbol, company.as_deref())
}

/// Gives a card the story its news marker shows. A chart that marks none asks for none.
pub(super) fn feed_latest(
    host: Option<&NewsHost>,
    ctx: &egui::Context,
    card: &mut ChartCard,
    instrument: &InstrumentId,
    filters: &NewsFilters,
) {
    let query = card
        .appearance()
        .canvas
        .events
        .latest_news
        .then(|| subject_of(instrument))
        .flatten()
        .and_then(|subject| Query::about([subject]));
    let news = host
        .zip(query)
        .map(|(host, query)| host.view(ctx, &query, false));
    let story = news.as_ref().and_then(|news| {
        let listed = news
            .articles
            .iter()
            .filter(|article| !filters.hidden.contains(&article.publisher));
        feed::latest(listed, now_ms())
    });
    card.set_latest_news(story);
}

impl ChartWorkspace {
    /// The feeds every window shares.
    pub fn set_news(&mut self, host: &NewsHost) {
        if self.news.is_none() {
            self.news = Some(host.clone());
        }
    }

    pub(super) fn toggle_news_panel(&mut self) {
        self.news_panel = match self.news_panel {
            Some(_) => None,
            None => Some(PanelState::default()),
        };
    }

    /// Opens the panel where a chart's news marker asked for it, on that chart's market.
    pub(super) fn take_news_requests(&mut self) {
        let asked = self
            .charts
            .iter_mut()
            .filter_map(|chart| {
                let request = chart.chart.take_news_request()?;
                Some((chart.id, request))
            })
            .last();
        let Some((chart_id, request)) = asked else {
            return;
        };
        self.focused = Some(chart_id);
        self.news_panel = Some(match request {
            NewsRequest::Open(story) => PanelState::reading(*story),
            NewsRequest::SeeAll => PanelState::default(),
        });
        if let Ok(store) = self.store.lock() {
            let mut filters = (*store.news_filters()).clone();
            filters.scope = Scope::Symbol;
            let _ = store.set_news_filters(&filters);
        }
    }

    /// The stories the panel asks for in `scope`.
    fn news_query(&self, scope: Scope, focused: Option<&Subject>) -> Option<Query> {
        match scope {
            Scope::Symbol => Query::about(focused.cloned()),
            Scope::All => Some(Query::Everything),
            Scope::Watchlist => {
                let store = self.watchlist.lock().ok()?;
                let list = self.watchlist_pane.shown_list(store.lists())?;
                Query::about(
                    list.instruments()
                        // A portfolio card's row stands for no market.
                        .filter(|row| row.card.is_none())
                        .filter_map(|row| subject_of(&row.instrument)),
                )
            }
        }
    }

    pub(super) fn show_news_panel(&mut self, ui: &mut egui::Ui) {
        if self.news.is_none() || self.news_panel.is_none() {
            return;
        }
        let filters = self
            .store
            .lock()
            .map(|store| store.news_filters())
            .unwrap_or_default();
        let focused = self.focused_instrument();
        let subject = focused.as_ref().and_then(subject_of);
        let query = self.news_query(filters.scope, subject.as_ref());
        let mark = focused
            .as_ref()
            .filter(|_| filters.scope == Scope::Symbol && subject.is_some())
            .map(|instrument| Mark {
                source: instrument.source,
                symbol: instrument.symbol.clone(),
            });
        let (Some(host), Some(state)) = (&self.news, &mut self.news_panel) else {
            return;
        };
        let action = egui::Panel::right(egui::Id::unique(("news", self.id)))
            .resizable(true)
            .default_size(340.0)
            .min_size(300.0)
            .max_size(560.0)
            .frame(
                egui::Frame::new()
                    .fill(ui::theme::chrome())
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ui, |ui| {
                let news = query
                    .as_ref()
                    .map(|query| host.view(ui.ctx(), query, true))
                    .unwrap_or_default();
                let input = panel::Input {
                    query: query.as_ref(),
                    news: &news,
                    filters: &filters,
                    symbol: subject.as_ref().map(Subject::label),
                    mark: mark.as_ref(),
                    now_ms: now_ms(),
                    tab: self.id,
                };
                panel::show(ui, state, &input)
            })
            .inner;
        match action {
            Some(Action::Close) => self.news_panel = None,
            Some(Action::SetFilters(filters)) => {
                if let Ok(store) = self.store.lock() {
                    let _ = store.set_news_filters(&filters);
                }
            }
            Some(Action::Older) => {
                if let Some(query) = &query {
                    host.older(ui.ctx(), query);
                }
            }
            None => {}
        }
    }
}
