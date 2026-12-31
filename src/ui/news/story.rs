//! One story read in the panel: who published it and when, the headline, the markets it names, what
//! the feed gave of its text and a link to the publisher for the rest.

use super::panel::{Action, Input, PanelState};
use super::{byline, pictured};
use crate::i18n::{tr, tr_n};
use crate::model::timezone::effective_offset_secs;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, time_text};
use crate::ui::theme;
use degenview_market_core::news::Article;
use eframe::egui::{self, Align, Layout, Sense, Ui, Vec2, vec2};

const TOOLBAR_HEIGHT: f32 = 44.0;
const MARGIN: f32 = 16.0;
const BUTTON: f32 = 26.0;
/// The words a minute a reading time is counted by.
const WORDS_A_MINUTE: usize = 200;

/// Draws the story open in `state`, whose neighbours are those of `listed`.
pub(super) fn show(
    ui: &mut Ui,
    state: &mut PanelState,
    listed: &[&Article],
    input: &Input,
    action: &mut Option<Action>,
) {
    let Some(article) = state.story.clone() else {
        return;
    };
    let (previous, next) = neighbours(listed, &article);
    // Reading on past the oldest story loaded asks for the ones before it.
    if next.is_none() && state.wants_older(input.news, listed.len(), true) {
        *action = Some(Action::Older);
    }
    let mut goto = None;
    let mut back = false;
    toolbar(
        ui,
        &article,
        |ui| {
            if icons::button(
                ui,
                Icon::Xmark,
                BUTTON,
                theme::text_secondary(),
                tr!("Close news"),
            )
            .clicked()
            {
                *action = Some(Action::Close);
            }
            if let Some(url) = &article.url
                && icons::button(
                    ui,
                    Icon::Link,
                    BUTTON,
                    theme::text_secondary(),
                    tr!("Copy link"),
                )
                .clicked()
            {
                ui.ctx().copy_text(url.clone());
            }
            for (icon, to, label) in [
                (Icon::ChevronDown, next, tr!("Next story")),
                (Icon::ChevronUp, previous, tr!("Previous story")),
            ] {
                ui.add_enabled_ui(to.is_some(), |ui| {
                    if icons::button(ui, icon, BUTTON, theme::text_secondary(), label).clicked() {
                        goto = to.cloned();
                    }
                });
            }
        },
        &mut back,
    );
    kit::panel_divider(ui);
    egui::ScrollArea::vertical()
        .id_salt(("news-story", input.tab, &article.id))
        .auto_shrink([false, false])
        .show(ui, |ui| body(ui, &article, input));
    if back {
        state.story = None;
    } else if let Some(article) = goto {
        state.story = Some(article);
    }
}

/// The stories listed before and after `open`. One no longer listed stands where its time puts it.
fn neighbours<'a>(
    listed: &[&'a Article],
    open: &Article,
) -> (Option<&'a Article>, Option<&'a Article>) {
    let (before, after) = match listed.iter().position(|article| article.id == open.id) {
        Some(at) => (at, at + 1),
        None => {
            let at = listed.partition_point(|article| article.published_ms > open.published_ms);
            (at, at)
        }
    };
    (
        before.checked_sub(1).and_then(|i| listed.get(i).copied()),
        listed.get(after).copied(),
    )
}

fn toolbar(ui: &mut Ui, article: &Article, buttons: impl FnOnce(&mut Ui), back: &mut bool) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(width, TOOLBAR_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            // The buttons first: a publisher's long name is cut short of them.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                let spacing = ui.spacing().item_spacing.x;
                ui.spacing_mut().item_spacing.x = 2.0;
                buttons(ui);
                ui.spacing_mut().item_spacing.x = spacing;
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add_space(MARGIN - 6.0);
                    if icons::button(
                        ui,
                        Icon::ChevronLeft,
                        BUTTON,
                        theme::text_secondary(),
                        tr!("Back to the news"),
                    )
                    .clicked()
                    {
                        *back = true;
                    }
                    ui.add(
                        egui::Label::new(kit::text(
                            article.publisher.as_str(),
                            kit::size::HEADLINE,
                            kit::SEMIBOLD,
                            theme::text_primary(),
                        ))
                        .truncate(),
                    );
                });
            });
        },
    );
}

/// How long the text takes to read, in whole minutes; `None` without a text.
fn reading_minutes(body: &str) -> Option<i64> {
    let words = body.split_whitespace().count();
    (words > 0).then(|| words.div_ceil(WORDS_A_MINUTE) as i64)
}

fn body(ui: &mut Ui, article: &Article, input: &Input) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(MARGIN as i8, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(6.0, 10.0);
            let line = |ui: &mut Ui, text: String, size: f32, weight: f32, color| {
                ui.add(egui::Label::new(kit::text(text, size, weight, color)).wrap());
            };
            line(
                ui,
                article.headline.clone(),
                kit::size::TITLE2,
                kit::BOLD,
                theme::text_primary(),
            );
            let at = article.published_ms;
            let date = time_text::date_time_text(at, effective_offset_secs(at));
            let dated = match reading_minutes(&article.body) {
                Some(minutes) => tr!(
                    "{date} · {length}",
                    date = date,
                    length = tr_n!(minutes, "{count} min read", "{count} min read")
                ),
                None => date,
            };
            line(
                ui,
                dated,
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_secondary(),
            );
            markets(ui, article);
            for paragraph in article.body.split("\n\n").filter(|p| !p.is_empty()) {
                line(
                    ui,
                    paragraph.to_owned(),
                    kit::size::BODY,
                    kit::REGULAR,
                    theme::text_primary(),
                );
            }
            if let Some(url) = &article.url {
                let label = tr!(
                    "Read the full story at {publisher}",
                    publisher = article.publisher
                );
                if kit::link(ui, &label).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url.clone()));
                }
            }
            line(
                ui,
                byline(article, input.now_ms),
                kit::size::CAPTION,
                kit::REGULAR,
                theme::text_tertiary(),
            );
        });
}

/// The markets the story names, each with its logo.
fn markets(ui: &mut Ui, article: &Article) {
    let named = pictured(article, None);
    if named.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 6.0);
        for (source, ticker) in named {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                kit::chart_icon(ui, rect, ticker, source, false);
                ui.label(kit::text(
                    ticker,
                    kit::size::SUBHEADLINE,
                    kit::MEDIUM,
                    theme::text_primary(),
                ));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::news::NewsFeed;

    fn article(id: &str, published_ms: i64) -> Article {
        Article {
            id: id.to_owned(),
            feed: NewsFeed::Alpaca,
            publisher: "p".to_owned(),
            headline: id.to_owned(),
            body: String::new(),
            url: None,
            published_ms,
            tickers: Vec::new(),
        }
    }

    #[test]
    fn the_stories_either_side_are_the_listed_ones() {
        let [a, b, c] = [article("a", 30), article("b", 20), article("c", 10)];
        let listed = [&a, &b, &c];
        assert_eq!(neighbours(&listed, &b), (Some(&a), Some(&c)));
        assert_eq!(neighbours(&listed, &a), (None, Some(&b)));
        // One the list has since dropped.
        assert_eq!(neighbours(&listed, &article("x", 25)), (Some(&a), Some(&b)));
    }

    #[test]
    fn a_reading_time_is_whole_minutes_of_a_text() {
        assert_eq!(reading_minutes(""), None);
        assert_eq!(reading_minutes("one two"), Some(1));
        assert_eq!(reading_minutes(&"word ".repeat(201)), Some(2));
    }
}
