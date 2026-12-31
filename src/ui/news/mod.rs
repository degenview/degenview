//! News: the docked panel with its list and story view, and the popover of a chart's news marker.
//! All of it reads what it is handed and returns what it was asked to change.

pub mod panel;
pub mod popover;
mod story;

use crate::i18n::tr;
use crate::ui::kit::{self, time_text};
use degenview_market_core::DataSource;
use degenview_market_core::news::{Article, NewsFeed};
use eframe::egui::{Rect, Ui, pos2, vec2};

/// The side of a row's logo, and how far the next of a stack is set from it.
const LOGO: f32 = 18.0;
const LOGO_STEP: f32 = 12.0;
/// The most logos a row stacks.
const STACKED: usize = 3;

/// The market a list is about, when it is about one: what a story that names no ticker is
/// pictured by.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub source: DataSource,
    pub symbol: String,
}

/// "5 min. ago · Benzinga". A publisher's clock that runs ahead of this one has published
/// just now, not in the future.
fn byline(article: &Article, now_ms: i64) -> String {
    tr!(
        "{time} · {publisher}",
        time = time_text::relative_time(now_ms, article.published_ms.min(now_ms)),
        publisher = article.publisher
    )
}

/// The markets a story is pictured by: those it names, else the one the list is about.
fn pictured<'a>(article: &'a Article, mark: Option<&'a Mark>) -> Vec<(DataSource, &'a str)> {
    let source = match article.feed {
        NewsFeed::Alpaca => Some(DataSource::Alpaca),
        NewsFeed::Yahoo => Some(DataSource::Yahoo),
        NewsFeed::Cointelegraph | NewsFeed::TheBlock | NewsFeed::Decrypt => None,
    };
    let named: Vec<_> = source
        .into_iter()
        .flat_map(|source| {
            article
                .tickers
                .iter()
                .take(STACKED)
                .map(move |ticker| (source, ticker.as_str()))
        })
        .collect();
    if named.is_empty() {
        mark.map(|mark| (mark.source, mark.symbol.as_str()))
            .into_iter()
            .collect()
    } else {
        named
    }
}

/// The stacked logos of a story at the start of a line; a publisher's initials where no market
/// pictures it.
fn logos(ui: &mut Ui, article: &Article, mark: Option<&Mark>) {
    let pictured = pictured(article, mark);
    let more = pictured.len().saturating_sub(1) as f32;
    let (rect, _) = ui.allocate_exact_size(
        vec2(LOGO + more * LOGO_STEP, LOGO),
        eframe::egui::Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    if pictured.is_empty() {
        kit::monogram_with(ui, rect, &article.publisher, 0.4, Some(kit::BOLD));
        return;
    }
    // The first on top.
    for (index, (source, symbol)) in pictured.iter().enumerate().rev() {
        let at = Rect::from_min_size(
            pos2(rect.left() + index as f32 * LOGO_STEP, rect.top()),
            vec2(LOGO, LOGO),
        );
        kit::chart_icon(ui, at, symbol, *source, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn article(feed: NewsFeed, tickers: &[&str]) -> Article {
        Article {
            id: "a".to_owned(),
            feed,
            publisher: "p".to_owned(),
            headline: "h".to_owned(),
            body: String::new(),
            url: None,
            published_ms: 0,
            tickers: tickers.iter().map(|t| (*t).to_owned()).collect(),
        }
    }

    #[test]
    fn a_story_is_pictured_by_what_it_names_else_by_the_list_s_market() {
        let mark = Mark {
            source: DataSource::Binance,
            symbol: "BTCUSDT".to_owned(),
        };
        let named = article(NewsFeed::Alpaca, &["A", "B", "C", "D"]);
        assert_eq!(
            pictured(&named, Some(&mark)),
            [
                (DataSource::Alpaca, "A"),
                (DataSource::Alpaca, "B"),
                (DataSource::Alpaca, "C"),
            ]
        );
        let unnamed = article(NewsFeed::Decrypt, &[]);
        assert_eq!(
            pictured(&unnamed, Some(&mark)),
            [(DataSource::Binance, "BTCUSDT")]
        );
        assert_eq!(pictured(&unnamed, None), []);
    }

    #[test]
    fn a_story_dated_ahead_of_this_clock_was_published_just_now() {
        let mut ahead = article(NewsFeed::Decrypt, &[]);
        ahead.published_ms = 90_000;
        assert_eq!(byline(&ahead, 0), "now · p");
    }
}
