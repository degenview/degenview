//! What the workspace does for Post cards: asks for the link, places the card, and (only when the
//! user asks) fetches the preview.
//!
//! Arming Post opens a sheet for the link; nothing is created until a link is accepted, and
//! nothing is contacted until the user presses Preview on a card and, once, agrees to it. Opening a link is always a deliberate click. The fetch runs on a worker of its own and
//! its answer is written to the card as one undoable change, so it syncs like any edit.

use crate::i18n::tr;
use crate::model::annotation::image_content::Content;
use crate::model::annotation::link_card::{ContentPrefs, Link, LinkCard, LinkMeta};
use crate::model::{DrawingCommand, Geometry, Tool};
use crate::service::annotation::link_fetch::{self, FetchError};
use crate::service::work_queue;
use crate::ui::LinkRequest;
use crate::ui::drawing::content::sheet::{self, ConsentAction, LinkSheet, LinkSheetAction};
use crate::workspace::ChartWorkspace;
use eframe::egui;
use std::sync::mpsc::{self, Receiver};

/// The sheet that asks for a link: what is typed, and which card it is for.
pub(in crate::workspace) struct Sheet {
    text: String,
    /// The card whose link is being replaced: `(chart, drawing)`.
    replace: Option<(u64, u64)>,
}

/// A preview waiting for the user's agreement to contact X.
pub(in crate::workspace) struct Ask {
    chart_id: u64,
    drawing_id: u64,
}

/// What a fetch found, with the card it was for.
pub(in crate::workspace) struct Fetched {
    pub chart_id: u64,
    pub drawing_id: u64,
    pub link: Link,
    pub result: Result<LinkMeta, FetchError>,
}

#[derive(Default)]
pub(in crate::workspace) struct LinkFlow {
    pub(in crate::workspace) sheet: Option<Sheet>,
    pub(in crate::workspace) consent: Option<Ask>,
    pub(in crate::workspace) inbox: Option<Receiver<Fetched>>,
}

impl LinkFlow {
    pub(in crate::workspace) fn open(&self) -> bool {
        self.sheet.is_some() || self.consent.is_some()
    }

    pub(in crate::workspace) fn close_sheet(&mut self) {
        self.sheet = None;
    }

    /// Drops the sheet that asks for a new post, leaving one that replaces a card's link: that
    /// one is opened from the Cursor and has no tool to keep it alive.
    pub(in crate::workspace) fn close_new_sheet(&mut self) {
        if self
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.replace.is_none())
        {
            self.sheet = None;
        }
    }

    /// Puts a fetch out that the test answers; dropping the sender is a worker that ended.
    #[cfg(test)]
    pub(in crate::workspace) fn put_request_out(&mut self) -> mpsc::Sender<Fetched> {
        let (sender, receiver) = mpsc::channel();
        self.inbox = Some(receiver);
        sender
    }

    #[cfg(test)]
    pub(in crate::workspace) fn is_fetching(&self) -> bool {
        self.inbox.is_some()
    }

    pub(in crate::workspace) fn start(&mut self) {
        self.sheet = Some(Sheet {
            text: String::new(),
            replace: None,
        });
    }
}

impl ChartWorkspace {
    /// The sheets, and the answer of a fetch that finished.
    pub(in crate::workspace) fn tick_links(&mut self, ctx: &egui::Context) {
        self.take_fetched();
        if let Some(mut sheet) = self.content.links.sheet.take() {
            let action = sheet::show_link(
                ctx,
                LinkSheet {
                    text: &mut sheet.text,
                    replacing: sheet.replace.is_some(),
                },
            );
            match action {
                LinkSheetAction::None => self.content.links.sheet = Some(sheet),
                LinkSheetAction::Confirm(link) => self.link_chosen(link, sheet.replace),
                LinkSheetAction::Close => {
                    if sheet.replace.is_none() {
                        self.tools.active = Tool::Cursor;
                    }
                }
            }
        }
        if let Some(ask) = self.content.links.consent.take() {
            match sheet::show_consent(ctx) {
                ConsentAction::None => self.content.links.consent = Some(ask),
                ConsentAction::Allow => {
                    self.allow_previews();
                    self.start_fetch(ctx, ask.chart_id, ask.drawing_id);
                }
                ConsentAction::Cancel => {}
            }
        }
    }

    /// A link was accepted: a new card waits for a click, or an existing card takes it.
    pub(in crate::workspace) fn link_chosen(&mut self, link: Link, replace: Option<(u64, u64)>) {
        let Some((chart_id, drawing_id)) = replace else {
            self.content.pending = Some(Content::Link(LinkCard::new(link)));
            self.content.place_now = false;
            self.tools.active = Tool::Post;
            self.content.last_tool = Tool::Post;
            return;
        };
        let Some(mut drawing) = self.card_drawing(chart_id, drawing_id) else {
            return;
        };
        if let Some(Geometry::Card { card, .. }) = drawing.geometry_mut() {
            // What was fetched for the old link says nothing of the new one.
            card.link = link;
            card.meta = None;
        }
        self.apply_drawing_commands(
            chart_id,
            vec![DrawingCommand::Replace {
                id: drawing_id,
                drawing,
            }],
        );
    }

    /// A link pasted on a chart: a card for it is placed in the middle of the focused chart.
    pub(in crate::workspace) fn place_pasted_link(&mut self, link: Link) {
        self.content.pending = Some(Content::Link(LinkCard::new(link)));
        self.content.place_now = true;
        self.tools.active = Tool::Post;
        self.content.last_tool = Tool::Post;
        self.content.links.close_sheet();
    }

    fn card_drawing(&self, chart_id: u64, drawing_id: u64) -> Option<crate::model::Drawing> {
        self.charts
            .iter()
            .find(|chart| chart.id == chart_id)?
            .drawings
            .iter()
            .find(|drawing| {
                drawing.id() == drawing_id
                    && !drawing.locked()
                    && matches!(drawing.geometry(), Some(Geometry::Card { .. }))
            })
            .cloned()
    }

    /// A card was just placed: its preview is fetched without being asked. Only the card that
    /// placement selected, and only when it has no preview yet, so painting, opening a layout or
    /// a card arriving from another Mac never contacts X. The first time, the one-time question
    /// comes first.
    pub(in crate::workspace) fn preview_placed_card(&mut self, ctx: &egui::Context) {
        let Some((chart_id, ids)) = self.tools.selected.clone() else {
            return;
        };
        let [drawing_id] = ids[..] else {
            return;
        };
        let bare = self
            .card_drawing(chart_id, drawing_id)
            .and_then(|drawing| match drawing.geometry() {
                Some(Geometry::Card { card, .. }) => Some(card.meta.is_none()),
                _ => None,
            })
            .unwrap_or(false);
        if bare {
            self.link_requested(ctx, chart_id, drawing_id, LinkRequest::Fetch);
        }
    }

    /// What the user asked of a card: open its link, copy it, choose another, fetch a preview.
    pub(in crate::workspace) fn link_requested(
        &mut self,
        ctx: &egui::Context,
        chart_id: u64,
        drawing_id: u64,
        request: LinkRequest,
    ) {
        let Some(card) = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .and_then(|chart| chart.drawings.iter().find(|d| d.id() == drawing_id))
            .and_then(|drawing| match drawing.geometry() {
                Some(Geometry::Card { card, .. }) => Some(card.clone()),
                _ => None,
            })
        else {
            return;
        };
        match request {
            LinkRequest::Open => ctx.open_url(egui::OpenUrl::new_tab(card.link.url())),
            LinkRequest::Copy => {
                ctx.copy_text(card.link.url());
                self.say(tr!("Copied the link."), false);
            }
            LinkRequest::Replace => {
                self.content.links.sheet = Some(Sheet {
                    text: card.link.url(),
                    replace: Some((chart_id, drawing_id)),
                });
            }
            LinkRequest::Fetch => {
                if self.previews_allowed() {
                    self.start_fetch(ctx, chart_id, drawing_id);
                } else {
                    self.content.links.consent = Some(Ask {
                        chart_id,
                        drawing_id,
                    });
                }
            }
        }
    }

    pub(in crate::workspace) fn previews_allowed(&self) -> bool {
        self.store
            .lock()
            .ok()
            .and_then(|store| store.setting::<ContentPrefs>(ContentPrefs::KEY))
            .is_some_and(|prefs| prefs.previews_with_avatar_service)
    }

    pub(in crate::workspace) fn allow_previews(&mut self) {
        let saved = self
            .store
            .lock()
            .map(|store| {
                let prefs = ContentPrefs {
                    previews_with_avatar_service: true,
                };
                store.set_setting(ContentPrefs::KEY, &prefs).is_ok()
            })
            .unwrap_or(false);
        if !saved {
            self.say(tr!("The choice could not be saved."), true);
        }
    }

    /// Asks the service for the preview of one card, on a worker. One at a time.
    fn start_fetch(&mut self, ctx: &egui::Context, chart_id: u64, drawing_id: u64) {
        if self.content.links.inbox.is_some() {
            self.say(tr!("A preview is already being fetched."), true);
            return;
        }
        let Some(drawing) = self.card_drawing(chart_id, drawing_id) else {
            return;
        };
        let Some(Geometry::Card { card, .. }) = drawing.geometry() else {
            return;
        };
        let link = card.link.clone();
        let (sender, receiver) = mpsc::channel();
        self.content.links.inbox = Some(receiver);
        self.say(tr!("Fetching the preview…"), false);
        let ctx = ctx.clone();
        let store = self.store.clone();
        work_queue::LINKS.submit(move || {
            let result = link_fetch::fetch(&link, crate::clock::now_ms()).map(|preview| {
                // The author's picture is kept like any other: stored once by its hash, named
                // on the preview. If it cannot be stored the preview simply has none.
                let avatar = preview.avatar.and_then(|picture| {
                    let kept = store.lock().ok()?.put_asset(&picture.stored());
                    kept.ok().map(|_| picture.id)
                });
                LinkMeta {
                    avatar,
                    ..preview.meta
                }
            });
            let _ = sender.send(Fetched {
                chart_id,
                drawing_id,
                link,
                result,
            });
            ctx.request_repaint();
        });
    }

    /// The answer of a fetch, written to the card it was for if that card still has that link.
    pub(in crate::workspace) fn take_fetched(&mut self) {
        let Some(inbox) = &self.content.links.inbox else {
            return;
        };
        let fetched = match inbox.try_recv() {
            Ok(fetched) => fetched,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.content.links.inbox = None;
                self.say(FetchError::Network.message(), true);
                return;
            }
        };
        self.content.links.inbox = None;
        let mut meta = match fetched.result {
            Ok(meta) => meta,
            Err(error) => {
                self.say(error.message(), true);
                return;
            }
        };
        let Some(mut drawing) = self.card_drawing(fetched.chart_id, fetched.drawing_id) else {
            return;
        };
        let Some(Geometry::Card { card, .. }) = drawing.geometry_mut() else {
            return;
        };
        if card.link != fetched.link {
            return;
        }
        // A picture already kept for this author stays when this fetch could not have one.
        if meta.avatar.is_none() {
            meta.avatar = card
                .meta
                .take()
                .filter(|old| old.author == meta.author)
                .and_then(|old| old.avatar);
        }
        card.meta = Some(meta);
        self.apply_drawing_commands(
            fetched.chart_id,
            vec![DrawingCommand::Replace {
                id: fetched.drawing_id,
                drawing,
            }],
        );
        self.say(tr!("Fetched the preview."), false);
    }
}
