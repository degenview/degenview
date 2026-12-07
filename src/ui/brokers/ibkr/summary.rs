//! What the account was worth, from the statement's Equity Summary in Base section: the statement's
//! own figure in the account's currency, the dollars the app's own rates make of that figure, the
//! days both figures belong to, and the parts the summary splits the value into.
//!
//! The statement's figure is the fact and the dollars are an estimate drawn beside it, marked as
//! one: IBKR's summary carries no rate, and the conversion is the app's arithmetic at the market's
//! rate. A rate that cannot be read, or a currency the app cannot convert, costs the second figure
//! and its caption, never the first — and a statement whose query does not ask for the summary draws
//! nothing here at all, rather than a card that says nothing.

use crate::format;
use crate::host::ibkr::{IbkrSnapshot, NavInUsd};
use crate::i18n::tr;
use crate::ui::kit::time_text::date_text;
use crate::ui::kit::{self, size};
use crate::ui::settings::card;
use crate::ui::theme;
use degenview_broker_core::Nav;
use eframe::egui::{self, Ui};

/// The section, above the positions it adds up to. `false` when the statement carried no summary, so
/// the page leaves the space it would have taken rather than draw an empty card.
pub(super) fn card(ui: &mut Ui, snapshot: &IbkrSnapshot) -> bool {
    let Some(nav) = snapshot
        .positions
        .as_ref()
        .and_then(|report| report.nav.as_ref())
    else {
        return false;
    };
    card::section_title(ui, tr!("Account value"), None);
    figures(ui, nav, snapshot.nav_usd.as_ref());
    caption(ui, nav, snapshot.nav_usd.as_ref());
    components(ui, nav);
    true
}

/// The statement's figure, and beside it what the app's rates make of it.
fn figures(ui: &mut Ui, nav: &Nav, usd: Option<&NavInUsd>) {
    ui.horizontal(|ui| {
        ui.label(kit::text(
            format::amount(nav.total, &nav.currency),
            size::TITLE2 + 8.0,
            kit::SEMIBOLD,
            theme::text_primary(),
        ));
        if let Some(usd) = usd {
            ui.add_space(12.0);
            ui.label(kit::text(
                estimate(usd.total),
                size::TITLE2,
                kit::REGULAR,
                theme::text_secondary(),
            ));
        }
    });
}

/// The dollars, marked as the estimate they are: the statement's currency is the account's, and the
/// rate is the market's rather than IBKR's.
fn estimate(dollars: f64) -> String {
    format!("≈ {}", format::amount(dollars, "USD"))
}

/// The days the two figures belong to: the statement's report date, and the day of the rate when
/// there is one. A statement with no report date, and no rate, has nothing to say here.
fn caption(ui: &mut Ui, nav: &Nav, usd: Option<&NavInUsd>) {
    let mut parts: Vec<String> = Vec::new();
    if let Some(day) = nav.report_date {
        parts.push(tr!("as of {date}", date = date_text(day)));
    }
    if let Some(usd) = usd {
        parts.push(tr!(
            "dollars at the {date} ECB rate",
            date = date_text(usd.rate_ms)
        ));
    }
    if parts.is_empty() {
        return;
    }
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(kit::text(
            parts.join(" · "),
            size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

/// What the value is made of, in the statement's own currency: the parts the summary splits out, and
/// none of the ones it left out — a part the statement does not carry is not a part worth nothing.
fn components(ui: &mut Ui, nav: &Nav) {
    let parts: Vec<String> = [
        nav.cash.map(|value| {
            tr!(
                "Cash {amount}",
                amount = format::amount(value, &nav.currency)
            )
        }),
        nav.stocks.map(|value| {
            tr!(
                "Stock {amount}",
                amount = format::amount(value, &nav.currency)
            )
        }),
        nav.options.map(|value| {
            tr!(
                "Options {amount}",
                amount = format::amount(value, &nav.currency)
            )
        }),
        nav.bonds.map(|value| {
            tr!(
                "Bonds {amount}",
                amount = format::amount(value, &nav.currency)
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        return;
    }
    ui.add_space(6.0);
    ui.add(
        egui::Label::new(kit::text(
            parts.join(" · "),
            size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;
    use degenview_broker_core::ParsedPositions;
    use eframe::egui::vec2;
    use std::sync::Arc;

    /// The account the sample statement describes: euros, and what those came to in dollars.
    fn nav() -> Nav {
        Nav {
            account: "U17754834".to_owned(),
            currency: "EUR".to_owned(),
            total: 86_127.711_446_018,
            cash: Some(24_915.034_089_418),
            stocks: Some(48_205.189_404_4),
            options: Some(-5_095.915_636_7),
            bonds: Some(1_230.44),
            report_date: degenview_market_core::calendar::parse_iso8601("2026-12-02T00:00:00Z"),
        }
    }

    fn usd() -> NavInUsd {
        NavInUsd {
            total: 93_327.986_556,
            rate: 1.0836,
            rate_ms: degenview_market_core::calendar::parse_iso8601("2026-12-02T00:00:00Z")
                .expect("a day"),
        }
    }

    /// One frame of the section over a page of its own: a headless screen hands its body all the room
    /// it asks for, so the page's own rect is what the column is centred in.
    fn frame(screen: &mut Screen, snapshot: &IbkrSnapshot) -> eframe::egui::FullOutput {
        let size = screen.size;
        screen.run(Vec::new(), |ui| {
            let page = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
            ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(page), |ui| {
                eframe::egui::Frame::new()
                    .fill(theme::background())
                    .inner_margin(8)
                    .show(ui, |ui| {
                        crate::ui::brokers::centred(ui, |ui| {
                            card(ui, snapshot);
                        });
                    });
            });
        })
    }

    /// The snapshot a statement with that value, and those dollars, draws.
    fn snapshot(nav: Option<Nav>, usd: Option<NavInUsd>) -> IbkrSnapshot {
        let mut snapshot = IbkrSnapshot {
            nav_usd: usd,
            ..IbkrSnapshot::default()
        };
        if let Some(nav) = nav {
            snapshot.positions = Some(Arc::new(ParsedPositions {
                nav: Some(nav),
                ..ParsedPositions::default()
            }));
        }
        snapshot
    }

    /// One frame of the section, as the words it paints.
    fn draw(nav: Option<Nav>, usd: Option<NavInUsd>) -> Vec<String> {
        let mut screen = Screen::new(vec2(900.0, 300.0));
        let output = frame(&mut screen, &snapshot(nav, usd));
        Screen::words(&output)
    }

    /// Both figures, the days they belong to, and the parts the value is made of: the statement's own
    /// figure first, and the estimate marked as one beside it.
    #[test]
    fn the_section_states_the_value_its_dollars_and_its_parts() {
        let words = draw(Some(nav()), Some(usd()));
        for expected in [
            "Account value",
            "€86,127.71",
            "≈ $93,327.99",
            "Cash €24,915.03 · Stock €48,205.19 · Options -€5,095.92 · Bonds €1,230.44",
        ] {
            assert!(
                words.iter().any(|word| word == expected),
                "{expected} is not in the section: {words:?}"
            );
        }
        let caption = words
            .iter()
            .find(|word| word.starts_with("as of "))
            .unwrap_or_else(|| panic!("no caption: {words:?}"));
        assert!(caption.ends_with("ECB rate"), "{caption}");
    }

    /// A rate that could not be read costs the dollars and their caption, never the statement's own
    /// figure.
    #[test]
    fn without_a_rate_the_statement_figure_stands_alone() {
        let words = draw(Some(nav()), None);
        assert!(words.iter().any(|word| word == "€86,127.71"), "{words:?}");
        assert!(!words.iter().any(|word| word.contains('$')), "{words:?}");
        assert!(!words.iter().any(|word| word.contains("ECB")), "{words:?}");
    }

    /// A statement whose query does not ask for the summary draws nothing at all: no title, no card.
    #[test]
    fn a_statement_without_a_summary_draws_nothing() {
        assert!(draw(None, Some(usd())).is_empty());
    }

    /// A part the summary does not split out is left out of the line, rather than drawn as an empty
    /// amount.
    #[test]
    fn a_part_the_statement_leaves_out_is_not_drawn() {
        let mut cash_only = nav();
        cash_only.stocks = None;
        cash_only.options = None;
        cash_only.bonds = None;
        let words = draw(Some(cash_only), None);
        assert!(
            words.iter().any(|word| word == "Cash €24,915.03"),
            "{words:?}"
        );
        assert!(
            !words.iter().any(|word| word.contains("Stock")),
            "{words:?}"
        );
        assert!(
            !words.iter().any(|word| word.contains("Bonds")),
            "{words:?}"
        );
    }

    /// The section as a person sees it: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
    /// ibkr_summary_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib ibkr_summary_gallery -- --ignored"]
    fn ibkr_summary_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};
        let snapshot = snapshot(Some(nav()), Some(usd()));
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(900.0, 300.0));
            apply(&screen.ctx, app_theme);
            let output = frame(&mut screen, &snapshot);
            if gallery_dir().is_some() {
                screen.save(&format!("ibkr-summary-{name}"), output);
            }
        }
    }
}
