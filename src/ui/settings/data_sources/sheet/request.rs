//! The first step for a web API or a stream: what to ask or listen to, and how to sign in.

use super::{Sheet, SheetEvent, advanced_toggle, found, note, pick, text_field};
use crate::i18n::tr;
use crate::model::custom::{AuthKind, Form, PageKind, WebForm};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, REGULAR, size};
use crate::ui::settings::data_sources::words;
use crate::ui::settings::window::{card, row, status_message};
use crate::ui::theme;
use degenview_data::rest::Method;
use eframe::egui;

/// What an address and a body may name, as written there.
const PLACEHOLDERS: &str = "{since} {since_ms} {since_iso} {until} {page} {offset} {cursor}";

pub(super) fn step(ui: &mut egui::Ui, open: &mut Sheet, events: &mut Vec<SheetEvent>) {
    let stream = open.form.as_ref().is_some_and(Form::is_stream);
    note(
        ui,
        if stream {
            tr!("A WebSocket that sends JSON messages. Each is stored as it arrives.")
        } else {
            tr!(
                "A web address that answers with JSON, JSON Lines or CSV. It is asked again and again."
            )
        },
    );
    let editing = open.editing();
    if open.from.is_some() && !editing {
        note(
            ui,
            tr!("The columns and symbols come from the saved setup."),
        );
    }
    let Some(Form::Web(form)) = &mut open.form else {
        return;
    };
    let hint = (!stream).then(|| {
        tr!(
            "May use {placeholders}, filled in when asking.",
            placeholders = PLACEHOLDERS
        )
    });
    let entered = text_field(
        ui,
        "data-source-url",
        tr!("Address"),
        hint.as_deref(),
        if stream {
            "wss://stream.example.com/ws"
        } else {
            "https://api.example.com/v1/prices"
        },
        &mut form.url,
    );
    let entered = entered.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    if let Some(fields) = &mut form.stream {
        multiline(
            ui,
            "data-source-send",
            tr!("Messages to send once connected, one a line"),
            r#"{"op":"subscribe","channel":"prices"}"#,
            &mut fields.send,
        );
    }
    card(ui, |ui| sign_in(ui, form, editing));
    let typed = !form.url.trim().is_empty();
    ui.horizontal(|ui| {
        let test = if stream {
            tr!("Test stream")
        } else {
            tr!("Test request")
        };
        if kit::push_button(ui, None, test, !open.looking && typed).clicked() || entered {
            events.push(SheetEvent::TestRequest);
        }
        if !editing
            && kit::push_button(ui, None, tr!("Use a saved setup…"), !open.looking).clicked()
        {
            events.push(SheetEvent::ChooseSetup);
        }
        if open.looking {
            ui.add(kit::loading::LoadingIndicator::new().size(14.0));
        }
    });
    if let Some(problem) = open.problem() {
        status_message(ui, problem, true);
    }
    if advanced_toggle(ui, &mut open.advanced)
        && let Some(Form::Web(form)) = &mut open.form
    {
        card(ui, |ui| {
            if form.stream.is_some() {
                stream_advanced(ui, form);
            } else {
                advanced(ui, form);
            }
        });
    }
    if open.tested()
        && let Some(draft) = &open.draft
    {
        found(ui, draft);
    }
}

fn sign_in(ui: &mut egui::Ui, form: &mut WebForm, editing: bool) {
    row(ui, tr!("Sign-in"), |ui| {
        let offered: &[AuthKind] = if form.stream.is_some() {
            &AuthKind::STREAM
        } else {
            &AuthKind::API
        };
        let kinds: Vec<_> = offered
            .iter()
            .map(|&kind| (kind, words::auth(kind).to_owned()))
            .collect();
        if let Some(kind) = pick(ui, &kinds, &form.auth) {
            form.auth = kind;
        }
    });
    if form.auth.is_named() {
        let (title, prompt) = match form.auth {
            AuthKind::Basic => (tr!("User name"), ""),
            AuthKind::Query => (tr!("Parameter name"), "apikey"),
            _ => (tr!("Header name"), "X-API-Key"),
        };
        text_field(
            ui,
            "data-source-auth-name",
            title,
            None,
            prompt,
            &mut form.auth_name,
        );
    }
    if form.auth != AuthKind::None {
        let title = if form.auth == AuthKind::Basic {
            tr!("Password")
        } else {
            tr!("Key or token")
        };
        let server = form.settings().ok().and_then(|asked| asked.origin());
        let mut hint = match &server {
            Some(server) => tr!(
                "Kept in the system's password storage and sent only to {server}.",
                server = server
            ),
            None => tr!("Kept in the system's password storage.").to_owned(),
        };
        if editing {
            hint.push(' ');
            hint.push_str(tr!("Leave empty to keep the stored one."));
        }
        ui.scope(|ui| {
            kit::field(
                ui,
                "data-source-secret",
                title,
                Some(&hint),
                "",
                &mut form.secret.0,
                true,
            )
        });
    }
}

fn advanced(ui: &mut egui::Ui, form: &mut WebForm) {
    text_field(
        ui,
        "data-source-poll",
        tr!("Check every (seconds)"),
        None,
        "60",
        &mut form.every_secs,
    );
    row(ui, tr!("Method"), |ui| {
        let methods = [
            (Method::Get, "GET".to_owned()),
            (Method::Post, "POST".to_owned()),
            (Method::Put, "PUT".to_owned()),
        ];
        if let Some(method) = pick(ui, &methods, &form.method) {
            form.method = method;
        }
    });
    if form.method != Method::Get {
        multiline(
            ui,
            "data-source-body",
            tr!("Request body"),
            r#"{"after": {since}}"#,
            &mut form.body,
        );
    }
    headers(ui, form);
    kit::divider(ui);
    paging(ui, form);
    kit::divider(ui);
    start_field(
        ui,
        form,
        &tr!(
            "A date, used for {placeholder} and time windows. Later reads start at the newest data.",
            placeholder = "{since}"
        ),
    );
    if form.url.trim_start().starts_with("http://") {
        plain_switch(ui, form, tr!("Allow plain http"));
    }
}

fn stream_advanced(ui: &mut egui::Ui, form: &mut WebForm) {
    headers(ui, form);
    kit::divider(ui);
    let Some(fields) = &mut form.stream else {
        return;
    };
    text_field(
        ui,
        "data-source-after",
        tr!("Reply to wait for"),
        Some(&tr!(
            "For a server that must accept the sign-in before it takes a subscription, such as {example}. Empty sends every message at once.",
            example = "/state=AUTHORIZED"
        )),
        "/state=AUTHORIZED",
        &mut fields.after,
    );
    multiline(
        ui,
        "data-source-then",
        tr!("Messages to send after that reply, one a line"),
        r#"{"channel":1,"type":"CHANNEL_REQUEST","service":"FEED","parameters":{"contract":"AUTO"}}"#,
        &mut fields.then,
    );
    kit::divider(ui);
    text_field(
        ui,
        "data-source-rows",
        tr!("Where a message holds its rows"),
        Some(tr!("A JSON Pointer. Empty where the message is the row.")),
        "/data",
        &mut fields.rows,
    );
    text_field(
        ui,
        "data-source-sequence",
        tr!("Where a message holds its sequence number"),
        Some(tr!("A JSON Pointer. A jump in the number is a gap.")),
        "/seq",
        &mut fields.sequence,
    );
    text_field(
        ui,
        "data-source-silence",
        tr!("Reconnect after seconds of silence"),
        Some(tr!("0 waits for ever.")),
        "60",
        &mut fields.silence_secs,
    );
    text_field(
        ui,
        "data-source-heartbeat",
        tr!("Message to send now and then"),
        Some(&tr!(
            "For a server that closes a connection that says nothing, such as {example}. Empty sends none.",
            example = r#"{"type":"KEEPALIVE"}"#
        )),
        r#"{"type":"KEEPALIVE"}"#,
        &mut fields.heartbeat,
    );
    if !fields.heartbeat.trim().is_empty() {
        text_field(
            ui,
            "data-source-heartbeat-secs",
            tr!("Seconds between those messages"),
            None,
            "30",
            &mut fields.heartbeat_secs,
        );
    }
    kit::divider(ui);
    text_field(
        ui,
        "data-source-history",
        tr!("History address"),
        Some(&tr!(
            "Asked when connecting and after a gap. May use {placeholders}. It must name its columns as the messages do.",
            placeholders = "{since} {since_ms} {since_iso}"
        )),
        "https://api.example.com/v1/history?from={since_ms}",
        &mut fields.history,
    );
    let history = !fields.history.trim().is_empty();
    if history {
        start_field(
            ui,
            form,
            &tr!(
                "A date, used for {placeholder} until there is data.",
                placeholder = "{since}"
            ),
        );
    }
    let plain = form.url.trim_start().starts_with("ws://")
        || history
            && form
                .stream
                .as_ref()
                .is_some_and(|fields| fields.history.trim_start().starts_with("http://"));
    if plain {
        plain_switch(ui, form, tr!("Allow plain connections"));
    }
}

fn start_field(ui: &mut egui::Ui, form: &mut WebForm, hint: &str) {
    text_field(
        ui,
        "data-source-from",
        tr!("First read starts at"),
        Some(hint),
        "2024-01-01",
        &mut form.from,
    );
}

fn plain_switch(ui: &mut egui::Ui, form: &mut WebForm, title: &str) {
    row(ui, title, |ui| {
        kit::switch(ui, &mut form.allow_http, title);
    });
    note(
        ui,
        tr!("Anyone between this computer and the server can read what is sent, keys included."),
    );
}

pub(super) fn multiline(
    ui: &mut egui::Ui,
    id: &str,
    title: &str,
    example: &str,
    text: &mut String,
) {
    note(ui, title);
    egui::Frame::new()
        .fill(theme::with_alpha(theme::editor_background(), 0.7))
        .corner_radius(8.0)
        .stroke(egui::Stroke::new(1.0, kit::primary(0.15)))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                crate::ui::kit::TextEdit::multiline(text)
                    .id_salt(id)
                    .frame(egui::Frame::NONE)
                    .font(egui::FontId::monospace(size::SUBHEADLINE))
                    .text_color(theme::text_primary())
                    .desired_rows(3)
                    .desired_width(ui.available_width())
                    .hint_text(kit::text(
                        example,
                        size::SUBHEADLINE,
                        REGULAR,
                        theme::text_tertiary(),
                    )),
            );
        });
}

fn headers(ui: &mut egui::Ui, form: &mut WebForm) {
    let mut removed = None;
    for (index, (name, value)) in form.headers.iter_mut().enumerate() {
        text_field(
            ui,
            ("data-source-header", index),
            tr!("Header"),
            None,
            "Accept",
            name,
        );
        text_field(
            ui,
            ("data-source-header-value", index),
            tr!("Value"),
            None,
            "application/json",
            value,
        );
        if kit::push_button(ui, Some(Icon::Trash), tr!("Remove header"), true).clicked() {
            removed = Some(index);
        }
    }
    if let Some(index) = removed {
        form.headers.remove(index);
    }
    if kit::push_button(ui, Some(Icon::Plus), tr!("Add header"), true).clicked() {
        form.headers.push(Default::default());
    }
}

fn paging(ui: &mut egui::Ui, form: &mut WebForm) {
    row(ui, tr!("More pages"), |ui| {
        let kinds = PageKind::ALL.map(|kind| (kind, words::pages(kind).to_owned()));
        if let Some(kind) = pick(ui, &kinds, &form.pages) {
            form.pages = kind;
        }
    });
    if matches!(
        form.pages,
        PageKind::Page | PageKind::Offset | PageKind::Cursor
    ) {
        text_field(
            ui,
            "data-source-page-param",
            tr!("Query parameter"),
            Some(tr!(
                "Leave empty where the address or body already names it."
            )),
            "",
            &mut form.page_param,
        );
    }
    if matches!(form.pages, PageKind::Cursor | PageKind::NextUrl) {
        text_field(
            ui,
            "data-source-pointer",
            tr!("Where the answer says what is next"),
            Some(tr!("A JSON Pointer into the answer.")),
            "/meta/next",
            &mut form.pointer,
        );
    }
    if form.pages == PageKind::Page {
        text_field(
            ui,
            "data-source-first-page",
            tr!("First page number"),
            None,
            "1",
            &mut form.first_page,
        );
    }
    if form.pages == PageKind::Window {
        text_field(
            ui,
            "data-source-window",
            tr!("Length of one window (minutes)"),
            None,
            "1440",
            &mut form.window_minutes,
        );
    }
    if form.has_ordered_pages() {
        row(ui, tr!("Oldest rows come first"), |ui| {
            kit::switch(ui, &mut form.oldest_first, tr!("Oldest rows come first"));
        });
        note(
            ui,
            tr!("An interrupted read then goes on where it stopped instead of starting over."),
        );
    }
}
