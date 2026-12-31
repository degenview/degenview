//! The news panel: a header, whose news it is, and the stories newest first, as TradingView's news
//! panel lists them. A story opens in the panel.

#[cfg(test)]
mod tests;

use super::{Mark, byline, logos, story};
use crate::host::news::News;
use crate::i18n::{tr, tr_c};
use crate::model::news::{NewsFilters, Query, Scope};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, MenuRow, Segment};
use crate::ui::theme;
use degenview_market_core::news::Article;
use eframe::egui::{self, Align, Id, Layout, Sense, Ui, Vec2, vec2};
use std::collections::{BTreeSet, HashMap};

const TOOLBAR_HEIGHT: f32 = 44.0;
const SCOPE_HEIGHT: f32 = 36.0;
const MARGIN: f32 = 16.0;
const BUTTON: f32 = 26.0;
/// The room after a toolbar's last button.
const END: f32 = 12.0;
/// The narrowest the panel gets in any language.
const MIN_WIDTH: f32 = 300.0;
/// The lines a headline gets in the list.
const HEADLINE_ROWS: usize = 3;
/// A story that has just come is lit twice.
const FLASH_SECS: f64 = 0.7;
const FLASHES: f64 = 2.0;

/// What the panel keeps between frames; not saved.
#[derive(Default)]
pub struct PanelState {
    /// The story being read, kept whole: a refreshed list may hold another copy of it.
    pub story: Option<Article>,
    /// The newest publication time of the list on show when it was first complete.
    newest: Option<(Query, i64)>,
    /// The stories that came after that, with when each was first listed.
    arrived: HashMap<String, f64>,
    /// How many stories were listed when older ones were last asked for.
    asked_older_at: usize,
    /// How tall each row drawn so far came out, at `heights_at` wide: a row out of sight takes
    /// that room without being laid out, and a list of hundreds costs what is on show.
    heights: HashMap<String, f32>,
    heights_at: f32,
}

impl PanelState {
    /// The panel, open at `story`.
    pub fn reading(story: Article) -> Self {
        Self {
            story: Some(story),
            ..Self::default()
        }
    }

    /// Whether to ask for older stories, with `listed` of them loaded and `at_end` saying their
    /// end is in sight: once for a list of a length, so a page that adds nothing listed ends the
    /// asking until the end is left and come back to. A page that failed is asked for again.
    pub(in crate::ui::news) fn wants_older(
        &mut self,
        news: &News,
        listed: usize,
        at_end: bool,
    ) -> bool {
        if !at_end {
            self.asked_older_at = 0;
            return false;
        }
        // A list that got shorter started over, or lost the rows of a hidden provider.
        if listed < self.asked_older_at {
            self.asked_older_at = 0;
        }
        let wanted =
            news.more && !news.loading_more && (listed > self.asked_older_at || news.older_failed);
        if wanted {
            self.asked_older_at = listed;
        }
        wanted
    }

    /// Notes which of the listed stories came while they were on show.
    fn note_arrivals(&mut self, query: &Query, news: &News, time: f64) {
        if self.newest.as_ref().is_some_and(|(of, _)| of != query) {
            self.newest = None;
            self.arrived.clear();
            self.heights.clear();
            self.asked_older_at = 0;
        }
        // While a feed has not answered, what it brings is not new.
        if news.loading {
            return;
        }
        let latest = news.articles.first().map_or(0, |a| a.published_ms);
        let Some((_, newest)) = &mut self.newest else {
            self.newest = Some((query.clone(), latest));
            return;
        };
        for article in news.articles.iter() {
            if article.published_ms <= *newest {
                break;
            }
            self.arrived.entry(article.id.clone()).or_insert(time);
        }
        *newest = latest.max(*newest);
    }

    /// How strongly the row of `id` is lit at `time`, from 0 to 1.
    fn flash(&self, id: &str, time: f64) -> Option<f32> {
        let elapsed = time - self.arrived.get(id)?;
        (elapsed < FLASH_SECS * FLASHES).then(|| {
            let turn = std::f64::consts::PI * elapsed / FLASH_SECS;
            turn.sin().powi(2) as f32
        })
    }
}

/// What the panel lists.
pub struct Input<'a> {
    /// What the stories were asked for; `None` when the scope has nothing to ask about.
    pub query: Option<&'a Query>,
    pub news: &'a News,
    pub filters: &'a NewsFilters,
    /// The symbol whose news [`Scope::Symbol`] shows.
    pub symbol: Option<&'a str>,
    /// The market a list about one market is pictured by.
    pub mark: Option<&'a Mark>,
    pub now_ms: i64,
    /// The tab the panel is in: popovers of two windows must not share an id.
    pub tab: u64,
}

/// What the panel asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Close,
    SetFilters(NewsFilters),
    /// The next page of older stories.
    Older,
}

pub fn show(ui: &mut Ui, state: &mut PanelState, input: &Input) -> Option<Action> {
    let mut action = None;
    // The content fills the panel however short it is.
    ui.set_min_height(ui.available_height());
    let listed: Vec<&Article> = input
        .news
        .articles
        .iter()
        .filter(|article| !input.filters.hidden.contains(&article.publisher))
        .collect();
    if state.story.is_some() {
        story::show(ui, state, &listed, input, &mut action);
        return action;
    }
    header(ui, input, &mut action);
    kit::panel_divider(ui);
    scope_bar(ui, input, &mut action);
    kit::panel_divider(ui);
    let Some(query) = input.query else {
        let text = if input.filters.scope == Scope::Watchlist {
            tr!("No news for the markets of this watchlist.")
        } else {
            tr!("No news for this market.")
        };
        note(ui, text);
        return action;
    };
    let time = ui.input(|i| i.time);
    state.note_arrivals(query, input.news, time);
    if listed.is_empty() {
        empty(ui, input, &mut action);
    } else {
        list(ui, state, &listed, input, time);
    }
    // The list notes whether its end came into view.
    if let Some(at_end) = ui.ctx().data(|d| d.get_temp::<bool>(end_id(input.tab)))
        && state.wants_older(input.news, listed.len(), at_end)
    {
        action = action.or(Some(Action::Older));
    }
    action
}

fn end_id(tab: u64) -> Id {
    Id::unique(("news-end", tab))
}

/// The narrowest the panel may be: its scope control and the providers button side by side, in
/// the language on show.
pub fn min_width(ui: &Ui) -> f32 {
    let options = scopes().map(|(scope, label)| Segment::new(scope, label));
    let toolbar = MARGIN + kit::segments_width(ui, &options) + 8.0 + BUTTON + END;
    toolbar.ceil().max(MIN_WIDTH)
}

fn scopes() -> [(Scope, &'static str); 3] {
    [
        (Scope::Symbol, tr!("Symbol")),
        (Scope::Watchlist, tr!("Watchlist")),
        (Scope::All, tr_c!("news scope", "All")),
    ]
}

fn header(ui: &mut Ui, input: &Input, action: &mut Option<Action>) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(width, TOOLBAR_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            // The button first: a long symbol is cut short of it.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(END);
                let close = icons::button(
                    ui,
                    Icon::Xmark,
                    BUTTON,
                    theme::text_secondary(),
                    tr!("Close news"),
                );
                if close.clicked() {
                    *action = Some(Action::Close);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add_space(MARGIN);
                    let symbol = input
                        .symbol
                        .filter(|_| input.filters.scope == Scope::Symbol);
                    if let (Some(mark), Some(_)) = (input.mark, symbol) {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        kit::chart_icon(ui, rect, &mark.symbol, mark.source, false);
                    }
                    let title = match symbol {
                        Some(symbol) => tr!("{symbol} • News", symbol = symbol),
                        None => tr!("News").to_owned(),
                    };
                    let title = kit::text(
                        title,
                        kit::size::HEADLINE,
                        kit::SEMIBOLD,
                        theme::text_primary(),
                    );
                    ui.add(egui::Label::new(title).truncate());
                });
            });
        },
    );
}

/// Whose news is listed, and the publishers it may come from.
fn scope_bar(ui: &mut Ui, input: &Input, action: &mut Option<Action>) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(width, SCOPE_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(MARGIN);
            let options = scopes();
            let mut scope = input.filters.scope;
            kit::segmented(
                ui,
                Id::unique(("news-scope", input.tab)),
                &options,
                &mut scope,
            );
            if scope != input.filters.scope {
                let mut filters = input.filters.clone();
                filters.scope = scope;
                *action = Some(Action::SetFilters(filters));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(END);
                publisher_button(ui, input, action);
            });
        },
    );
}

fn publisher_button(ui: &mut Ui, input: &Input, action: &mut Option<Action>) {
    let hidden = &input.filters.hidden;
    let color = if hidden.is_empty() {
        theme::text_secondary()
    } else {
        theme::text_primary()
    };
    let button = icons::button(ui, Icon::Filter, BUTTON, color, tr!("Providers"));
    if !hidden.is_empty() {
        let dot = button.rect.right_top() + vec2(-5.0, 5.0);
        ui.painter().circle_filled(dot, 2.5, theme::text_primary());
    }
    // The hidden stay listed, to be brought back.
    let publishers: BTreeSet<&str> = input
        .news
        .articles
        .iter()
        .map(|article| article.publisher.as_str())
        .chain(hidden.iter().map(String::as_str))
        .collect();
    let all = tr!("All providers");
    let mut labels = vec![all];
    labels.extend(publishers.iter().copied());
    let width = kit::menu_width_for(ui, &labels, 0.0);
    let mut wanted = None;
    // Open until a click outside: a filter is rarely the only one wanted.
    let popup = kit::menu_popup(&button)
        .align(egui::RectAlign::BOTTOM_END)
        .gap(4.0)
        .width(width);
    kit::show_popup(&button, popup, |ui| {
        ui.set_width(width - kit::MENU_FRAME_MARGIN);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let row = MenuRow {
            checked: hidden.is_empty(),
            ..MenuRow::new(all)
        };
        if kit::menu_row(ui, row).clicked() {
            let mut filters = input.filters.clone();
            filters.hidden.clear();
            wanted = Some(filters);
        }
        kit::menu_separator(ui);
        egui::ScrollArea::vertical()
            .max_height(kit::MENU_MAX_HEIGHT)
            .show(ui, |ui| {
                for publisher in &publishers {
                    let row = MenuRow {
                        checked: !hidden.contains(*publisher),
                        ..MenuRow::new(publisher)
                    };
                    if kit::menu_row(ui, row).clicked() {
                        let mut filters = input.filters.clone();
                        if !filters.hidden.remove(*publisher) {
                            filters.hidden.insert((*publisher).to_owned());
                        }
                        wanted = Some(filters);
                    }
                }
            });
    });
    if let Some(filters) = wanted {
        *action = Some(Action::SetFilters(filters));
    }
}

fn list(ui: &mut Ui, state: &mut PanelState, listed: &[&Article], input: &Input, time: f64) {
    egui::ScrollArea::vertical()
        .id_salt(("news", input.tab, input.query))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let width = ui.available_width();
            if state.heights_at != width {
                state.heights.clear();
                state.heights_at = width;
            }
            for article in listed {
                let top = ui.cursor().top();
                if let Some(height) = state.heights.get(&article.id).copied() {
                    let room = egui::Rect::from_min_size(ui.cursor().min, vec2(width, height));
                    if !ui.is_rect_visible(room) {
                        ui.allocate_space(vec2(width, height));
                        continue;
                    }
                }
                let flash = state.flash(&article.id, time);
                if row(ui, article, input, flash) {
                    state.story = Some((*article).clone());
                }
                if flash.is_some() {
                    ui.ctx().request_repaint();
                }
                kit::divider(ui);
                state
                    .heights
                    .insert(article.id.clone(), ui.cursor().top() - top);
            }
            if input.news.loading_more {
                note(ui, tr!("Loading older stories…"));
            }
            let (end, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            let visible = ui.is_rect_visible(end);
            ui.ctx()
                .data_mut(|d| d.insert_temp(end_id(input.tab), visible));
        });
}

/// One story: its markets, when and by whom, and the headline. Returns whether it was clicked.
fn row(ui: &mut Ui, article: &Article, input: &Input, flash: Option<f32>) -> bool {
    // Painted behind the row once its height is known.
    let behind = ui.painter().add(egui::Shape::Noop);
    let drawn = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(MARGIN as i8, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                logos(ui, article, input.mark);
                ui.add(
                    egui::Label::new(kit::text(
                        byline(article, input.now_ms),
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ))
                    .truncate(),
                );
            });
            ui.add_space(6.0);
            let headline = kit::galley_rows(
                ui,
                &article.headline,
                kit::size::BODY,
                kit::MEDIUM,
                theme::text_primary(),
                ui.available_width(),
                HEADLINE_ROWS,
            );
            let (rect, _) = ui.allocate_exact_size(headline.size(), Sense::hover());
            ui.painter()
                .galley(rect.min, headline, theme::text_primary());
        });
    let response = ui.interact(
        drawn.response.rect,
        Id::unique(("news-row", input.tab, &article.id)),
        Sense::click(),
    );
    let response = crate::ui::accessibility::label(response, article.headline.as_str())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if let Some(flash) = flash {
        theme::ink((flash * 40.0).round() as u8)
    } else if response.hovered() {
        theme::quaternary(0.35)
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().set(
        behind,
        egui::Shape::rect_filled(drawn.response.rect, 0.0, fill),
    );
    response.clicked()
}

/// A line of secondary text where rows would be.
fn note(ui: &mut Ui, text: &str) {
    egui::Frame::new()
        .inner_margin(egui::Margin::same(MARGIN as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(kit::text(
                    text,
                    kit::size::CALLOUT,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
        });
}

/// What stands where the rows would: loading, a failure, or nothing to list.
fn empty(ui: &mut Ui, input: &Input, action: &mut Option<Action>) {
    if input.news.articles.is_empty() && input.news.loading {
        let area = ui.available_rect_before_wrap();
        kit::loading::message(ui, area, tr!("Loading news…"));
    } else if input.news.failed {
        note(ui, tr!("News could not be loaded."));
    } else if input.news.articles.is_empty() {
        note(ui, tr!("No stories yet."));
    } else {
        note(ui, tr!("No stories from the chosen providers."));
        // With no rows there is no end to scroll to, and older pages may hold other providers.
        if input.news.loading_more {
            note(ui, tr!("Loading older stories…"));
        } else if input.news.more {
            ui.horizontal(|ui| {
                ui.add_space(MARGIN);
                if kit::link(ui, tr!("Load more")).clicked() {
                    *action = Some(Action::Older);
                }
            });
        }
    }
}
