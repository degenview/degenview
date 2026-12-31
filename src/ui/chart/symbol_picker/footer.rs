//! The key hints along the foot of the picker, and what Return does in words.

use super::offer::{Offer, Primary};
use super::{Item, PADDING, PickKind, pick_name};
use crate::i18n::tr;
use crate::ui::chart::picker_kit::widgets;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::hints::{Hint, WIDE_HINT_GAP, spaced_hint_row};
use crate::ui::kit::{self, MEDIUM, REGULAR};
use crate::ui::theme;
use degenview_market::venue::search::SearchResult;
use eframe::egui::{self, Color32, Rect, Ui, Vec2, pos2, vec2};

/// What the footer shows this frame.
pub(super) struct Footer<'a> {
    /// What the highlighted row offers.
    pub offer: Offer,
    /// What Return does.
    pub return_hint: ReturnHint<'a>,
    /// The label of the button that charts the ticked choices together, once there are any.
    pub ticked: Option<String>,
    /// What the last pick added to a watchlist.
    pub added: Option<&'a str>,
    /// Escape leads back instead of closing.
    pub goes_back: bool,
}

/// The size of the footer's words.
const TEXT: f32 = 13.0;

/// The keys that work here, and the button for ticked choices, whose press is returned. A narrow
/// picker cuts the names in the Return hint, then drops the least needed hints, rather than run past
/// its edge.
pub(super) fn show(ui: &mut Ui, area: Rect, footer: Footer) -> bool {
    let mut pressed = false;
    let widths = name_widths(ui);
    let mut hints = vec![
        Hint::new(&["↑", "↓"], tr!("Navigate")),
        Hint::shortening(
            &["↵"],
            widths.map(|width| {
                footer.return_hint.text(|name| {
                    // Narrower cuts are made from the widest, not from the whole name each time.
                    let widest = kit::elided(ui, name, TEXT, REGULAR, widths[0]);
                    kit::elided(ui, &widest, TEXT, REGULAR, width)
                })
            }),
        ),
    ];
    hints.extend(footer.offer.others().map(|kind| {
        if kind == PickKind::Overlay {
            Hint::new(&["⌥", "↵"], tr!("Compare"))
        } else {
            Hint::new(&["⇧", "↵"], tr!("Add to this tab"))
        }
    }));
    hints.push(Hint::new(&["Tab"], tr!("Switch tab")));
    let escape = if footer.goes_back {
        tr!("Back")
    } else {
        tr!("Close")
    };
    hints.push(Hint::new(&["Esc"], escape));

    // What sits at the right edge: the button for ticked choices, else what was just added.
    let mut right = area.right() - PADDING;
    if let Some(label) = footer.ticked {
        let width = kit::galley(
            ui,
            &label,
            TEXT,
            MEDIUM,
            Color32::PLACEHOLDER,
            f32::INFINITY,
        )
        .size()
        .x + 32.0;
        let width = width.max(76.0);
        let button = Rect::from_min_size(
            pos2(right - width, area.center().y - 14.0),
            vec2(width, 28.0),
        );
        let mut cell = ui.new_child(egui::UiBuilder::new().max_rect(button));
        pressed = widgets::sheet_button(&mut cell, &label, true, true).clicked();
        right = button.left() - 16.0;
    } else if let Some(added) = footer.added {
        let room = (area.width() * 0.4).max(80.0);
        let color = theme::text_secondary();
        let line = |text: &str| kit::galley(ui, text, TEXT, REGULAR, color, room);
        // The name is cut, not the sentence: some languages end it with the verb.
        let words = line(&tr!("Added {market}", market = "")).size().x;
        let name = kit::elided(ui, added, TEXT, REGULAR, room - words);
        let galley = line(&tr!("Added {market}", market = name));
        let left = right - galley.size().x;
        ui.painter().galley(
            pos2(left, area.center().y - galley.size().y / 2.0),
            galley,
            theme::text_secondary(),
        );
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(left - 14.0, area.center().y), Vec2::splat(14.0)),
            Icon::Check,
            theme::up(),
        );
        right = left - 30.0;
    }

    let row = Rect::from_min_max(
        pos2(area.left() + PADDING, area.top()),
        pos2(right, area.bottom()),
    );
    spaced_hint_row(
        ui,
        row,
        hints,
        TEXT,
        WIDE_HINT_GAP,
        &[
            tr!("Compare"),
            tr!("Add to this tab"),
            tr!("Switch tab"),
            tr!("Navigate"),
        ],
    );
    pressed
}

/// The widths a name in the Return hint is cut to, in points: the longest any name gets, then what it
/// gives up before another hint is dropped for it. The last is an ordinary ticker's own width: a
/// ticker is never cut, and no name costs a hint that a ticker would leave.
fn name_widths(ui: &Ui) -> [f32; 5] {
    let ticker = kit::galley(
        ui,
        "BTCUSDT",
        TEXT,
        REGULAR,
        Color32::PLACEHOLDER,
        f32::INFINITY,
    );
    [200.0, 160.0, 120.0, 90.0, ticker.size().x]
}

/// What Return does on the highlighted row, in the footer's words, and the names it says.
pub(super) struct ReturnHint<'a> {
    pub offer: Offer,
    pub item: Option<&'a Item>,
    /// The focused chart's market.
    pub replacing: Option<&'a str>,
    /// The watchlist being added to.
    pub list: &'a str,
}

impl ReturnHint<'_> {
    /// The hint with every name in it as `cut` leaves it. Names come from providers and people and
    /// can be any length.
    pub(super) fn text(&self, cut: impl Fn(&str) -> String) -> String {
        let list = || cut(self.list);
        match self.offer.primary {
            Primary::Fold { open: true } => tr!("Hide choices").to_owned(),
            Primary::Fold { open: false } => tr!("Show choices").to_owned(),
            Primary::Watch if !self.offer.enabled => tr!("Already in {list}", list = list()),
            Primary::Watch => match self.item.and_then(Item::market) {
                Some(market) => tr!(
                    "Add {market} to {list}",
                    market = market_label(market, &cut),
                    list = list()
                ),
                None => tr!("Add to {list}", list = list()),
            },
            Primary::Replace => tr!(
                "Replace {market}",
                market = cut(self.replacing.unwrap_or_default())
            ),
            Primary::Compare => match self.replacing {
                Some(current) => tr!("Compare with {market}", market = cut(current)),
                None => tr!("Compare").to_owned(),
            },
            Primary::Select => tr!("Select").to_owned(),
            Primary::AddChart => tr!("Add chart").to_owned(),
            Primary::AddCard => tr!("Add card").to_owned(),
            Primary::OpenChain => tr!("Show options").to_owned(),
        }
    }
}

/// A market as the footer names it before it is picked: its venue, whole, and its name as the row has
/// it, as `cut` leaves it.
fn market_label(result: &SearchResult, cut: impl Fn(&str) -> String) -> String {
    // A lone "Yes" says nothing: a prediction market is named by its event.
    let name = match &result.event {
        Some(event) if !event.title.is_empty() => cut(&event.title),
        _ => cut(&pick_name(result)),
    };
    format!("{} · {name}", super::lookup::short_name(result.source))
}
