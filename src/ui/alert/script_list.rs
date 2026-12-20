//! Pine rows for the shared alert manager.

use super::center::{self, AlertCenterAction, AlertCenterState};
use crate::host::pine::subscription::PineAlertDataStatus;
use crate::i18n::{tr, tr_n};
use crate::model::alert::pine::{
    PineAlertSelector, PineAlertState, PineAlertSubscription, ScriptFailure,
};
use crate::model::chart::session_choice;
use crate::service::{keychain::api_keys, provider_message};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{Tone, time_text::relative_time};
use crate::ui::{accessibility, kit, theme};
use degenview_market_core::DataSource;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::market::venue;
use eframe::egui::{self, Id, Pos2, Rect, Sense, Vec2};

pub struct ScriptAlertRow {
    pub id: u64,
    pub name: String,
    script_name: String,
    symbol_key: String,
    symbol: String,
    source: Option<DataSource>,
    timeframe: String,
    session: SessionMode,
    note: String,
    condition: Option<String>,
    problem: Option<String>,
    webhook_count: usize,
    status: &'static str,
    tone: Tone,
    pub state: PineAlertState,
    pub revision: Option<u64>,
    has_saved_script: bool,
    pub created_at_ms: i64,
}

fn status_of(
    subscription: &PineAlertSubscription,
    data: Option<&PineAlertDataStatus>,
    failure: Option<&ScriptFailure>,
) -> (&'static str, Tone, Option<String>) {
    if subscription.snapshot.is_none() {
        return (
            tr!("Review required"),
            Tone::Warning,
            Some(tr!("Review the saved configuration before monitoring this alert.").to_owned()),
        );
    }

    let (label, tone) = match subscription.state {
        PineAlertState::Paused => (tr!("Paused"), Tone::Neutral),
        PineAlertState::Triggered => (tr!("Triggered"), Tone::Warning),
        PineAlertState::Expired => (tr!("Expired"), Tone::Neutral),
        PineAlertState::ScriptChanged => (tr!("Review required"), Tone::Warning),
        PineAlertState::ScriptDeleted => (tr!("Script deleted"), Tone::Bad),
        PineAlertState::Active => {
            if let Some(failure) = failure {
                let label = match failure {
                    ScriptFailure::Compile(_) => tr!("Script doesn't compile"),
                    ScriptFailure::Runtime(_) => tr!("Script stopped with an error"),
                };
                let error = failure.diagnostic();
                return (
                    label,
                    Tone::Bad,
                    Some(tr!(
                        "Line {line}: {message}",
                        line = error.range.start.line,
                        message = error.message
                    )),
                );
            }
            return match data {
                Some(PineAlertDataStatus::Ready) => (tr!("Active"), Tone::Good, None),
                Some(PineAlertDataStatus::Stale(error)) => (
                    tr!("Stale"),
                    Tone::Warning,
                    Some(provider_message::message(error)),
                ),
                Some(PineAlertDataStatus::Unavailable(error)) => (
                    tr!("Market data unavailable"),
                    Tone::Bad,
                    error.as_ref().map(provider_message::message),
                ),
                Some(PineAlertDataStatus::Loading) => {
                    (tr!("Loading market data…"), Tone::Neutral, None)
                }
                None => (tr!("Waiting for data"), Tone::Warning, None),
            };
        }
    };
    (label, tone, None)
}

pub(super) fn market_parts(symbol_key: &str) -> (Option<DataSource>, String, SessionMode) {
    let (plain, session) = session_choice::split(symbol_key);
    match venue::resolve(plain, api_keys::stock_source()) {
        Some((source, ticker)) => (Some(source), ticker, session),
        None => (
            None,
            plain
                .split_once(':')
                .map_or(plain, |(_, ticker)| ticker)
                .to_owned(),
            session,
        ),
    }
}

pub(super) fn market_detail(symbol: &str, timeframe: &str, session: SessionMode) -> String {
    if session.is_regular() {
        format!("{symbol} · {timeframe}")
    } else {
        format!(
            "{symbol} · {timeframe} · {}",
            crate::model::labels::session_name(session)
        )
    }
}

impl ScriptAlertRow {
    pub fn from_subscription(
        subscription: &PineAlertSubscription,
        data: Option<&PineAlertDataStatus>,
        failure: Option<&ScriptFailure>,
    ) -> Self {
        let (status, tone, problem) = status_of(subscription, data, failure);
        let (source, symbol, session) = market_parts(&subscription.symbol_key);
        let name = subscription
            .snapshot
            .as_ref()
            .map(|snapshot| &snapshot.name)
            .filter(|name| !name.is_empty())
            .unwrap_or(&subscription.script_name);
        Self {
            id: subscription.id,
            name: name.clone(),
            script_name: subscription.script_name.clone(),
            symbol_key: subscription.symbol_key.clone(),
            symbol,
            source,
            timeframe: subscription.timeframe.clone(),
            session,
            note: subscription.note.clone(),
            condition: subscription
                .snapshot
                .as_ref()
                .map(|snapshot| match snapshot.selector {
                    PineAlertSelector::AnyAlertCall => tr!("Any alert() function call").to_owned(),
                    PineAlertSelector::LegacyAll => tr!("All script alerts (legacy)").to_owned(),
                    PineAlertSelector::Condition(_) => snapshot
                        .condition_title
                        .as_deref()
                        .unwrap_or(tr!("Condition"))
                        .to_owned(),
                }),
            problem,
            webhook_count: subscription.webhook_endpoint_ids.len(),
            status,
            tone,
            state: subscription.state,
            revision: subscription
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.revision),
            has_saved_script: subscription.script_id.is_some(),
            created_at_ms: subscription.created_at_ms,
        }
    }

    pub(super) fn needs_review(&self) -> bool {
        self.revision.is_none()
    }

    pub(super) fn matches_search(&self, search: &str) -> bool {
        let search = search.trim().to_lowercase();
        [
            self.name.as_str(),
            self.script_name.as_str(),
            self.symbol_key.as_str(),
            self.note.as_str(),
            self.condition.as_deref().unwrap_or_default(),
        ]
        .iter()
        .any(|value| value.to_lowercase().contains(&search))
    }

    fn detail(&self) -> String {
        let market = market_detail(&self.symbol, &self.timeframe, self.session);
        let mut detail = if self.name == self.script_name {
            market
        } else {
            format!("{} · {market}", self.script_name)
        };
        if let Some(condition) = &self.condition {
            detail = format!("{detail} · {condition}");
        }
        if let Some(problem) = &self.problem {
            return format!("{detail} · {problem}");
        }
        if !self.note.is_empty() {
            detail = format!("{detail} · {}", self.note);
        }
        match self.webhook_count {
            0 => detail,
            n => tr_n!(
                n,
                "{base} · {count} webhook",
                "{base} · {count} webhooks",
                base = detail
            ),
        }
    }
}

fn toggle_title(row: &ScriptAlertRow) -> &'static str {
    if row.needs_review() {
        return tr!("Review…");
    }
    match row.state {
        PineAlertState::Active => tr!("Pause"),
        PineAlertState::Triggered => tr!("Re-enable"),
        _ => tr!("Resume"),
    }
}

fn menu(
    ui: &mut egui::Ui,
    state: &mut AlertCenterState,
    row: &ScriptAlertRow,
    actions: &mut Vec<AlertCenterAction>,
) {
    let active = row.state == PineAlertState::Active && !row.needs_review();
    if kit::menu_item(ui, Icon::Pencil, tr!("Edit…"), !row.needs_review(), false) {
        actions.push(AlertCenterAction::EditScript(row.id));
        ui.close();
    }
    if kit::menu_item(
        ui,
        if active {
            Icon::PauseFill
        } else {
            Icon::PlayFill
        },
        toggle_title(row),
        true,
        false,
    ) {
        actions.push(AlertCenterAction::ToggleScript(row.id, row.revision));
        ui.close();
    }
    if kit::menu_item(
        ui,
        Icon::CopyDoc,
        tr!("Duplicate"),
        !row.needs_review(),
        false,
    ) {
        actions.push(AlertCenterAction::DuplicateScript(row.id));
        ui.close();
    }
    if kit::menu_item(
        ui,
        Icon::ArrowUpRightSquare,
        tr!("Update Script…"),
        row.has_saved_script,
        false,
    ) {
        actions.push(AlertCenterAction::UpdateScript(row.id));
        ui.close();
    }
    if kit::menu_item(
        ui,
        Icon::ChartLine,
        tr!("Open Chart"),
        row.source.is_some(),
        false,
    ) {
        actions.push(AlertCenterAction::OpenScriptChart(row.id));
        ui.close();
    }
    kit::menu_separator(ui);
    if kit::menu_item(ui, Icon::Trash, tr!("Delete…"), true, true) {
        state.confirm_script_delete(row.id);
        ui.close();
    }
}

pub(super) fn card(
    ui: &mut egui::Ui,
    state: &mut AlertCenterState,
    row: &ScriptAlertRow,
    last_fired_ms: Option<i64>,
    now_ms: i64,
    actions: &mut Vec<AlertCenterAction>,
) {
    let (rect, response) = center::card(ui, Id::unique(("script-alert-card", row.id)));
    let center_y = rect.center().y;
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    if row.state != PineAlertState::Active || row.needs_review() {
        inner.multiply_opacity(0.7);
    }
    let ui = &mut inner;

    let icon = center::icon_rect(rect);
    paint_icon(ui, icon, row.source);
    let more = Rect::from_min_size(
        Pos2::new(rect.right() - 14.0 - 26.0, center_y - 13.0),
        Vec2::splat(26.0),
    );
    let labels = [
        tr!("Edit…"),
        toggle_title(row),
        tr!("Duplicate"),
        tr!("Update Script…"),
        tr!("Open Chart"),
        tr!("Delete…"),
    ];
    center::more_button(
        ui,
        more,
        Id::unique(("script-alert-more", row.id)),
        &labels,
        |ui| menu(ui, state, row, actions),
    );
    let status_right = more.left() - 8.0;
    let status_y = if last_fired_ms.is_some() {
        center_y - 9.0
    } else {
        center_y
    };
    let badge = kit::paint_status_badge(ui, status_right, status_y, row.status, row.tone);
    let mut status_left = badge.left();
    if let Some(at) = last_fired_ms {
        let caption = kit::galley(
            ui,
            &tr!("Fired {time}", time = relative_time(now_ms, at)),
            kit::size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_secondary(),
            f32::INFINITY,
        );
        let at = Pos2::new(status_right - caption.size().x, badge.bottom() + 2.0);
        ui.painter().galley(at, caption, theme::text_secondary());
        status_left = status_left.min(at.x);
    }
    if let Some(problem) = &row.problem {
        ui.interact(
            badge,
            Id::unique(("script-alert-problem", row.id)),
            Sense::hover(),
        )
        .on_hover_text(problem);
    }

    let detail = row.detail();
    let identity_left = icon.right() + 15.0;
    let identity_right = status_left - 12.0;
    center::identity(
        ui,
        rect,
        identity_left,
        identity_right,
        &row.name,
        &detail,
        |_, _, _| 0.0,
    );
    ui.interact(
        Rect::from_min_max(
            Pos2::new(identity_left, rect.top()),
            Pos2::new(identity_right, rect.bottom()),
        ),
        Id::unique(("script-alert-details", row.id)),
        Sense::hover(),
    )
    .on_hover_text(&detail);
    if response.double_clicked() {
        actions.push(AlertCenterAction::EditScript(row.id));
    }
    let response = accessibility::label(
        response,
        format!("{} · {} · {}", row.name, row.status, detail),
    );
    let rows = labels.map(|label| (label, None));
    kit::fitted_context_menu(ui, &response, &rows, |ui| menu(ui, state, row, actions));
}

pub(super) fn paint_icon(ui: &egui::Ui, icon: Rect, source: Option<DataSource>) {
    icons::paint(
        ui.painter(),
        Rect::from_center_size(icon.center(), Vec2::splat(18.0)),
        Icon::AngleBrackets,
        theme::text_secondary(),
    );
    if let Some(source) = source {
        kit::source_badge(ui, icon, source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_key_preserves_the_venue_and_session() {
        let (source, symbol, session) = market_parts("BINANCE:BTCUSDT@extended");
        assert_eq!(source, Some(DataSource::Binance));
        assert_eq!(symbol, "BTCUSDT");
        assert!(!session.is_regular());
    }
}
