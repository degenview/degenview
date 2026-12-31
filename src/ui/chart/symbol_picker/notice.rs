//! The card under the list for a provider that needs a login or could not be searched.
//!
//! A card a broad search shows only to advertise a provider can be closed for good. The same card
//! where that provider is what was asked for explains an empty list, so it stays.

use super::lookup::Lookup;
use super::search::{Listing, Scope};
use crate::i18n::tr;
use crate::service;
use crate::service::provider_message;
use crate::store::Store;
use crate::ui::chart::picker_kit::widgets;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, dialog};
use crate::ui::theme;
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market_core::DataSource;
use eframe::egui::{self, Id, Rect, Stroke, Ui, Vec2, pos2, vec2};

const OFFER_DISMISSED_KEY: &str = "symbolPicker.alpacaOfferDismissed";

/// Whether the user closed the card advertising Alpaca.
pub(super) fn offer_dismissed(store: &Store) -> bool {
    store.setting(OFFER_DISMISSED_KEY).unwrap_or_default()
}

pub(super) fn dismiss_offer(store: &Store) {
    let _ = store.set_setting(OFFER_DISMISSED_KEY, &true);
}

/// Whether the view is about `source` alone: its tab, or a `VENUE:` prefix or the pull-down
/// naming it.
fn targets(source: DataSource, lookup: &Lookup, scope: Scope, listing: &Listing) -> bool {
    lookup.venue == Some(source) || nothing_searched(scope, listing)
}

/// Whether every venue of `scope` failed for a missing key, so the tab found nothing at all: its
/// first venue's card says what to set up. Yahoo's few currency pairs on the Forex tab are no
/// search of it: they list only their own markets, and are no reason to leave the others
/// unexplained.
fn nothing_searched(scope: Scope, listing: &Listing) -> bool {
    scope
        .venues()
        .into_iter()
        .filter(|venue| !(scope == Scope::Forex && *venue == DataSource::Yahoo))
        .all(|venue| {
            listing
                .errors
                .iter()
                .any(|(source, error)| *source == venue && error.missing_key().is_some())
        })
}

/// The failure that says why the list is empty, where no card under it does.
///
/// A missing key is the card's job where the source has one: on a broad search it must not
/// override the ordinary no-results message. A source with no card (dxFeed) that is not set up,
/// or a program on this computer that is not running or not signed in, is news only when it was
/// asked for by name: every broad search asks it, and most people never set it up.
///
/// Where no venue answered at all, the first failure is said even beside its card: there is no
/// venue the no-results message could name as searched.
pub(super) fn empty_list_failure<'a>(
    listing: &'a Listing,
    lookup: &Lookup,
) -> Option<&'a (DataSource, ProviderError)> {
    let unexplained = listing.errors.iter().find(|(source, error)| {
        let page = SettingsPage::for_source(*source);
        let unset = matches!(error.kind, ErrorKind::NotListening | ErrorKind::SignedOut)
            || error.missing_key().is_some();
        (error.missing_key().is_none() || page.is_none())
            && page.and_then(SettingsPage::search_failure_title).is_none()
            && (!unset || lookup.venue == Some(*source))
    });
    unexplained.or_else(|| {
        listing
            .errors
            .first()
            .filter(|_| listing.answered.is_empty())
    })
}

/// The card to show, if any. `blocked` is the login a pick was just refused for. Credential
/// prompts follow the provider carried by the error, and an explicit venue search takes
/// precedence over providers advertised on broad searches. `offer_dismissed` silences only the
/// advertisement.
pub(super) fn notice_for(
    listing: &Listing,
    lookup: &Lookup,
    scope: Scope,
    blocked: Option<SettingsPage>,
    offer_dismissed: bool,
) -> Option<Notice> {
    let missing = |targeted: bool| {
        listing.errors.iter().find_map(|(_, error)| {
            let source = error.missing_key()?;
            let page = SettingsPage::for_source(source)?;
            let visible = if targeted {
                targets(source, lookup, scope, listing)
            } else {
                page.advertises_on_broad_search() && !offer_dismissed
            };
            visible.then(|| Notice {
                dismissible: !targeted,
                ..page.credentials_notice(false)
            })
        })
    };
    blocked
        .map(|page| page.credentials_notice(true))
        .or_else(|| missing(true))
        .or_else(|| missing(false))
        .or_else(|| {
            listing.errors.iter().find_map(|(source, error)| {
                if error.missing_key().is_some() {
                    return None;
                }
                let title = SettingsPage::for_source(*source)?.search_failure_title()?;
                Some(Notice {
                    title,
                    detail: provider_message::message(error),
                    settings: None,
                    dismissible: false,
                })
            })
        })
}

pub(super) const NOTICE_HEIGHT: f32 = 60.0;
pub(super) const NOTICE_BUTTON_HEIGHT: f32 = 28.0;
/// The button's gap to the card's right edge: the one it has above and below.
pub(super) const NOTICE_BUTTON_INSET: f32 = (NOTICE_HEIGHT - NOTICE_BUTTON_HEIGHT) / 2.0;
const NOTICE_CLOSE_SIZE: f32 = 22.0;
/// Between the button and the close button beside it.
const NOTICE_CLOSE_GAP: f32 = 8.0;

/// Which Settings page a notice's button opens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::ui::chart) enum SettingsPage {
    Alpaca,
    Oanda,
    Tiingo,
    Bitpanda,
    TwelveData,
}

impl SettingsPage {
    pub(in crate::ui::chart) fn for_source(source: DataSource) -> Option<Self> {
        match source {
            DataSource::Alpaca => Some(Self::Alpaca),
            DataSource::Oanda => Some(Self::Oanda),
            DataSource::Tiingo => Some(Self::Tiingo),
            DataSource::Bitpanda => Some(Self::Bitpanda),
            DataSource::TwelveData => Some(Self::TwelveData),
            _ => None,
        }
    }

    pub(super) fn has_credentials(self) -> bool {
        use service::keychain::api_keys;
        match self {
            Self::Alpaca => api_keys::alpaca_credentials().is_some(),
            Self::Oanda => api_keys::oanda_credentials().is_some(),
            Self::Tiingo => api_keys::tiingo_api_key().is_some(),
            Self::Bitpanda => api_keys::bitpanda_api_key().is_some(),
            Self::TwelveData => api_keys::twelvedata_api_key().is_some(),
        }
    }

    pub(super) fn advertises_on_broad_search(self) -> bool {
        matches!(self, Self::Alpaca)
    }

    pub(super) fn search_failure_title(self) -> Option<&'static str> {
        match self {
            Self::Alpaca => Some(tr!("Stocks could not be searched")),
            Self::Oanda | Self::Tiingo | Self::Bitpanda | Self::TwelveData => None,
        }
    }

    pub(super) fn credentials_notice(self, for_pick: bool) -> Notice {
        let (title, detail) = match self {
            Self::Alpaca => (
                if for_pick {
                    tr!("Set up Alpaca to open a stock")
                } else {
                    tr!("Get deeper stock history with Alpaca")
                },
                tr!(
                    "Stocks already work through Yahoo Finance. A free Alpaca account adds years of intraday history and an official data feed."
                ),
            ),
            Self::Oanda => (
                tr!("Set up Oanda to search forex"),
                tr!("Add your Oanda credentials to search forex, metals and index CFDs."),
            ),
            Self::Tiingo => (
                tr!("Set up Tiingo to search forex"),
                tr!(
                    "Add your free Tiingo API key to search and chart forex, metals and index CFDs."
                ),
            ),
            Self::TwelveData => (
                tr!("Set up Twelve Data to search its markets"),
                tr!(
                    "Add a Twelve Data API key to search and chart US stocks and ETFs, forex pairs, metals and coins. The free plan is enough."
                ),
            ),
            Self::Bitpanda => (
                tr!("Set up Bitpanda to search its markets"),
                tr!("Add a Bitpanda Fusion API key to search and chart Bitpanda's markets."),
            ),
        };
        Notice::missing_key(title, detail.to_owned(), self)
    }
}

/// A card under the list: a title, one line of detail and, when Settings can fix it, a button.
pub(super) struct Notice {
    pub(super) title: &'static str,
    pub(super) detail: String,
    /// The Settings page its button opens; `None` when it has no button.
    pub(super) settings: Option<SettingsPage>,
    /// Whether it has a close button that puts it away for good.
    pub(super) dismissible: bool,
}

impl Notice {
    pub(super) fn missing_key(title: &'static str, detail: String, page: SettingsPage) -> Self {
        Self {
            title,
            detail,
            settings: Some(page),
            dismissible: false,
        }
    }
}

/// Where the close button sits: at the card's right, centred on its height.
pub(super) fn notice_close_rect(card: Rect) -> Rect {
    Rect::from_center_size(
        pos2(
            card.right() - NOTICE_BUTTON_INSET + 6.0 - NOTICE_CLOSE_SIZE / 2.0,
            card.center().y,
        ),
        Vec2::splat(NOTICE_CLOSE_SIZE),
    )
}

/// Where the notice's button of `width` sits: left of the close button when there is one, else at
/// the card's right, as far from its edge as from its top and bottom.
pub(super) fn notice_button_rect(card: Rect, width: f32, dismissible: bool) -> Rect {
    let right = if dismissible {
        notice_close_rect(card).left() - NOTICE_CLOSE_GAP
    } else {
        card.right() - NOTICE_BUTTON_INSET
    };
    let size = vec2(width, NOTICE_BUTTON_HEIGHT);
    Rect::from_min_size(pos2(right - size.x, card.center().y - size.y / 2.0), size)
}

/// What was pressed on a notice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Pressed {
    Settings,
    Close,
}

/// Draws `notice` in `card`; returns what was pressed.
pub(super) fn show_notice(ui: &mut Ui, card: Rect, notice: &Notice) -> Option<Pressed> {
    ui.painter()
        .rect_filled(card, kit::CARD_RADIUS, theme::card_fill(false));
    ui.painter().rect_stroke(
        card,
        kit::CARD_RADIUS,
        Stroke::new(1.0, theme::card_border(false)),
        egui::StrokeKind::Inside,
    );
    let badge = Rect::from_center_size(
        pos2(card.left() + 14.0 + 17.0, card.center().y),
        Vec2::splat(34.0),
    );
    kit::paint_card_badge(ui, badge, Icon::Key);

    let mut pressed = None;
    let mut right = card.right() - NOTICE_BUTTON_INSET;
    if notice.dismissible {
        let close = notice_close_rect(card);
        let id = Id::unique("symbol_picker_notice_close");
        if dialog::close_button(ui, id, close).clicked() {
            pressed = Some(Pressed::Close);
        }
        right = close.left() - 12.0;
    }
    if notice.settings.is_some() {
        let label = tr!("Open Settings");
        let width = kit::sheet_button_width(ui, label, false);
        let button = notice_button_rect(card, width, notice.dismissible);
        let mut cell = ui.new_child(egui::UiBuilder::new().max_rect(button));
        if widgets::sheet_button(&mut cell, label, false, true).clicked() {
            pressed = Some(Pressed::Settings);
        }
        right = button.left() - 12.0;
    }
    let text_left = badge.right() + 12.0;
    let width = (right - text_left).max(40.0);
    let title = kit::galley(
        ui,
        notice.title,
        14.0,
        SEMIBOLD,
        theme::text_primary(),
        width,
    );
    let detail = kit::galley_rows(
        ui,
        &notice.detail,
        12.5,
        REGULAR,
        theme::text_secondary(),
        width,
        2,
    );
    let block = title.size().y + 2.0 + detail.size().y;
    let top = card.center().y - block / 2.0;
    let detail_top = top + title.size().y + 2.0;
    ui.painter()
        .galley(pos2(text_left, top), title, theme::text_primary());
    ui.painter()
        .galley(pos2(text_left, detail_top), detail, theme::text_secondary());
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing(source: DataSource) -> (DataSource, ProviderError) {
        (source, ProviderError::new(source, ErrorKind::MissingKey))
    }

    #[test]
    fn a_program_that_is_not_there_is_only_reported_when_asked_for() {
        for kind in [ErrorKind::NotListening, ErrorKind::SignedOut] {
            let listing = Listing {
                results: Vec::new(),
                searching: false,
                answered: vec![DataSource::Yahoo],
                errors: vec![(DataSource::Ibkr, ProviderError::new(DataSource::Ibkr, kind))],
            };
            let broad = Lookup::of("zzzz", Scope::All, None);
            assert!(empty_list_failure(&listing, &broad).is_none());
            let asked_for = Lookup::of("zzzz", Scope::All, Some(DataSource::Ibkr));
            assert!(empty_list_failure(&listing, &asked_for).is_some());
        }
    }

    /// dxFeed has no card under the list, so its missing address or token is said in it.
    #[test]
    fn a_missing_key_of_a_source_without_a_card_is_reported_when_asked_for() {
        let listing = Listing {
            results: Vec::new(),
            searching: false,
            answered: vec![DataSource::Yahoo],
            errors: vec![missing(DataSource::DxFeed)],
        };
        let broad = Lookup::of("zzzz", Scope::All, None);
        assert!(empty_list_failure(&listing, &broad).is_none());
        let asked_for = Lookup::of("zzzz", Scope::All, Some(DataSource::DxFeed));
        assert!(empty_list_failure(&listing, &asked_for).is_some());
    }

    #[test]
    fn a_missing_key_is_asked_for_where_nothing_else_serves_the_search() {
        let lookup = Lookup::of("eur", Scope::Forex, None);
        let nothing = Listing {
            results: Vec::new(),
            searching: false,
            answered: vec![DataSource::Biquote],
            errors: vec![missing(DataSource::Tiingo), missing(DataSource::Oanda)],
        };
        // biquote needs no key and answered, so the tab did search somewhere.
        assert!(notice_for(&nothing, &lookup, Scope::Forex, None, false).is_none());
        let asked_for = Lookup::of("eur", Scope::Forex, Some(DataSource::Tiingo));
        let notice = notice_for(&nothing, &asked_for, Scope::Forex, None, false).expect("a card");
        assert_eq!(notice.settings, Some(SettingsPage::Tiingo));
        let tiingo_answers = Listing {
            errors: vec![missing(DataSource::Oanda)],
            ..nothing
        };
        assert!(notice_for(&tiingo_answers, &lookup, Scope::Forex, None, false).is_none());
    }
}
