//! The picker the tab opens on: every broker the app reads a statement from, as a row each, with
//! the state of that broker's connection beside its name. A click opens its page; the picker stays
//! behind the bar's back button, and it is where a second broker will be offered.

use super::{Broker, PAGE_MARGIN, centred};
use crate::clock::now_ms;
use crate::host::ibkr::IbkrSnapshot;
use crate::i18n::tr;
use crate::ui::kit::{self, disclosure, size, time_text::relative_time};
use crate::ui::theme;
use eframe::egui::{self, Ui};

/// The page: the brokers to pick from. Returns the one clicked, if any.
pub(super) fn page(ui: &mut Ui, snapshot: &IbkrSnapshot, id: u64) -> Option<Broker> {
    let mut picked = None;
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(theme::background())
                .inner_margin(egui::Margin::same(8)),
        )
        .show(ui, |ui| {
            centred(ui, |ui| {
                ui.add_space(PAGE_MARGIN);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(kit::text(
                    tr!("Broker"),
                    size::TITLE2,
                    kit::BOLD,
                    theme::text_primary(),
                ));
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(kit::text(
                        tr!(
                            "Choose the broker the statement comes from. Nothing here places an \
                             order."
                        ),
                        size::BODY,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
                ui.add_space(14.0);
                kit::card_frame(false).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (at, broker) in Broker::ALL.into_iter().enumerate() {
                        if at > 0 {
                            kit::divider(ui);
                        }
                        let response = disclosure::link_row(
                            ui,
                            egui::Id::unique(("broker-choice", id, at)),
                            broker.name(),
                            &summary(snapshot),
                            true,
                        );
                        if response.clicked() {
                            picked = Some(broker);
                        }
                    }
                });
            });
        });
    picked
}

/// What the broker's row says beside its name: whether it is set up, and how old the statement it
/// last sent is.
fn summary(snapshot: &IbkrSnapshot) -> String {
    if !snapshot.is_connected() {
        return tr!("Flex statement · not set up yet").to_owned();
    }
    match snapshot.read_at {
        Some(at) => tr!(
            "Flex statement · read {when}",
            when = relative_time(now_ms(), at)
        ),
        None => tr!("Flex statement · ready to read").to_owned(),
    }
}
