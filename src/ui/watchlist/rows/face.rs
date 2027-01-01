//! What a symbol row says, worked out from the market, its quote and the list's display settings
//! before anything is laid out: the words and what colour they mean, never where they go.

use crate::i18n::tr;
use crate::model::PriceFormat;
use crate::model::watchlist::quote::{
    self, Direction, ExtendedText, Freshness, WatchlistQuote, extended_percent,
};
use crate::model::watchlist::{WatchlistColumn, WatchlistDisplaySettings, WatchlistInstrument};
use crate::ui::watchlist::names::{data_delay, subtitle, title, written_id};
use degenview_market_core::market::quote::{ExtendedQuote, ExtendedSession};
use std::borrow::Cow;
use std::time::Duration;

/// What a figure's colour says, whatever the theme makes of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Ink {
    Text,
    Weak,
    /// Up or down; a figure that did not move is weak.
    Move(Direction),
    Warning,
}

#[derive(Debug, PartialEq)]
pub(super) struct Figure {
    pub text: String,
    pub ink: Ink,
}

impl Figure {
    fn new(text: impl Into<String>, ink: Ink) -> Self {
        Self {
            text: text.into(),
            ink,
        }
    }
}

/// What a row has in one of the value columns.
#[derive(Debug, PartialEq)]
pub(super) enum Cell {
    Empty,
    Figure(Figure),
    /// The Last column of a two-line row, with the change under the price.
    PriceAndChange {
        price: Figure,
        change: Figure,
    },
}

pub(super) struct RowFace<'a> {
    item: &'a WatchlistInstrument,
    display: &'a WatchlistDisplaySettings,
    /// None for a portfolio card: it has no price, so it shows dashes, not the "no quote" warning.
    quote: Option<&'a WatchlistQuote>,
    format: PriceFormat,
    delay: Option<Duration>,
    /// The price is not current, so the whole row is drawn faint.
    pub outdated: bool,
}

impl<'a> RowFace<'a> {
    pub(super) fn new(
        item: &'a WatchlistInstrument,
        display: &'a WatchlistDisplaySettings,
        quote: Option<&'a WatchlistQuote>,
    ) -> Self {
        Self {
            item,
            display,
            quote: quote.filter(|_| item.card.is_none()),
            format: PriceFormat::quoted(item.instrument.source, &item.instrument.symbol),
            delay: data_delay(item),
            outdated: quote
                .is_some_and(|quote| quote.last.is_some() && !quote.freshness.is_current()),
        }
    }

    pub(super) fn title(&self) -> Cow<'a, str> {
        title(self.item, self.display.symbol_display)
    }

    /// The line under the name, in a list of two-line rows.
    pub(super) fn subtitle(&self) -> Option<String> {
        self.display
            .shows_description
            .then(|| subtitle(self.item, self.display.symbol_display))
    }

    /// Whether the market's prices are late, which a badge by its name marks.
    pub(super) fn is_late(&self) -> bool {
        self.delay.is_some()
    }

    /// The session of an extended-hours price that stands beside this one.
    pub(super) fn session(&self) -> Option<ExtendedSession> {
        Some(self.quote?.extended?.session)
    }

    pub(super) fn has_chart(&self) -> bool {
        self.item.card.is_none()
    }

    pub(super) fn cell(&self, column: WatchlistColumn) -> Cell {
        let (quote, format) = (self.quote, self.format);
        let instrument = &self.item.instrument;
        let source = Some(instrument.source);
        let moved = Ink::Move(quote::direction(quote));
        Cell::Figure(match column {
            WatchlistColumn::Last if self.missing_price_note().is_some() => {
                Figure::new("⚠", Ink::Warning)
            }
            WatchlistColumn::Last => {
                let price = Figure::new(quote::last_text(quote, source, format), Ink::Text);
                if self.shows_change_under_price() {
                    let change = Figure::new(quote::change_text(quote, source, format), moved);
                    return Cell::PriceAndChange { price, change };
                }
                price
            }
            WatchlistColumn::Change => {
                Figure::new(quote::change_text(quote, source, format), moved)
            }
            WatchlistColumn::ChangePercent => {
                Figure::new(quote::percent_text(quote, source), moved)
            }
            WatchlistColumn::Volume => {
                let currency = instrument.source.price_currency(&instrument.symbol);
                Figure::new(quote::volume_text(quote, &currency), Ink::Weak)
            }
            WatchlistColumn::ExtendedHours => match extended_percent(quote) {
                Some((percent, direction)) => Figure::new(percent, Ink::Move(direction)),
                None => return Cell::Empty,
            },
            WatchlistColumn::Exchange => {
                Figure::new(instrument.source.name_beside(&instrument.symbol), Ink::Weak)
            }
            WatchlistColumn::Status => {
                let freshness = quote.map_or(Freshness::Unavailable, |quote| quote.freshness);
                Figure::new(freshness.label_for(self.delay), Ink::Weak)
            }
        })
    }

    /// Two-line rows carry the change under the price, unless it has a column of its own.
    fn shows_change_under_price(&self) -> bool {
        self.display.shows_description && !self.shows(WatchlistColumn::Change)
    }

    fn shows(&self, column: WatchlistColumn) -> bool {
        self.display.columns.contains(&column)
    }

    /// Why there is no price, where the provider said.
    fn missing_price_note(&self) -> Option<&'a str> {
        self.quote
            .filter(|quote| quote.last.is_none())?
            .note
            .as_deref()
    }

    pub(super) fn extended_line(&self) -> Option<ExtendedLine> {
        let extended = extended_below(self.item, self.display, self.quote)?;
        Some(ExtendedLine {
            quoted: quote::extended_text(&extended, Some(self.item.instrument.source), self.format),
            session: extended.session,
            // A figure with a column of its own is not said twice.
            shows_percent: !self.shows(WatchlistColumn::ExtendedHours),
            // Without the change columns, the percent follows the price.
            percent_by_price: !self.shows(WatchlistColumn::Change)
                && !self.shows(WatchlistColumn::ChangePercent),
        })
    }

    /// What the row says under the pointer: where its price would be there is only a mark, so why
    /// it is missing, else what it is.
    pub(super) fn hover_text(&self) -> String {
        match self.missing_price_note() {
            Some(note) if self.shows(WatchlistColumn::Last) => note.to_owned(),
            _ => hover_text(self.item, self.quote),
        }
    }
}

/// The extended-hours price a row writes on a line of its own under the last price. Only a
/// two-line row with the Last column has the place for it; the others keep to the dot.
pub(super) fn extended_below(
    item: &WatchlistInstrument,
    display: &WatchlistDisplaySettings,
    quote: Option<&WatchlistQuote>,
) -> Option<ExtendedQuote> {
    let room = display.shows_description
        && display.columns.contains(&WatchlistColumn::Last)
        && item.card.is_none();
    quote.filter(|_| room)?.extended
}

/// An extended-hours price as one more line of the columns: the price under Last, its move under
/// the change columns.
pub(super) struct ExtendedLine {
    quoted: ExtendedText,
    pub session: ExtendedSession,
    shows_percent: bool,
    percent_by_price: bool,
}

impl ExtendedLine {
    /// What stands under `column`, left to right.
    pub(super) fn under(&self, column: WatchlistColumn) -> [Option<(&str, Ink)>; 2] {
        let quoted = &self.quoted;
        let moved = Ink::Move(quoted.direction);
        let percent = self
            .shows_percent
            .then_some((quoted.percent.as_str(), moved));
        match column {
            WatchlistColumn::Last => [
                Some((quoted.price.as_str(), Ink::Text)),
                percent.filter(|_| self.percent_by_price),
            ],
            WatchlistColumn::Change => [Some((quoted.change.as_str(), moved)), None],
            WatchlistColumn::ChangePercent => [percent, None],
            _ => [None, None],
        }
    }
}

/// What a market says under the pointer: its names, a late feed, an extended-hours price and
/// what its change is measured from.
pub(in crate::ui::watchlist) fn hover_text(
    item: &WatchlistInstrument,
    quote: Option<&WatchlistQuote>,
) -> String {
    let mut text = format!("{}\n{}", item.shown_name(), written_id(item));
    if let Some(delay) = data_delay(item) {
        text.push('\n');
        text.push_str(&crate::model::labels::data_delay(delay));
    }
    // Providers disagree on what a change is measured against, so say which.
    if let Some(extended) = quote.and_then(|quote| quote.extended) {
        let (_, percent) = extended.change();
        let format = PriceFormat::quoted(item.instrument.source, &item.instrument.symbol);
        let price = format.format(extended.price);
        let percent = format!("{percent:+.2}%");
        text.push('\n');
        text.push_str(&match extended.session {
            ExtendedSession::Pre => tr!(
                "Pre-market {price} ({percent})",
                price = price,
                percent = percent
            ),
            ExtendedSession::Post => tr!(
                "Post-market {price} ({percent})",
                price = price,
                percent = percent
            ),
            ExtendedSession::Overnight => tr!(
                "Overnight {price} ({percent})",
                price = price,
                percent = percent
            ),
        });
    }
    if let Some(basis) = quote.and_then(|quote| quote.change_basis) {
        text.push('\n');
        text.push_str(basis.label());
    }
    text
}
