//! The detail card under the rows, laid out as TradingView's details panel starts: the market
//! and what it is, its price, whether it trades, and the day's volume against its average. A
//! stock's fundamentals follow below it.

use super::{WatchlistAction, WatchlistSidebarInput, WatchlistSidebarState};

use crate::i18n::tr;
use crate::model::PriceFormat;
use crate::model::watchlist::quote::{self, Direction, Freshness, WatchlistQuote};
use crate::model::watchlist::{Watchlist, WatchlistFlag, WatchlistInstrument};
use crate::ui::fundamentals::summary;
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use crate::ui::watchlist::{rows, style};
use degenview_market_core::market::quote::{ExtendedQuote, ExtendedSession};
use degenview_market_core::market::trend::DayVolume;
use eframe::egui::{self, Color32, Id, Pos2, Rect, Sense, Vec2};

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

/// What the card shows besides the market itself; its height follows from which of these there
/// are.
pub(super) struct CardFacts {
    pub quote: Option<WatchlistQuote>,
    /// A stock's name as its filings give it, for a row saved under its ticker only.
    pub company: Option<String>,
    /// A stock's industry.
    pub industry: Option<String>,
    pub volume: Option<DayVolume>,
}

pub(super) fn detail_height(facts: &CardFacts) -> f32 {
    let note = facts
        .quote
        .as_ref()
        .is_some_and(|quote| quote.note.is_some());
    let extended = if facts
        .quote
        .as_ref()
        .is_some_and(|quote| quote.extended.is_some())
    {
        DETAIL_GAP + EXTENDED_PRICE + LINE * 2.0
    } else {
        0.0
    };
    let industry = if facts.industry.is_some() { LINE } else { 0.0 };
    let volume = if facts.volume.is_some() {
        DETAIL_GAP + VOLUME
    } else {
        0.0
    };
    DETAIL_PAD * 2.0
        + LOGO
        + DETAIL_GAP
        + LINE
        + industry
        + DETAIL_GAP
        + PRICE
        + LINE * 2.0
        + extended
        + volume
        + if note { DETAIL_GAP + DETAIL_NOTE } else { 0.0 }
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
    let filings = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.filings.data.as_ref())
        .map(|data| &data.value);
    let company = filings.map(|filings| filings.name.clone());
    let industry = filings
        .and_then(|filings| filings.industry.as_ref())
        .map(|(_, name)| name.clone());
    let facts = CardFacts {
        quote: (input.quote)(&item.instrument),
        company,
        industry,
        volume: (input.volume)(&item.instrument),
    };
    let card = detail_height(&facts);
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
                detail_panel(ui, input, list, item, &facts);
                let Some(snapshot) = &snapshot else {
                    return;
                };
                let quote = facts.quote.as_ref();
                let wanted = summary::Input {
                    snapshot,
                    price: quote
                        .and_then(|quote| quote.shown().last)
                        .map(|last| (last, "USD")),
                    today: input.today,
                };
                match summary::show(ui, &mut state.summary, &wanted) {
                    Some(summary::Asked::Financials(place)) => {
                        actions.push(WatchlistAction::OpenFinancials {
                            instrument: item.instrument.clone(),
                            place,
                        });
                    }
                    Some(summary::Asked::SecSettings) => {
                        actions.push(WatchlistAction::OpenSecSettings);
                    }
                    None => {}
                }
            });
    });
}

/// Paints `text` as a capsule centred on `center_y` with its right edge at `right`, and returns
/// the capsule's rect.
fn detail_pill(
    ui: &egui::Ui,
    right: f32,
    center_y: f32,
    text: &str,
    ink: Color32,
    fill: Color32,
    swatch: Option<WatchlistFlag>,
) -> Rect {
    let galley = kit::galley(ui, text, 11.0, kit::MEDIUM, ink, f32::INFINITY);
    let lead = if swatch.is_some() { 16.0 } else { 0.0 };
    let size = Vec2::new(galley.size().x + 16.0 + lead, 20.0);
    let rect = Rect::from_min_size(Pos2::new(right - size.x, center_y - size.y / 2.0), size);
    ui.painter().rect_filled(rect, size.y / 2.0, fill);
    if let Some(flag) = swatch {
        style::paint_swatch(
            ui.painter(),
            Rect::from_center_size(Pos2::new(rect.left() + 14.0, center_y), Vec2::splat(12.0)),
            flag,
        );
    }
    ui.painter().galley(
        Pos2::new(rect.left() + 8.0 + lead, center_y - galley.size().y / 2.0),
        galley,
        ink,
    );
    rect
}

fn freshness_color(freshness: Freshness) -> Color32 {
    match freshness {
        Freshness::Live => theme::UP,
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

/// "Last update at …" in the local zone.
fn updated(ui: &egui::Ui, at: Pos2, width: f32, timestamp_ms: i64) {
    let offset = crate::service::system::timezone::local_utc_offset_secs(timestamp_ms);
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
        theme::UP
    } else if change < 0.0 {
        theme::DOWN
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
    let (words, icon) = match extended.session {
        ExtendedSession::Pre => (tr!("Pre-market"), Icon::SunMaxFill),
        ExtendedSession::Post => (tr!("Post-market"), Icon::MoonFill),
        ExtendedSession::Overnight => (tr!("Overnight"), Icon::MoonFill),
    };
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
pub(super) fn detail_panel(
    ui: &mut egui::Ui,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    item: &WatchlistInstrument,
    facts: &CardFacts,
) {
    let shown = facts.quote.as_ref();
    let source = item.instrument.source;
    let (card, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), detail_height(facts)),
        Sense::hover(),
    );
    ui.painter().rect_filled(card, 0.0, theme::chrome());
    let (left, right) = (card.left() + DETAIL_PAD, card.right() - DETAIL_PAD);
    let width = right - left;
    let mut y = card.top() + DETAIL_PAD;

    // Who: the market's own artwork, as its row has it, its short name and its flag.
    let header_mid = y + LOGO / 2.0;
    let logo = Rect::from_center_size(Pos2::new(left + LOGO / 2.0, header_mid), Vec2::splat(LOGO));
    rows::paint_logo(ui, ui.painter(), logo, item, 1.0);
    let mut text_right = right;
    if let Some(flag) = input.flags.get(&item.instrument.key()) {
        let pill = detail_pill(
            ui,
            right,
            header_mid,
            flag.title(),
            theme::text_secondary(),
            theme::ink(10),
            Some(*flag),
        );
        text_right = pill.left() - 8.0;
    }
    let short = item.instrument.short_name(&rows::icon_base_symbol(item));
    let title = kit::galley(
        ui,
        &short,
        14.0,
        kit::SEMIBOLD,
        theme::text_primary(),
        text_right - logo.right() - 10.0,
    );
    ui.painter().galley(
        Pos2::new(logo.right() + 10.0, header_mid - title.size().y / 2.0),
        title,
        theme::text_primary(),
    );
    y += LOGO + DETAIL_GAP;

    let venue = source.name_beside(&item.instrument.symbol);
    let name = Some(item.shown_name())
        .filter(|name| *name != short)
        .or(facts.company.as_deref());
    let full = match name {
        Some(name) => format!("{name} · {venue}"),
        None => venue.to_owned(),
    };
    line(ui, Pos2::new(left, y), width, &full, theme::text_primary());
    y += LINE;
    if let Some(industry) = &facts.industry {
        line(
            ui,
            Pos2::new(left, y),
            width,
            industry,
            theme::text_secondary(),
        );
        y += LINE;
    }
    y += DETAIL_GAP;

    // What it is worth: the price large, its unit, and how it moved.
    let direction = quote::direction(shown);
    let move_color = match direction {
        Direction::Up => theme::UP,
        Direction::Down => theme::DOWN,
        Direction::Flat => theme::text_secondary(),
    };
    let format = PriceFormat::quoted(source, &item.instrument.symbol);
    let last = quote::last_text(shown, Some(source), format);
    let price = kit::digits(
        ui,
        &last,
        24.0,
        kit::SEMIBOLD,
        theme::text_primary(),
        width * 0.62,
    );
    let baseline = y + price.size().y;
    let mut x = left + price.size().x + 4.0;
    ui.painter()
        .galley(Pos2::new(left, y), price, theme::text_primary());
    let delay = source
        .data_delay(&item.instrument.symbol)
        .filter(|_| item.card.is_none());
    if let Some(delay) = delay {
        let badge = kit::paint_delay_badge(ui, ui.painter(), x, baseline - 10.0);
        ui.interact(
            badge,
            Id::unique(("watchlist-detail-delay", list.id)),
            Sense::hover(),
        )
        .on_hover_text(crate::model::labels::data_delay(delay));
        x = badge.right() + 4.0;
    }
    // Only a stock's currency is known: other venues quote in whatever the pair names.
    if source.is_stock(&item.instrument.symbol)
        && shown.is_some_and(|shown| shown.shown().last.is_some())
    {
        x = line(
            ui,
            Pos2::new(x, baseline - 17.0),
            30.0,
            &source.price_currency(&item.instrument.symbol),
            theme::text_secondary(),
        ) + 8.0;
    } else {
        x += 4.0;
    }
    let moved = if direction == Direction::Flat {
        quote::percent_text(shown, Some(source))
    } else {
        format!(
            "{} {}",
            quote::change_text(shown, Some(source), format),
            quote::percent_text(shown, Some(source))
        )
    };
    let galley = kit::galley(
        ui,
        &moved,
        12.5,
        kit::MEDIUM,
        move_color,
        (right - x).max(30.0),
    );
    let at = Rect::from_min_size(Pos2::new(x, baseline - 19.0), galley.size());
    ui.painter().galley(at.min, galley, move_color);
    if let Some(basis) = shown.and_then(|shown| shown.change_basis) {
        ui.interact(
            at,
            Id::unique(("watchlist-detail-change", list.id)),
            Sense::hover(),
        )
        .on_hover_text(basis.label());
    }
    y += PRICE;

    // Whether it trades, and how old the price is.
    let freshness = shown.map_or(Freshness::Unavailable, |shown| shown.freshness);
    // A late market's price is not live: the line says how late instead.
    let late = delay.filter(|_| freshness == Freshness::Live);
    ui.painter().circle_filled(
        Pos2::new(left + 3.0, y + LINE / 2.0 - 1.0),
        3.0,
        late.map_or_else(|| freshness_color(freshness), |_| theme::ORANGE),
    );
    let words = late.map_or_else(
        || freshness.label().to_owned(),
        crate::model::labels::data_delay,
    );
    line(
        ui,
        Pos2::new(left + 11.0, y),
        width - 11.0,
        &words,
        theme::text_secondary(),
    );
    y += LINE;
    // Beside an extended-hours price the figure above is the regular session's close.
    let extended = shown.and_then(|shown| shown.extended);
    let priced_ms = extended.map_or_else(
        || shown.and_then(|shown| shown.timestamp_ms),
        |extended| Some(extended.regular_close_ms),
    );
    if let Some(timestamp) = priced_ms {
        updated(ui, Pos2::new(left, y), width, timestamp);
    }
    y += LINE;

    if let Some(extended) = extended {
        y += DETAIL_GAP;
        extended_block(ui, Pos2::new(left, y), width, &extended);
        y += EXTENDED_PRICE + LINE * 2.0;
    }

    if let Some(volume) = facts.volume {
        y += DETAIL_GAP;
        let band = Rect::from_min_size(Pos2::new(left, y), Vec2::new(width, VOLUME));
        volume_band(ui, band, volume);
        y += VOLUME;
    }

    // What the provider said about the quote.
    if let Some(note) = shown.and_then(|shown| shown.note.as_ref()) {
        y += DETAIL_GAP;
        let rect = Rect::from_min_size(Pos2::new(left, y), Vec2::new(width, DETAIL_NOTE));
        ui.painter()
            .rect_filled(rect, 8.0, theme::with_alpha(theme::ORANGE, 0.12));
        icons::paint(
            ui.painter(),
            Rect::from_center_size(
                Pos2::new(rect.left() + 14.0, rect.center().y),
                Vec2::splat(12.0),
            ),
            Icon::InfoCircle,
            theme::ORANGE,
        );
        let text = kit::galley(
            ui,
            note,
            11.0,
            kit::REGULAR,
            theme::text_secondary(),
            rect.width() - 34.0,
        );
        ui.painter().galley(
            Pos2::new(rect.left() + 28.0, rect.center().y - text.size().y / 2.0),
            text,
            theme::text_secondary(),
        );
        ui.interact(
            rect,
            Id::unique(("watchlist-detail-note", list.id)),
            Sense::hover(),
        )
        .on_hover_text(note);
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
