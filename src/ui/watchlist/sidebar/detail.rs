//! The detail card under the rows, laid out as TradingView's details panel starts: the market
//! and what it is, its price, whether it trades, and the day's volume against its average. A
//! stock's fundamentals follow below it.

use super::{WatchlistAction, WatchlistSidebarInput, WatchlistSidebarState};

use crate::i18n::tr;
use crate::model::PriceFormat;
use crate::model::watchlist::quote::{self, Direction, Freshness, WatchlistQuote};
use crate::model::watchlist::{EntryId, Watchlist, WatchlistFlag, WatchlistInstrument};
use crate::ui::fundamentals::summary;
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use crate::ui::watchlist::{names, rows, style};
use degenview_fundamentals::Snapshot;
use degenview_market_core::market::quote::ExtendedQuote;
use degenview_market_core::market::trend::DayVolume;
use eframe::egui::{self, Color32, Id, Pos2, Rect, Sense, Vec2};
use std::time::Duration;

const DETAIL_PAD: f32 = 12.0;
const LOGO: f32 = 28.0;
/// A line of small text under the name.
const LINE: f32 = 16.0;
const PRICE: f32 = 30.0;
/// The volume figures and their bar.
const VOLUME: f32 = 44.0;
/// The line of an extended-hours price, above its session and its age.
const EXTENDED_PRICE: f32 = 22.0;
const DETAIL_NOTE: f32 = 28.0;
/// Space between the card's bands.
const DETAIL_GAP: f32 = 10.0;

/// What the card shows besides the market itself; its bands follow from which of these there are.
struct CardFacts {
    quote: Option<WatchlistQuote>,
    /// A stock's name as its filings give it, for a row saved under its ticker only.
    company: Option<String>,
    /// A stock's industry.
    industry: Option<String>,
    volume: Option<DayVolume>,
}

impl CardFacts {
    fn of(
        item: &WatchlistInstrument,
        input: &WatchlistSidebarInput,
        snapshot: Option<&Snapshot>,
    ) -> Self {
        let filings = snapshot
            .and_then(|snapshot| snapshot.filings.data.as_ref())
            .map(|data| &data.value);
        Self {
            quote: (input.quote)(&item.instrument),
            company: filings.map(|filings| filings.name.clone()),
            industry: filings
                .and_then(|filings| filings.industry.as_ref())
                .map(|(_, name)| name.clone()),
            volume: (input.volume)(&item.instrument),
        }
    }
}

/// One of the card's bands, from the top down. What a band is as tall as and what it draws are
/// both said of it here, so the card's height is always the one its content needs.
enum Band<'a> {
    /// The market's artwork, short name and flag.
    Header,
    /// Its full name and where it trades.
    Name,
    Industry(&'a str),
    Price,
    /// Whether it trades, and how late its price is.
    Trading,
    /// When it was last priced; an empty line where nothing says.
    Updated(Option<i64>),
    Extended(ExtendedQuote),
    Volume(DayVolume),
    /// What the provider said about the quote.
    Note(&'a str),
}

impl Band<'_> {
    fn height(&self) -> f32 {
        match self {
            Self::Header => LOGO,
            Self::Name | Self::Industry(_) | Self::Trading | Self::Updated(_) => LINE,
            Self::Price => PRICE,
            Self::Extended(_) => EXTENDED_PRICE + LINE * 2.0,
            Self::Volume(_) => VOLUME,
            Self::Note(_) => DETAIL_NOTE,
        }
    }

    /// The space over the band: none for a line that goes with the one above it.
    fn gap(&self) -> f32 {
        match self {
            Self::Header | Self::Industry(_) | Self::Trading | Self::Updated(_) => 0.0,
            Self::Name | Self::Price | Self::Extended(_) | Self::Volume(_) | Self::Note(_) => {
                DETAIL_GAP
            }
        }
    }
}

fn bands(facts: &CardFacts) -> Vec<Band<'_>> {
    let quote = facts.quote.as_ref();
    let extended = quote.and_then(|quote| quote.extended);
    // Beside an extended-hours price the regular figure is the regular session's close.
    let priced_ms = match extended {
        Some(extended) => Some(extended.regular_close_ms),
        None => quote.and_then(|quote| quote.timestamp_ms),
    };
    let note = quote.and_then(|quote| quote.note.as_deref());
    [
        Some(Band::Header),
        Some(Band::Name),
        facts.industry.as_deref().map(Band::Industry),
        Some(Band::Price),
        Some(Band::Trading),
        Some(Band::Updated(priced_ms)),
        extended.map(Band::Extended),
        facts.volume.map(Band::Volume),
        note.map(Band::Note),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn height_of(bands: &[Band]) -> f32 {
    let bands = bands.iter().map(|band| band.gap() + band.height());
    DETAIL_PAD * 2.0 + bands.sum::<f32>()
}

/// How much of the fundamentals shows under a stock's card before the user drags the panel.
const SUMMARY_PEEK: f32 = 200.0;
/// What the rows keep however far the panel is dragged up, and the least the panel shows.
const MIN_BAND: f32 = 120.0;

/// The panel under the rows for the highlighted market, if there is one. A stock's has its
/// fundamentals under the card, in more than fits: it scrolls and can be dragged taller.
pub(super) fn show(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    actions: &mut Vec<WatchlistAction>,
) {
    let Some(item) = state
        .selected_entry
        .and_then(|id| list.instruments().find(|item| item.id == id))
    else {
        return;
    };
    let snapshot = (input.fundamentals)(&item.instrument);
    let facts = CardFacts::of(item, input, snapshot.as_ref());
    let bands = bands(&facts);
    let card = height_of(&bands);
    state.detail_demand = Some(item.instrument.clone());
    let stock = snapshot.is_some();
    let panel = egui::Panel::bottom(Id::unique(("watchlist-detail", list.id, stock))).frame(
        egui::Frame::new()
            .fill(theme::chrome())
            .inner_margin(egui::Margin::ZERO),
    );
    let panel = if stock {
        let most = (ui.available_height() - MIN_BAND).max(MIN_BAND);
        panel
            .resizable(true)
            .default_size((card + SUMMARY_PEEK).min(ui.available_height() * 0.6))
            .size_range(MIN_BAND..=most)
    } else {
        panel.exact_size(card).resizable(false)
    };
    panel.show(ui, |ui| {
        style::scroll_bars(ui);
        egui::ScrollArea::vertical()
            .id_salt(("watchlist-detail-scroll", &item.instrument.symbol))
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .show(ui, |ui| {
                let card = Card {
                    list: list.id,
                    item,
                    flag: input.flags.get(&item.instrument.key()).copied(),
                    facts: &facts,
                    delay: names::data_delay(item),
                };
                card.show(ui, &bands);
                if let Some(snapshot) = &snapshot {
                    let price = facts.quote.as_ref().and_then(|quote| quote.shown().last);
                    let wanted = summary::Input {
                        snapshot,
                        price: price.map(|last| (last, "USD")),
                        today: input.today,
                    };
                    let asked = summary::show(ui, &mut state.summary, &wanted);
                    actions.extend(asked.map(|asked| summary_action(asked, item)));
                }
            });
    });
}

fn summary_action(asked: summary::Asked, item: &WatchlistInstrument) -> WatchlistAction {
    match asked {
        summary::Asked::Financials(place) => WatchlistAction::OpenFinancials {
            instrument: item.instrument.clone(),
            place,
        },
        summary::Asked::SecSettings => WatchlistAction::OpenSecSettings,
    }
}

/// Paints `flag` with its name as a capsule centred on `center_y` with its right edge at `right`,
/// and returns the capsule's rect.
fn flag_pill(ui: &egui::Ui, right: f32, center_y: f32, flag: WatchlistFlag) -> Rect {
    const LEAD: f32 = 16.0;
    let ink = theme::text_secondary();
    let galley = kit::galley(ui, flag.title(), 11.0, kit::MEDIUM, ink, f32::INFINITY);
    let size = Vec2::new(galley.size().x + 16.0 + LEAD, 20.0);
    let rect = Rect::from_min_size(Pos2::new(right - size.x, center_y - size.y / 2.0), size);
    ui.painter().rect_filled(rect, size.y / 2.0, theme::ink(10));
    style::paint_swatch(
        ui.painter(),
        Rect::from_center_size(Pos2::new(rect.left() + 14.0, center_y), Vec2::splat(12.0)),
        flag,
    );
    ui.painter().galley(
        Pos2::new(rect.left() + 8.0 + LEAD, center_y - galley.size().y / 2.0),
        galley,
        ink,
    );
    rect
}

fn freshness_color(freshness: Freshness) -> Color32 {
    match freshness {
        Freshness::Live => theme::up(),
        Freshness::Stale => theme::ORANGE,
        Freshness::MarketClosed => theme::text_secondary(),
        Freshness::Unavailable | Freshness::Unsupported => theme::text_tertiary(),
    }
}

/// A zone's offset as it is written after a time: "GMT+1", "GMT−4", "GMT+5:30".
fn gmt(offset_secs: i64) -> String {
    let sign = if offset_secs < 0 { "−" } else { "+" };
    let minutes = offset_secs.abs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "GMT".to_owned(),
        (hours, 0) => format!("GMT{sign}{hours}"),
        (hours, rest) => format!("GMT{sign}{hours}:{rest:02}"),
    }
}

/// "Last update at …" in the app's time zone.
fn updated(ui: &egui::Ui, at: Pos2, width: f32, timestamp_ms: i64) {
    let offset = crate::model::timezone::effective_offset_secs(timestamp_ms);
    let time = format!(
        "{} {}",
        crate::model::paper::format::timestamp(timestamp_ms, offset),
        gmt(offset)
    );
    line(
        ui,
        at,
        width,
        &tr!("Last update at {time}", time = time),
        theme::text_tertiary(),
    );
}

/// The extended-hours price under the regular one: the price and how far it is from the
/// regular close, the session it is of, and its age.
fn extended_block(ui: &egui::Ui, at: Pos2, width: f32, extended: &ExtendedQuote) {
    let (change, percent) = extended.change();
    let move_color = if change > 0.0 {
        theme::up()
    } else if change < 0.0 {
        theme::down()
    } else {
        theme::text_secondary()
    };
    let price = kit::digits(
        ui,
        &PriceFormat::AUTO.format(extended.price),
        16.0,
        kit::SEMIBOLD,
        theme::text_primary(),
        width * 0.5,
    );
    let mut x = at.x + price.size().x + 4.0;
    let baseline = at.y + price.size().y;
    ui.painter().galley(at, price, theme::text_primary());
    x = line(
        ui,
        Pos2::new(x, baseline - 15.0),
        30.0,
        "USD",
        theme::text_secondary(),
    ) + 8.0;
    let sign = if change < 0.0 { "-" } else { "+" };
    let moved = format!(
        "{sign}{} {percent:+.2}%",
        PriceFormat::AUTO.format(change.abs())
    );
    line(
        ui,
        Pos2::new(x, baseline - 15.0),
        (at.x + width - x).max(30.0),
        &moved,
        move_color,
    );
    let y = at.y + EXTENDED_PRICE;
    let words = crate::model::labels::extended_session(extended.session);
    let icon = Icon::of_session(extended.session);
    let color = theme::extended_session(extended.session);
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            Pos2::new(at.x + 5.0, y + LINE / 2.0 - 1.0),
            Vec2::splat(10.0),
        ),
        icon,
        color,
    );
    line(ui, Pos2::new(at.x + 14.0, y), width - 14.0, words, color);
    updated(ui, Pos2::new(at.x, y + LINE), width, extended.timestamp_ms);
}

/// One line of small text at `at`, cut to `width`; returns where it ends.
fn line(ui: &egui::Ui, at: Pos2, width: f32, words: &str, colour: Color32) -> f32 {
    let galley = kit::galley(ui, words, 11.0, kit::REGULAR, colour, width);
    let end = at.x + galley.size().x;
    ui.painter().galley(at, galley, colour);
    end
}

/// The day's volume at the left, the average at the right, and a bar split between them.
fn volume_band(ui: &egui::Ui, band: Rect, volume: DayVolume) {
    let half = band.width() / 2.0 - 4.0;
    let figure = |words: &str, right: bool, y: f32, size: f32, colour: Color32| {
        let galley = kit::galley(ui, words, size, kit::MEDIUM, colour, half);
        let x = if right {
            band.right() - galley.size().x
        } else {
            band.left()
        };
        ui.painter().galley(Pos2::new(x, y), galley, colour);
    };
    let caption = theme::text_secondary();
    figure(tr!("Volume"), false, band.top(), 11.0, caption);
    figure(tr!("Avg. volume (30D)"), true, band.top(), 11.0, caption);
    let value = theme::text_primary();
    let (latest, average) = (
        quote::spaced_number(volume.latest),
        quote::spaced_number(volume.average),
    );
    figure(&latest, false, band.top() + 16.0, 13.0, value);
    figure(&average, true, band.top() + 16.0, 13.0, value);
    let bar = Rect::from_min_max(
        Pos2::new(band.left(), band.bottom() - 5.0),
        Pos2::new(band.right(), band.bottom() - 1.0),
    );
    let share = (volume.latest / (volume.latest + volume.average)) as f32;
    let split = bar.left() + bar.width() * share.clamp(0.0, 1.0);
    ui.painter().rect_filled(bar, 2.0, theme::ink(30));
    ui.painter()
        .rect_filled(bar.with_max_x(split), 2.0, theme::WIN);
}

/// The highlighted market: its name and flag, the price, the market's state and its volume. A
/// figure the provider does not give is a dash or left out.
struct Card<'a> {
    list: EntryId,
    item: &'a WatchlistInstrument,
    flag: Option<WatchlistFlag>,
    facts: &'a CardFacts,
    /// How late the market's prices are, where they are.
    delay: Option<Duration>,
}

impl Card<'_> {
    fn show(&self, ui: &mut egui::Ui, bands: &[Band]) {
        let size = Vec2::new(ui.available_width(), height_of(bands));
        let (card, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(card, 0.0, theme::chrome());
        let mut top = card.top() + DETAIL_PAD;
        for band in bands {
            top += band.gap();
            let rect = Rect::from_min_max(
                Pos2::new(card.left() + DETAIL_PAD, top),
                Pos2::new(card.right() - DETAIL_PAD, top + band.height()),
            );
            self.band(ui, band, rect);
            top += band.height();
        }
    }

    fn band(&self, ui: &egui::Ui, band: &Band, rect: Rect) {
        let (at, width) = (rect.min, rect.width());
        match band {
            Band::Header => self.header(ui, rect),
            Band::Name => {
                line(ui, at, width, &self.full_name(), theme::text_primary());
            }
            Band::Industry(industry) => {
                line(ui, at, width, industry, theme::text_secondary());
            }
            Band::Price => self.price(ui, rect),
            Band::Trading => self.trading(ui, rect),
            Band::Updated(Some(timestamp_ms)) => updated(ui, at, width, *timestamp_ms),
            Band::Updated(None) => {}
            Band::Extended(extended) => extended_block(ui, at, width, extended),
            Band::Volume(volume) => volume_band(ui, rect, *volume),
            Band::Note(note) => self.note(ui, rect, note),
        }
    }

    fn short_name(&self) -> String {
        let icon = names::icon_base_symbol(self.item);
        self.item.instrument.short_name(&icon)
    }

    /// The market's own artwork, as its row has it, its short name and its flag.
    fn header(&self, ui: &egui::Ui, band: Rect) {
        let middle = band.top() + LOGO / 2.0;
        let logo = Rect::from_center_size(
            Pos2::new(band.left() + LOGO / 2.0, middle),
            Vec2::splat(LOGO),
        );
        rows::paint_logo(ui, ui.painter(), logo, self.item, 1.0);
        let right = self.flag.map_or(band.right(), |flag| {
            flag_pill(ui, band.right(), middle, flag).left() - 8.0
        });
        let left = logo.right() + 10.0;
        let ink = theme::text_primary();
        let title = kit::galley(
            ui,
            &self.short_name(),
            14.0,
            kit::SEMIBOLD,
            ink,
            right - logo.right() - 10.0,
        );
        let top = middle - title.size().y / 2.0;
        ui.painter().galley(Pos2::new(left, top), title, ink);
    }

    /// The name where it says more than the header does, and the venue.
    fn full_name(&self) -> String {
        let instrument = &self.item.instrument;
        let venue = instrument.source.name_beside(&instrument.symbol);
        let short = self.short_name();
        let name = Some(self.item.shown_name())
            .filter(|name| *name != short)
            .or(self.facts.company.as_deref());
        match name {
            Some(name) => format!("{name} · {venue}"),
            None => venue.to_owned(),
        }
    }

    /// What it is worth: the price large, how late it is, its unit, and how it moved.
    fn price(&self, ui: &egui::Ui, band: Rect) {
        let instrument = &self.item.instrument;
        let quote = self.facts.quote.as_ref();
        let format = PriceFormat::quoted(instrument.source, &instrument.symbol);
        let price = kit::digits(
            ui,
            &quote::last_text(quote, Some(instrument.source), format),
            24.0,
            kit::SEMIBOLD,
            theme::text_primary(),
            band.width() * 0.62,
        );
        let baseline = band.top() + price.size().y;
        let mut x = band.left() + price.size().x + 4.0;
        ui.painter().galley(band.min, price, theme::text_primary());
        if let Some(delay) = self.delay {
            let badge = kit::paint_delay_badge(ui, ui.painter(), x, baseline - 10.0);
            self.hint(ui, badge, "watchlist-detail-delay")
                .on_hover_text(crate::model::labels::data_delay(delay));
            x = badge.right() + 4.0;
        }
        // Only a stock's currency is known: other venues quote in whatever the pair names.
        if instrument.source.is_stock(&instrument.symbol)
            && quote.is_some_and(|quote| quote.shown().last.is_some())
        {
            let currency = instrument.source.price_currency(&instrument.symbol);
            let at = Pos2::new(x, baseline - 17.0);
            x = line(ui, at, 30.0, &currency, theme::text_secondary()) + 8.0;
        } else {
            x += 4.0;
        }
        self.change(ui, Pos2::new(x, baseline - 19.0), band.right(), format);
    }

    /// How far the price moved, and what from under the pointer.
    fn change(&self, ui: &egui::Ui, at: Pos2, right: f32, format: PriceFormat) {
        let quote = self.facts.quote.as_ref();
        let source = Some(self.item.instrument.source);
        let direction = quote::direction(quote);
        let colour = match direction {
            Direction::Up => theme::up(),
            Direction::Down => theme::down(),
            Direction::Flat => theme::text_secondary(),
        };
        let moved = if direction == Direction::Flat {
            quote::percent_text(quote, source)
        } else {
            quote::move_figures(quote, source, format).join(" ")
        };
        let width = (right - at.x).max(30.0);
        let galley = kit::galley(ui, &moved, 12.5, kit::MEDIUM, colour, width);
        let rect = Rect::from_min_size(at, galley.size());
        ui.painter().galley(at, galley, colour);
        if let Some(basis) = quote.and_then(|quote| quote.change_basis) {
            self.hint(ui, rect, "watchlist-detail-change")
                .on_hover_text(basis.label());
        }
    }

    fn trading(&self, ui: &egui::Ui, band: Rect) {
        let freshness = self
            .facts
            .quote
            .as_ref()
            .map_or(Freshness::Unavailable, |quote| quote.freshness);
        // A late market's price is not live: the line says how late instead.
        let late = self.delay.filter(|_| freshness == Freshness::Live);
        let (colour, words) = match late {
            Some(delay) => (theme::ORANGE, crate::model::labels::data_delay(delay)),
            None => (freshness_color(freshness), freshness.label().to_owned()),
        };
        ui.painter().circle_filled(
            Pos2::new(band.left() + 3.0, band.top() + LINE / 2.0 - 1.0),
            3.0,
            colour,
        );
        line(
            ui,
            Pos2::new(band.left() + 11.0, band.top()),
            band.width() - 11.0,
            &words,
            theme::text_secondary(),
        );
    }

    fn note(&self, ui: &egui::Ui, band: Rect, note: &str) {
        let middle = band.center().y;
        ui.painter()
            .rect_filled(band, 8.0, theme::with_alpha(theme::ORANGE, 0.12));
        icons::paint(
            ui.painter(),
            Rect::from_center_size(Pos2::new(band.left() + 14.0, middle), Vec2::splat(12.0)),
            Icon::InfoCircle,
            theme::ORANGE,
        );
        let ink = theme::text_secondary();
        let text = kit::galley(ui, note, 11.0, kit::REGULAR, ink, band.width() - 34.0);
        let at = Pos2::new(band.left() + 28.0, middle - text.size().y / 2.0);
        ui.painter().galley(at, text, ink);
        self.hint(ui, band, "watchlist-detail-note")
            .on_hover_text(note);
    }

    /// Something in the card that says more under the pointer.
    fn hint(&self, ui: &egui::Ui, rect: Rect, name: &str) -> egui::Response {
        ui.interact(rect, Id::unique((name, self.list)), Sense::hover())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zone_is_written_as_its_offset_from_greenwich() {
        assert_eq!(gmt(0), "GMT");
        assert_eq!(gmt(3_600), "GMT+1");
        assert_eq!(gmt(-14_400), "GMT−4");
        assert_eq!(gmt(19_800), "GMT+5:30");
    }
}
