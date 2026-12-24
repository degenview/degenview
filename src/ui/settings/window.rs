//! The app's Settings window: a sidebar of badge-and-title rows beside the selected page —
//! Appearance, Graphics, Alpaca, Oanda, CoinMarketCap, Data Sources, Notifications (how alerts are delivered, and the
//! background agent's health), Webhooks, Storage (the cache) and About.
//!
//! A pure view: it reads settings values and returns `SettingsAction`s for the host.

use crate::i18n::{tr, tr_n};
use crate::model::alert::{
    AlertNotificationPermission, AlertNotificationSettings, AlertRuntimeHealth, AlertServiceState,
};
use crate::model::labels;
use crate::model::mcp::McpAction;
use crate::platform;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{Tone, time_text::relative_time};
use crate::ui::settings::ai::AiSettingsInput;
use crate::ui::settings::api_keys;
use crate::ui::settings::forms::{FormAction, FormInputs, KeyForms};
use crate::ui::settings::mcp::{self, McpSettingsInput, McpSettingsState};
use crate::ui::settings::storage::{self, StorageAction, StorageState};
use crate::ui::settings::tiingo::{self, TiingoAction, TiingoState};
use crate::ui::webhook::settings::{
    self, WebhookSettingsAction, WebhookSettingsInput, WebhookSettingsState,
};
use crate::ui::{kit, settings::card, theme};
use degenview_market_core::Listing;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};

pub const SIDEBAR_WIDTH: f32 = 224.0;
/// The Settings window: the sidebar and a 616-point page.
pub const WINDOW_SIZE: Vec2 = Vec2::new(840.0, 660.0);
/// The smallest the window can be made: tall enough for every sidebar row.
pub const MIN_SIZE: Vec2 = Vec2::new(520.0, 650.0);

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum SettingsSection {
    #[default]
    Appearance,
    PineStudio,
    Graphics,
    Alpaca,
    Oanda,
    Tiingo,
    TwelveData,
    Bitpanda,
    Ibkr,
    MetaTrader,
    Brokers,
    CoinMarketCap,
    SecEdgar,
    DataSources,
    Ai,
    Notifications,
    Webhooks,
    Snapshots,
    Mcp,
    Sync,
    Network,
    Storage,
    About,
}

impl SettingsSection {
    pub const ALL: [Self; 23] = [
        Self::Appearance,
        Self::PineStudio,
        Self::Graphics,
        Self::Alpaca,
        Self::Oanda,
        Self::Tiingo,
        Self::TwelveData,
        Self::Bitpanda,
        Self::Ibkr,
        Self::MetaTrader,
        Self::Brokers,
        Self::CoinMarketCap,
        Self::SecEdgar,
        Self::DataSources,
        Self::Ai,
        Self::Notifications,
        Self::Webhooks,
        Self::Snapshots,
        Self::Mcp,
        Self::Sync,
        Self::Network,
        Self::Storage,
        Self::About,
    ];

    /// The sections this build shows. iCloud Sync and MetaTrader 5 only exist where they can
    /// work.
    pub fn visible() -> impl Iterator<Item = Self> {
        Self::ALL.into_iter().filter(|section| match section {
            Self::Sync => crate::platform::has_icloud_sync(),
            Self::MetaTrader => crate::platform::reads_metatrader(),
            _ => true,
        })
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Appearance => tr!("Appearance"),
            Self::Graphics => tr!("Graphics"),
            Self::PineStudio => tr!("Pine Studio"),
            Self::Alpaca => "Alpaca",
            Self::Oanda => "Oanda",
            Self::Tiingo => "Tiingo",
            Self::TwelveData => "Twelve Data",
            Self::Bitpanda => "Bitpanda",
            Self::Ibkr => "Interactive Brokers",
            Self::MetaTrader => "MetaTrader 5",
            Self::Brokers => tr!("Brokers"),
            Self::CoinMarketCap => "CoinMarketCap",
            Self::SecEdgar => "SEC EDGAR",
            Self::DataSources => tr!("Data Sources"),
            Self::Ai => tr!("AI Assistant"),
            Self::Notifications => tr!("Notifications"),
            Self::Webhooks => tr!("Webhooks"),
            Self::Snapshots => tr!("Snapshots"),
            Self::Network => tr!("Network"),
            Self::Storage => tr!("Storage"),
            Self::Mcp => tr!("MCP Server"),
            Self::Sync => tr!("iCloud Sync"),
            Self::About => tr!("About"),
        }
    }

    /// The sidebar badge colour, as in the system Settings app.
    pub fn tint(self) -> Color32 {
        match self {
            Self::Appearance => Color32::from_rgb(94, 92, 230),
            Self::Graphics => Color32::from_rgb(255, 149, 0),
            Self::PineStudio => Color32::from_rgb(172, 142, 104),
            Self::Alpaca => Color32::from_rgb(255, 159, 10),
            Self::Oanda => Color32::from_rgb(0, 166, 81),
            Self::Tiingo => Color32::from_rgb(88, 86, 214),
            Self::TwelveData => Color32::from_rgb(27, 142, 110),
            Self::Bitpanda => Color32::from_rgb(39, 174, 96),
            Self::Ibkr => Color32::from_rgb(217, 18, 34),
            Self::MetaTrader => Color32::from_rgb(212, 175, 55),
            Self::Brokers => Color32::from_rgb(255, 112, 67),
            Self::CoinMarketCap => Color32::from_rgb(10, 132, 255),
            Self::SecEdgar => Color32::from_rgb(125, 150, 185),
            Self::DataSources => Color32::from_rgb(0, 199, 190),
            Self::Ai => Color32::from_rgb(255, 214, 10),
            Self::Notifications => Color32::from_rgb(48, 209, 88),
            Self::Webhooks => Color32::from_rgb(48, 176, 199),
            Self::Snapshots => Color32::from_rgb(76, 201, 98),
            Self::Network => Color32::from_rgb(90, 200, 250),
            Self::Storage => Color32::from_rgb(52, 199, 89),
            Self::Mcp => Color32::from_rgb(191, 90, 242),
            Self::Sync => Color32::from_rgb(64, 156, 255),
            Self::About => Color32::from_rgb(142, 142, 147),
        }
    }

    /// A stable name for the section, which its widgets' ids are made from.
    pub fn key(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Graphics => "graphics",
            Self::PineStudio => "pinestudio",
            Self::Alpaca => "alpaca",
            Self::Oanda => "oanda",
            Self::Tiingo => "tiingo",
            Self::TwelveData => "twelvedata",
            Self::Bitpanda => "bitpanda",
            Self::Ibkr => "ibkr",
            Self::MetaTrader => "metatrader",
            Self::Brokers => "brokers",
            Self::CoinMarketCap => "coinmarketcap",
            Self::SecEdgar => "secedgar",
            Self::DataSources => "data-sources",
            Self::Ai => "ai",
            Self::Notifications => "notifications",
            Self::Webhooks => "webhooks",
            Self::Snapshots => "snapshots",
            Self::Network => "network",
            Self::Storage => "storage",
            Self::Mcp => "mcp",
            Self::Sync => "icloud",
            Self::About => "about",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingsAction {
    Webhook(WebhookSettingsAction),
    /// A request from the Storage page: read the cache sizes, or clear the cache.
    Storage(StorageAction),
    OpenBackup,
    /// A request from the Tiingo page about the history kept on this computer.
    Tiingo(TiingoAction),
    /// The MetaTrader 5 page changed something.
    MetaTrader(crate::ui::settings::metatrader::MetaTraderAction),
    /// The Data Sources page asked for something.
    DataSources(crate::ui::settings::data_sources::Action),
    /// A tab title style on the Appearance page was picked (or restored to the default).
    SetTabTitleStyle(crate::model::tab::title::TabTitleStyle),
    /// A language on the Appearance page was picked; it applies at the next start.
    SetLanguage(crate::i18n::Preference),
    /// A chart time zone on the Appearance page was picked.
    SetChartTimezone(crate::model::timezone::ChartTimezone),
    /// What a market's change is measured from, picked on the Appearance page.
    SetDailyChange(crate::model::watchlist::daily_change::DailyChange),
    /// The language prompt's Restart Now: quit and open the app again.
    Restart,
    /// A switch on the Notifications page changed: the whole new settings value.
    UpdateNotifications(AlertNotificationSettings),
    /// The paper-trading card on the Notifications page changed.
    SetPaperPrefs(crate::model::paper::prefs::PaperPrefs),
    RetryRegistration,
    OpenLoginItems,
    OpenNotificationSettings,
    /// The Snapshots page changed something about sharing or the images.
    Snapshots(crate::ui::settings::snapshots::SnapshotsAction),
    /// The MCP Server page asked the MCP host to change something.
    Mcp(McpAction),
    /// Doji's source was switched on the AI Assistant page.
    /// A key or address form (AI Assistant, SEC EDGAR) asked for something.
    Form(FormAction),
    /// The Network page changed the proxy.
    Network(crate::ui::settings::network::NetworkAction),
    /// The Graphics page changed how frames are presented or which backend to start with.
    Graphics(crate::ui::settings::graphics::GraphicsAction),
    /// An update was swapped in and a helper will reopen the app: quit now.
    QuitForUpdate,
    /// The About page's Setup Assistant row: open the assistant.
    OpenSetupAssistant,
    /// The About page chose which releases updates offer.
    SetUpdateChannel(crate::service::update::check::Channel),
}

pub struct SettingsInput<'a> {
    pub notifications: &'a AlertNotificationSettings,
    pub health: &'a AlertRuntimeHealth,
    pub webhooks: WebhookSettingsInput<'a>,
    pub mcp: McpSettingsInput<'a>,
    /// Where Doji's answers come from; `None` where Claude Code cannot be run.
    pub doji: Option<crate::ui::settings::ai::DojiEngine>,
    pub snapshots: crate::ui::settings::snapshots::SnapshotsInput<'a>,
    pub data_sources: &'a crate::ui::settings::data_sources::Input,
    pub metatrader: crate::ui::settings::metatrader::MetaTraderInput,
    pub network: crate::ui::settings::network::NetworkInput<'a>,
    pub graphics: crate::ui::settings::graphics::GraphicsInput<'a>,
    pub updates: &'a crate::host::update::UpdateHost,
    pub sync: &'a crate::host::sync::SyncHost,
    pub trading_hub: &'a std::sync::Arc<crate::host::trading::TradingHub>,
    pub editor_themes: &'a crate::host::editor_theme::EditorThemeHost,
    pub app_themes: &'a crate::host::app_theme::AppThemeHost,
    pub tab_title_style: crate::model::tab::title::TabTitleStyle,
    /// The language the next start uses: the saved choice.
    pub language: crate::i18n::Preference,
    pub now_ms: i64,
}

#[derive(Default)]
pub struct SettingsState {
    pub section: SettingsSection,
    pub webhooks: WebhookSettingsState,
    pub brokers: crate::ui::settings::brokers::BrokersState,
    pub network: crate::ui::settings::network::NetworkState,
    pub graphics: crate::ui::settings::graphics::GraphicsState,
    pub storage: StorageState,
    pub tiingo: TiingoState,
    pub data_sources: crate::ui::settings::data_sources::State,
    pub mcp: McpSettingsState,
    pub snapshots: crate::ui::settings::snapshots::SnapshotsState,
    pub app_themes: crate::ui::settings::app_themes::State,
    pub pine_studio: crate::ui::settings::pine_studio::PineStudioState,
    /// The question "restart to change the language?" is waiting for an answer.
    pub restart_prompt: bool,
}

// MARK: Pure labels

/// The background agent's state in words.
pub fn service_label(state: AlertServiceState) -> &'static str {
    match state {
        AlertServiceState::Enabled => tr!("Running in background"),
        AlertServiceState::RequiresApproval => tr!("Needs approval in Login Items"),
        AlertServiceState::Disabled => tr!("Foreground only"),
        AlertServiceState::NotFound => tr!("Agent not embedded"),
        AlertServiceState::Failed => tr!("Registration failed"),
        AlertServiceState::Unavailable => tr!("Unavailable"),
    }
}

pub fn service_tone(state: AlertServiceState) -> Tone {
    match state {
        AlertServiceState::Enabled => Tone::Good,
        AlertServiceState::RequiresApproval => Tone::Warning,
        AlertServiceState::Failed | AlertServiceState::NotFound => Tone::Bad,
        AlertServiceState::Disabled | AlertServiceState::Unavailable => Tone::Neutral,
    }
}

pub fn permission_label(permission: AlertNotificationPermission) -> &'static str {
    match permission {
        AlertNotificationPermission::Authorized => tr!("Authorized"),
        AlertNotificationPermission::Provisional => tr!("Provisional"),
        AlertNotificationPermission::Ephemeral => tr!("Ephemeral"),
        AlertNotificationPermission::Denied => tr!("Denied"),
        AlertNotificationPermission::NotDetermined => tr!("Not requested"),
        AlertNotificationPermission::Unknown => tr!("Unknown"),
    }
}

pub fn permission_tone(permission: AlertNotificationPermission) -> Tone {
    match permission {
        AlertNotificationPermission::Authorized
        | AlertNotificationPermission::Provisional
        | AlertNotificationPermission::Ephemeral => Tone::Good,
        AlertNotificationPermission::Denied => Tone::Bad,
        AlertNotificationPermission::NotDetermined | AlertNotificationPermission::Unknown => {
            Tone::Neutral
        }
    }
}

/// A provider's line: its last error, or whether data has arrived yet.
pub fn provider_label(last_error: Option<&str>, has_quote: bool) -> String {
    match last_error {
        Some(error) => error.to_owned(),
        None if has_quote => tr!("Healthy").to_owned(),
        None => tr!("Waiting for data").to_owned(),
    }
}

/// "3 unreconciled data gaps".
pub fn gaps_title(count: usize) -> String {
    tr_n!(
        count,
        "{count} unreconciled data gap",
        "{count} unreconciled data gaps"
    )
}

/// One switch on the Notifications page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotificationSwitch {
    Delivery,
    Sound,
    InAppBanners,
    MacosNotifications,
}

impl NotificationSwitch {
    pub const ALL: [Self; 4] = [
        Self::Delivery,
        Self::Sound,
        Self::InAppBanners,
        Self::MacosNotifications,
    ];

    /// The switches this platform can honour: macOS Notifications exists only on macOS.
    pub fn available() -> impl Iterator<Item = Self> {
        Self::ALL.into_iter().filter(|switch| {
            *switch != Self::MacosNotifications || platform::has_desktop_notifications()
        })
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Delivery => tr!("Price Alert Delivery"),
            Self::Sound => tr!("Sound"),
            Self::InAppBanners => tr!("In-App Banners"),
            Self::MacosNotifications => platform::desktop_notifications_title(),
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Delivery => {
                tr!("Evaluate armed alerts and deliver them when their conditions are met.")
            }
            Self::Sound => tr!("Play an alert sound when a notification is delivered."),
            Self::InAppBanners => tr!("Show alerts inside DegenView while the app is open."),
            Self::MacosNotifications => platform::desktop_notifications_hint(),
        }
    }

    pub fn get(self, settings: &AlertNotificationSettings) -> bool {
        match self {
            Self::Delivery => settings.delivery_enabled,
            Self::Sound => settings.sound_enabled,
            Self::InAppBanners => settings.in_app_banners_enabled,
            Self::MacosNotifications => settings.macos_notifications_enabled,
        }
    }

    /// The settings with this switch set; everything else is untouched.
    pub fn set(
        self,
        settings: &AlertNotificationSettings,
        value: bool,
    ) -> AlertNotificationSettings {
        let mut updated = settings.clone();
        match self {
            Self::Delivery => updated.delivery_enabled = value,
            Self::Sound => updated.sound_enabled = value,
            Self::InAppBanners => updated.in_app_banners_enabled = value,
            Self::MacosNotifications => updated.macos_notifications_enabled = value,
        }
        updated
    }
}

// MARK: View

pub(in crate::ui) const INSET: f32 = 24.0;

impl SettingsSection {
    pub(in crate::ui) fn icon(self) -> Icon {
        match self {
            Self::Appearance => Icon::Paintbrush,
            Self::Graphics => Icon::GraphicsCard,
            Self::PineStudio => Icon::AngleBrackets,
            Self::Alpaca => Icon::AlpacaMark,
            Self::Oanda => Icon::OandaMark,
            Self::Tiingo => Icon::TiingoMark,
            Self::TwelveData => Icon::TwelveDataMark,
            Self::Bitpanda => Icon::BitpandaMark,
            Self::Ibkr => Icon::IbkrMark,
            Self::MetaTrader => Icon::BarChart,
            Self::Brokers => Icon::ArrowLeftRight,
            Self::CoinMarketCap => Icon::CoinMarketCapMark,
            Self::SecEdgar => Icon::SecEdgarMark,
            Self::DataSources => Icon::DocText,
            Self::Ai => Icon::Doji,
            Self::Notifications => Icon::BellBadge,
            Self::Webhooks => Icon::ArrowUpRightSquare,
            Self::Snapshots => Icon::Camera,
            Self::Network => Icon::Globe,
            Self::Storage => Icon::Layers,
            Self::Mcp => Icon::LockFill,
            Self::Sync => Icon::Cycle,
            Self::About => Icon::InfoCircle,
        }
    }
}

/// A status line in a page's body: the icon, then the message, wrapped to the page.
pub(in crate::ui) fn status_message(ui: &mut egui::Ui, text: &str, is_error: bool) {
    let color = if is_error { kit::RED } else { kit::GREEN };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = STATUS_GAP;
        icons::inline(
            ui,
            if is_error {
                Icon::TriangleFill
            } else {
                Icon::CheckCircleFill
            },
            STATUS_ICON,
            color,
        );
        ui.add(egui::Label::new(status_text(text, color)).wrap());
    });
}

const STATUS_ICON: f32 = 12.0;
const STATUS_GAP: f32 = 6.0;

fn status_text(text: &str, color: egui::Color32) -> egui::RichText {
    kit::text(text, kit::size::CAPTION + 0.5, kit::REGULAR, color)
}

/// How tall [`status_message`] is where it has `width`, for a layout that makes room for it first.
pub(in crate::ui) fn status_message_height(ui: &egui::Ui, text: &str, width: f32) -> f32 {
    egui::WidgetText::from(status_text(text, kit::RED))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Wrap),
            width - STATUS_ICON - STATUS_GAP,
            egui::FontSelection::Default,
        )
        .size()
        .y
        .max(STATUS_ICON)
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut SettingsState,
    forms: &mut KeyForms,
    input: &SettingsInput,
    form_inputs: &FormInputs,
) -> Vec<SettingsAction> {
    let mut actions = Vec::new();
    let full = ui.ctx().content_rect();
    ui.ctx()
        .layer_painter(egui::LayerId::background())
        .rect_filled(full, 0.0, kit::window());
    let sidebar_rect = Rect::from_min_size(full.min, Vec2::new(SIDEBAR_WIDTH, full.height()));
    ui.painter()
        .rect_filled(sidebar_rect, 0.0, theme::background());
    ui.painter().vline(
        sidebar_rect.right() + 0.5,
        full.y_range(),
        Stroke::new(1.0, theme::separator()),
    );
    let mut side = ui.new_child(egui::UiBuilder::new().max_rect(sidebar_rect));
    sidebar(&mut side, state);

    let content = Rect::from_min_max(Pos2::new(sidebar_rect.right() + 1.0, full.top()), full.max);
    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(content));
    let section = state.section;
    if section != SettingsSection::Storage {
        // Coming back to the page reads the sizes again.
        state.storage.leave();
    }
    if section != SettingsSection::Tiingo {
        state.tiingo.leave();
    }
    if section != SettingsSection::Appearance {
        state.app_themes.leave();
    }
    if section != SettingsSection::PineStudio {
        // Coming back to the page starts at the themes, not in the middle of an edit.
        state.pine_studio.leave();
    }
    match section {
        SettingsSection::Appearance => {
            crate::ui::settings::app_themes::page(
                &mut page,
                section,
                &mut state.app_themes,
                input.app_themes,
                |ui| {
                    if let Some(style) =
                        crate::ui::settings::appearance::tabs(ui, input.tab_title_style)
                    {
                        actions.push(SettingsAction::SetTabTitleStyle(style));
                    }
                    if let Some(language) =
                        crate::ui::settings::appearance::language(ui, input.language)
                    {
                        actions.push(SettingsAction::SetLanguage(language));
                        // Going back to the language in use asks nothing.
                        state.restart_prompt = language != crate::i18n::preference();
                    }
                    if let Some(timezone) = crate::ui::settings::appearance::timezone(
                        ui,
                        crate::model::timezone::active_timezone(),
                    ) {
                        actions.push(SettingsAction::SetChartTimezone(timezone));
                    }
                    if let Some(choice) = crate::ui::settings::appearance::daily_change(
                        ui,
                        crate::model::watchlist::daily_change::active(),
                    ) {
                        actions.push(SettingsAction::SetDailyChange(choice));
                    }
                },
            );
        }
        SettingsSection::Graphics => {
            let mut graphics_actions = Vec::new();
            page_shell(
                &mut page,
                section,
                tr!("If the mouse feels sticky inside DegenView, try turning VSync off."),
                |ui| {
                    crate::ui::settings::graphics::body(
                        ui,
                        &mut state.graphics,
                        &input.graphics,
                        &mut graphics_actions,
                    )
                },
            );
            actions.extend(graphics_actions.into_iter().map(SettingsAction::Graphics));
        }
        SettingsSection::PineStudio => {
            crate::ui::settings::pine_studio::page(
                &mut page,
                section,
                &mut state.pine_studio,
                input.editor_themes,
            );
        }
        SettingsSection::Alpaca => {
            page_shell(
                &mut page,
                section,
                tr!("Connect Alpaca to chart US stocks and ETFs in DegenView."),
                |ui| api_keys::alpaca_body(ui, &mut forms.api_keys),
            );
        }
        SettingsSection::Oanda => {
            page_shell(
                &mut page,
                section,
                tr!("Connect Oanda to chart forex, metals and index CFDs in DegenView."),
                |ui| api_keys::oanda_body(ui, &mut forms.api_keys),
            );
        }
        SettingsSection::Tiingo => {
            let mut tiingo_actions = Vec::new();
            page_shell(
                &mut page,
                section,
                tr!(
                    "Connect Tiingo's free plan to chart forex pairs, metals and index CFDs, with their history kept on this computer."
                ),
                |ui| {
                    api_keys::tiingo_body(ui, &mut forms.api_keys);
                    tiingo::history_body(ui, &mut state.tiingo, &mut tiingo_actions);
                },
            );
            actions.extend(tiingo_actions.into_iter().map(SettingsAction::Tiingo));
        }
        SettingsSection::TwelveData => {
            page_shell(
                &mut page,
                section,
                tr!(
                    "Connect a Twelve Data API key to search and chart US stocks and ETFs, forex pairs, metals and coins. The free plan is enough."
                ),
                |ui| api_keys::twelvedata_body(ui, &mut forms.api_keys),
            );
        }
        SettingsSection::Bitpanda => {
            page_shell(
                &mut page,
                section,
                tr!(
                    "Connect a Bitpanda Fusion API key to search and chart the crypto markets Bitpanda trades."
                ),
                |ui| api_keys::bitpanda_body(ui, &mut forms.api_keys),
            );
        }
        SettingsSection::Ibkr => {
            page_shell(
                &mut page,
                section,
                tr!(
                    "Chart US shares and funds from Trader Workstation or IB Gateway, with the prices your Interactive Brokers account has."
                ),
                |ui| {
                    if let Some(connection) =
                        crate::ui::settings::ibkr::body(ui, &mut forms.ibkr, &form_inputs.ibkr)
                    {
                        actions.push(SettingsAction::Form(FormAction::SetIbkrConnection(
                            connection,
                        )));
                    }
                },
            );
        }
        SettingsSection::Brokers => {
            page_shell(
                &mut page,
                section,
                tr!(
                    "Connect a broker to trade for real from your charts. Paper trading is separate."
                ),
                |ui| {
                    if let Some(prefs) = crate::ui::settings::brokers::body(
                        ui,
                        &mut state.brokers,
                        input.trading_hub,
                    ) {
                        actions.push(SettingsAction::SetPaperPrefs(prefs));
                    }
                },
            );
        }
        SettingsSection::CoinMarketCap => {
            page_shell(
                &mut page,
                section,
                tr!("Market sentiment charts, with optional higher API rate limits."),
                |ui| api_keys::coinmarketcap_body(ui, &mut forms.api_keys),
            );
        }
        SettingsSection::Ai => {
            let mut ai_actions = Vec::new();
            page_shell(
                &mut page,
                section,
                tr!(
                    "Choose the AI behind Doji, with your Claude subscription or your own key, and what it may do on its own."
                ),
                |ui| {
                    crate::ui::settings::ai::body(
                        ui,
                        &mut forms.ai,
                        &AiSettingsInput {
                            prefs: &form_inputs.ai_prefs,
                            doji_always_allow: input.mcp.settings.in_app_always_allow,
                            doji: input.doji.clone(),
                        },
                        &mut ai_actions,
                    )
                },
            );
            actions.extend(ai_actions.into_iter().map(|action| match action {
                // Sealed with the MCP settings, so it goes where those are kept.
                crate::ui::settings::ai::AiAction::SetDojiAlwaysAllow(always) => {
                    SettingsAction::Mcp(crate::model::mcp::McpAction::SetInAppAlwaysAllow(always))
                }
                action => SettingsAction::Form(FormAction::Ai(action)),
            }));
        }
        SettingsSection::SecEdgar => {
            page_shell(
                &mut page,
                section,
                tr!("Load earnings dates and company filings from the SEC."),
                |ui| {
                    if let Some(contact) = crate::ui::settings::sec_edgar::body(
                        ui,
                        &mut forms.sec_edgar,
                        &form_inputs.sec_contact,
                    ) {
                        actions.push(SettingsAction::Form(FormAction::SetSecContact(contact)));
                    }
                },
            );
        }
        SettingsSection::DataSources => {
            let mut data_actions = Vec::new();
            page_shell(
                &mut page,
                section,
                tr!("Chart your own data. Each series is a symbol like CUSTOM:NAME."),
                |ui| {
                    crate::ui::settings::data_sources::body(
                        ui,
                        &mut state.data_sources,
                        input.data_sources,
                        &mut data_actions,
                    )
                },
            );
            actions.extend(data_actions.into_iter().map(SettingsAction::DataSources));
        }
        SettingsSection::MetaTrader => {
            let mut metatrader_actions = Vec::new();
            page_shell(
                &mut page,
                section,
                tr!("Live prices and history from MetaTrader 5 on this computer."),
                |ui| {
                    crate::ui::settings::metatrader::body(
                        ui,
                        &input.metatrader,
                        &mut metatrader_actions,
                    )
                },
            );
            actions.extend(
                metatrader_actions
                    .into_iter()
                    .map(SettingsAction::MetaTrader),
            );
        }
        SettingsSection::Network => {
            let mut network_actions = Vec::new();
            page_shell(
                &mut page,
                section,
                tr!("Configure the proxy and DNS resolver DegenView uses for network connections."),
                |ui| {
                    crate::ui::settings::network::body(
                        ui,
                        &mut state.network,
                        &input.network,
                        &mut network_actions,
                    )
                },
            );
            actions.extend(network_actions.into_iter().map(SettingsAction::Network));
        }
        SettingsSection::Notifications => {
            page_shell(
                &mut page,
                section,
                tr!("Choose how DegenView delivers price alerts and check on background delivery."),
                |ui| notifications_page(ui, input, &mut actions),
            );
        }
        SettingsSection::Storage => {
            let mut storage_actions = Vec::new();
            page_shell(
                &mut page,
                section,
                tr!("Logos and lookups saved on this computer so they appear instantly."),
                |ui| {
                    card(ui, |ui| {
                        ui.strong(tr!("Portable backup"));
                        ui.label(tr!(
                            "Export or restore an encrypted copy of your settings and workspace."
                        ));
                        if ui.button(tr!("Open backup tools…")).clicked() {
                            actions.push(SettingsAction::OpenBackup);
                        }
                    });
                    ui.add_space(12.0);
                    storage::body(ui, &mut state.storage, &mut storage_actions);
                },
            );
            actions.extend(storage_actions.into_iter().map(SettingsAction::Storage));
        }
        SettingsSection::Mcp => {
            let mut mcp_actions = Vec::new();
            page_shell(&mut page, section, crate::platform::mcp_page_hint(), |ui| {
                mcp::body(ui, &mut state.mcp, &input.mcp, &mut mcp_actions)
            });
            actions.extend(mcp_actions.into_iter().map(SettingsAction::Mcp));
        }
        SettingsSection::Snapshots => {
            let mut snapshot_actions = Vec::new();
            page_shell(
                &mut page,
                section,
                tr!("Share a picture of a chart, and choose what it shows."),
                |ui| {
                    crate::ui::settings::snapshots::body(
                        ui,
                        &mut state.snapshots,
                        &input.snapshots,
                        &mut snapshot_actions,
                    )
                },
            );
            actions.extend(snapshot_actions.into_iter().map(SettingsAction::Snapshots));
        }
        SettingsSection::About => {
            let about = crate::ui::settings::about::show(&mut page, input.updates);
            if about.quit {
                actions.push(SettingsAction::QuitForUpdate);
            }
            if let Some(channel) = about.channel {
                actions.push(SettingsAction::SetUpdateChannel(channel));
            }
            if about.open_setup {
                actions.push(SettingsAction::OpenSetupAssistant);
            }
        }
        SettingsSection::Sync => {
            page_shell(
                &mut page,
                section,
                tr!(
                    "Keep your watchlists, layouts, drawings, templates, scripts, portfolios and paper trading the same on every Mac."
                ),
                |ui| crate::ui::settings::sync::body(ui, input.sync, input.now_ms),
            );
        }
        SettingsSection::Webhooks => {
            let mut webhook_actions = Vec::new();
            page_shell(
                &mut page,
                section,
                tr!(
                    "Send alert messages to external HTTP endpoints, such as a trading bot or a chat channel."
                ),
                |ui| webhook_actions = settings::body(ui, &mut state.webhooks, &input.webhooks),
            );
            actions.extend(webhook_actions.into_iter().map(SettingsAction::Webhook));
        }
    }
    ask_to_restart(ui.ctx(), state, &mut actions);
    actions
}

/// After a language is picked: offers to restart now, since the language applies at the next start.
/// "Later" leaves the choice saved; the language card does not ask again.
fn ask_to_restart(
    ctx: &egui::Context,
    state: &mut SettingsState,
    actions: &mut Vec<SettingsAction>,
) {
    if !state.restart_prompt {
        return;
    }
    let outcome = kit::alert(
        ctx,
        egui::Id::unique("settings-language-restart"),
        &kit::Alert {
            icon: Icon::Cycle,
            tint: kit::ORANGE,
            title: tr!("Restart to change the language?"),
            message: tr!("DegenView will close and reopen."),
            accept: tr!("Restart Now"),
            dismiss: tr!("Later"),
            cautious: false,
        },
    );
    match outcome {
        Some(kit::ConfirmOutcome::Confirmed) => {
            state.restart_prompt = false;
            actions.push(SettingsAction::Restart);
        }
        Some(kit::ConfirmOutcome::Cancelled) => state.restart_prompt = false,
        None => {}
    }
}

/// The rows of icon-and-title sections: flat, the selected one lightly filled.
/// From one sidebar row's top to the next: every section fits the smallest window.
pub(super) const SIDEBAR_ROW: f32 = 29.0;
pub(super) const SIDEBAR_TOP: f32 = 10.0;

fn sidebar(ui: &mut egui::Ui, state: &mut SettingsState) {
    let area = ui.max_rect();
    let mut y = area.top() + SIDEBAR_TOP;
    for section in SettingsSection::visible() {
        let rect = Rect::from_min_size(
            Pos2::new(area.left() + 10.0, y),
            Vec2::new(area.width() - 20.0, SIDEBAR_ROW - 1.0),
        );
        y += SIDEBAR_ROW;
        let response = ui
            .interact(
                rect,
                egui::Id::unique(("settings-section", section.key())),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let response = crate::ui::accessibility::label(response, section.title());
        let selected = state.section == section;
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, 6.0, theme::selected_tint(false));
        } else if response.hovered() {
            painter.rect_filled(rect, 6.0, kit::primary(0.06));
        }
        // A plain icon, no tile or colour behind it: the selected row says which page is open.
        let icon = Rect::from_center_size(
            Pos2::new(rect.left() + 12.0 + 8.0, rect.center().y),
            Vec2::splat(16.0),
        );
        icons::paint(
            painter,
            icon,
            section.icon(),
            if selected {
                theme::text_primary()
            } else {
                theme::text_secondary()
            },
        );
        let title = kit::galley(
            ui,
            section.title(),
            kit::size::BODY,
            if selected { kit::MEDIUM } else { kit::REGULAR },
            theme::text_primary(),
            rect.width() - 52.0,
        );
        ui.painter().galley(
            Pos2::new(icon.right() + 12.0, rect.center().y - title.size().y / 2.0),
            title,
            Color32::WHITE,
        );
        if response.clicked() {
            state.section = section;
        }
    }
}

/// One page: the header (the picture, the title and a line about the page) and the scrolling
/// content. A page has no bar under it: no Save button, because a setting is saved as it is
/// changed, and its other actions sit in the content they act on.
pub(in crate::ui) fn page_shell(
    ui: &mut egui::Ui,
    section: SettingsSection,
    subtitle: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    let body_rect = ui.max_rect();
    let mut body_ui = ui.new_child(egui::UiBuilder::new().max_rect(body_rect));
    egui::ScrollArea::vertical()
        .id_salt(("settings-page", section.key()))
        .auto_shrink([false, false])
        .show(&mut body_ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::same(INSET as i8))
                .show(ui, |ui| {
                    ui.set_width(body_rect.width() - INSET * 2.0 - 8.0);
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                    page_header(ui, section, subtitle);
                    ui.add_space(18.0);
                    body(ui);
                });
        });
}

/// `SheetHeader`, with the section's picture in place of an icon badge: the picture, the page
/// title and its description, which wraps (a longer language takes more lines, and the header
/// grows to fit them).
pub(in crate::ui) fn page_header(ui: &mut egui::Ui, section: SettingsSection, subtitle: &str) {
    let art_size = crate::ui::settings::art::SIZE;
    let left_gap = 16.0;
    let width = ui.available_width() - art_size.x - left_gap;
    let title = kit::galley(
        ui,
        section.title(),
        kit::size::TITLE2 + 3.0,
        kit::SEMIBOLD,
        theme::text_primary(),
        width,
    );
    let detail = kit::paragraph(
        ui,
        subtitle,
        kit::size::SUBHEADLINE + 1.0,
        kit::REGULAR,
        theme::text_secondary(),
        width,
    );
    let text_height = title.size().y + 2.0 + detail.size().y;
    let (row, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), art_size.y.max(text_height)),
        Sense::hover(),
    );
    let art = Rect::from_min_size(
        Pos2::new(row.min.x, row.center().y - art_size.y / 2.0),
        art_size,
    );
    crate::ui::settings::art::paint(ui, art, section);
    let left = art.right() + left_gap;
    let top = row.center().y - text_height / 2.0;
    let title_height = title.size().y;
    ui.painter()
        .galley(Pos2::new(left, top), title, theme::text_primary());
    ui.painter().galley(
        Pos2::new(left, top + title_height + 2.0),
        detail,
        theme::text_secondary(),
    );
}

/// A titled group inside a page: heading, optional description, then its content.
pub(in crate::ui) fn section(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: Option<&str>,
    content: impl FnOnce(&mut egui::Ui),
) {
    ui.label(kit::text(
        title,
        kit::size::HEADLINE,
        kit::BOLD,
        theme::text_primary(),
    ));
    if let Some(subtitle) = subtitle {
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(kit::text(
                subtitle,
                kit::size::SUBHEADLINE + 1.0,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .wrap(),
        );
    }
    ui.add_space(10.0);
    content(ui);
    ui.add_space(18.0);
}

/// The quiet rounded card settings content sits in.
pub(in crate::ui) fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    kit::card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 12.0;
        content(ui);
    });
}

impl NotificationSwitch {
    fn icon(self) -> Icon {
        match self {
            Self::Delivery => Icon::BellBadge,
            Self::Sound => Icon::SpeakerWave,
            Self::InAppBanners => Icon::RectTop,
            Self::MacosNotifications if cfg!(windows) => Icon::Bell,
            Self::MacosNotifications => Icon::MacWindow,
        }
    }
}

fn notifications_page(ui: &mut egui::Ui, input: &SettingsInput, actions: &mut Vec<SettingsAction>) {
    section(ui, tr!("Delivery"), None, |ui| {
        for (index, switch) in NotificationSwitch::available().enumerate() {
            if index > 0 {
                ui.add_space(10.0);
            }
            card::card(
                ui,
                switch.icon(),
                switch.title(),
                Some(switch.hint()),
                |ui| {
                    let mut value = switch.get(input.notifications);
                    if card::switch(ui, &mut value) {
                        actions.push(SettingsAction::UpdateNotifications(
                            switch.set(input.notifications, value),
                        ));
                    }
                },
            );
        }
    });

    section(ui, tr!("Paper trading"), None, |ui| {
        card::card(
            ui,
            Icon::SpeakerWave,
            tr!("Fill sound"),
            Some(tr!("Play a sound when a paper order is filled.")),
            |ui| {
                let prefs = input.trading_hub.paper_prefs();
                let mut value = prefs.fill_sound;
                if card::switch(ui, &mut value) {
                    actions.push(SettingsAction::SetPaperPrefs(
                        crate::model::paper::prefs::PaperPrefs { fill_sound: value },
                    ));
                }
            },
        );
    });

    // The background agent, Login Items and the permission prompt are macOS services.
    if !platform::has_system_notifications() {
        return;
    }
    section(
        ui,
        tr!("Background agent"),
        Some(tr!("Keeps alerts evaluating while DegenView is closed.")),
        |ui| {
            let health = input.health;
            card(ui, |ui| {
                row(ui, tr!("Status"), |ui| {
                    kit::status_badge(
                        ui,
                        service_label(health.service_state),
                        service_tone(health.service_state),
                    );
                });
                kit::divider(ui);
                row(ui, tr!("Notification permission"), |ui| {
                    kit::status_badge(
                        ui,
                        permission_label(health.notification_permission),
                        permission_tone(health.notification_permission),
                    );
                });
                if let Some(heartbeat) = health.heartbeat_ms {
                    kit::divider(ui);
                    row(ui, tr!("Last heartbeat"), |ui| {
                        ui.label(kit::text(
                            relative_time(input.now_ms, heartbeat),
                            kit::size::BODY,
                            kit::REGULAR,
                            theme::text_secondary(),
                        ));
                    });
                }
                for provider in &health.providers {
                    kit::divider(ui);
                    let listing = Listing::new(provider.source, provider.market);
                    row(ui, &labels::listing(listing), |ui| {
                        kit::status_badge(
                            ui,
                            &provider_label(
                                provider.last_error.as_deref(),
                                provider.last_successful_quote_ms.is_some(),
                            ),
                            if provider.last_error.is_none() {
                                Tone::Good
                            } else {
                                Tone::Bad
                            },
                        );
                    });
                }
            });
            if !health.unreconciled_gaps.is_empty() {
                ui.add_space(10.0);
                kit::notice_card(
                    ui,
                    Icon::TriangleFill,
                    kit::ORANGE,
                    &gaps_title(health.unreconciled_gaps.len()),
                    None,
                    None,
                );
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                // Registration and Login Items only mean something once an agent is embedded.
                let has_agent = !matches!(
                    health.service_state,
                    AlertServiceState::NotFound | AlertServiceState::Unavailable
                );
                if has_agent {
                    if kit::push_button(ui, None, tr!("Retry Registration"), true).clicked() {
                        actions.push(SettingsAction::RetryRegistration);
                    }
                    if kit::push_button(ui, None, tr!("Login Items Settings"), true).clicked() {
                        actions.push(SettingsAction::OpenLoginItems);
                    }
                }
                if kit::push_button(ui, None, tr!("Notification Settings"), true).clicked() {
                    actions.push(SettingsAction::OpenNotificationSettings);
                }
            });
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(kit::text(
                    tr!("If the background item is disabled or unavailable, alerts keep evaluating while DegenView is open."),
                    kit::size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
        },
    );
}

pub(in crate::ui) fn row(ui: &mut egui::Ui, title: &str, value: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        ui.label(kit::text(
            title,
            kit::size::SUBHEADLINE + 1.0,
            kit::REGULAR,
            theme::text_primary(),
        ));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), value);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The AI page as the user saw it fail: a provider's paragraph as the Test Connection result.
    /// The paragraph shows as a card, and the page has no bar under it, in both themes.
    #[test]
    fn the_ai_page_shows_a_long_error_as_a_card_and_has_no_bar_under_it() {
        use crate::service::keychain::ai_keys::AiKeyStore;
        use crate::service::llm::models::ModelList;
        use crate::service::llm::prefs::AiPrefs;
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::settings::ai::{self, AiSettingsInput};
        use crate::ui::theme::AppTheme;
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        let failure = crate::service::llm::sample::server_error().report();
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(WINDOW_SIZE - Vec2::new(SIDEBAR_WIDTH, 0.0));
            theme::apply(&screen.ctx, app_theme);
            // A server of the user's own needs no key, so its list can fail without one.
            let prefs = AiPrefs {
                provider: crate::service::llm::ProviderKind::Compatible,
                compatible_base_url: "http://localhost:11434/v1".to_owned(),
                ..AiPrefs::default()
            };
            let mut state = ai::AiSettingsState::default();
            state.load(&prefs);
            state.answer_models(AiKeyStore::shared(), ModelList::Failed(failure.clone()));
            let mut actions = Vec::new();
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    page_shell(&mut page, SettingsSection::Ai, "Choose the AI behind Doji, with your own key, and what it may do on its own.", |ui| {
                        ai::body(ui, &mut state, &AiSettingsInput { prefs: &prefs, doji_always_allow: false, doji: None }, &mut actions)
                    });
                }));
            }
            assert!(
                matches!(state.models(AiKeyStore::shared()), ModelList::Failed(_)),
                "{name}: the list is not asked for again by itself"
            );
            if gallery_dir().is_some() {
                screen.save(&format!("settings-ai-{name}"), last.expect("a frame"));
            }
        }
    }

    /// The AI page with its provider chips and the permission switch, on and off, and the switch
    /// reporting what it was turned to.
    #[test]
    fn the_ai_page_offers_the_providers_and_the_permission_switch() {
        use crate::service::llm::prefs::AiPrefs;
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::settings::ai::{self, AiAction, AiSettingsInput};
        use crate::ui::theme::AppTheme;
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        for (name, always) in [("asks", false), ("always", true)] {
            let mut screen = Screen::new(WINDOW_SIZE - Vec2::new(SIDEBAR_WIDTH, 0.0));
            theme::apply(&screen.ctx, AppTheme::Dark);
            let prefs = AiPrefs {
                provider: crate::service::llm::ProviderKind::DeepSeek,
                ..AiPrefs::default()
            };
            let mut state = ai::AiSettingsState::default();
            let mut actions: Vec<AiAction> = Vec::new();
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    page_shell(&mut page, SettingsSection::Ai, "AI", |ui| {
                        ai::body(
                            ui,
                            &mut state,
                            &AiSettingsInput {
                                prefs: &prefs,
                                doji_always_allow: always,
                                doji: None,
                            },
                            &mut actions,
                        )
                    });
                }));
            }
            let words = Screen::words(last.as_ref().expect("a frame"));
            for word in ["DeepSeek", "Google Gemini"] {
                assert!(words.iter().any(|text| text == word), "{word}: {words:?}");
            }
            assert!(actions.is_empty());
            if gallery_dir().is_some() {
                screen.save(
                    &format!("settings-ai-permissions-{name}"),
                    last.expect("a frame"),
                );
            }
        }
    }

    /// The Appearance page (theme and tab tiles) and the headers of Notifications and Snapshots,
    /// drawn in both themes; with `DEGENVIEW_GALLERY_DIR` set they are written out to look at.
    #[test]
    fn the_appearance_page_and_the_green_headers_draw_in_both_themes() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::AppTheme;
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(WINDOW_SIZE - Vec2::new(SIDEBAR_WIDTH, 0.0));
            theme::apply(&screen.ctx, app_theme);
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    crate::ui::settings::app_themes::page(
                        &mut page,
                        SettingsSection::Appearance,
                        &mut Default::default(),
                        &Default::default(),
                        |ui| {
                            crate::ui::settings::appearance::tabs(
                                ui,
                                crate::model::tab::title::TabTitleStyle::SymbolOnly,
                            );
                        },
                    );
                }));
            }
            if gallery_dir().is_some() {
                screen.save(
                    &format!("settings-appearance-{name}"),
                    last.expect("a frame"),
                );
            }
            for section in [SettingsSection::Notifications, SettingsSection::Snapshots] {
                let mut screen = Screen::new(Vec2::new(420.0, 120.0));
                theme::apply(&screen.ctx, app_theme);
                let mut last = None;
                for _ in 0..3 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        page_header(ui, section, "How alerts are delivered.");
                    }));
                }
                if gallery_dir().is_some() {
                    screen.save(
                        &format!("settings-header-{}-{name}", section.key()),
                        last.expect("a frame"),
                    );
                }
            }
        }
    }

    /// The Appearance page with its language card in `locale`, drawn until it settles: the choice
    /// the language card made (none, nothing is clicked), and the last frame.
    fn draw_appearance_page(
        screen: &mut crate::ui::render_tests::Screen,
        locale: crate::i18n::Locale,
    ) -> (Option<crate::i18n::Preference>, egui::FullOutput) {
        use crate::i18n::{Preference, with_locale};
        let mut chosen = None;
        let mut last = None;
        with_locale(locale, || {
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    crate::ui::settings::app_themes::page(
                        &mut page,
                        SettingsSection::Appearance,
                        &mut Default::default(),
                        &Default::default(),
                        |ui| {
                            crate::ui::settings::appearance::tabs(
                                ui,
                                crate::model::tab::title::TabTitleStyle::Full,
                            );
                            chosen = crate::ui::settings::appearance::language(
                                ui,
                                Preference::Fixed(locale),
                            );
                        },
                    );
                }));
            }
        });
        (chosen, last.expect("a frame"))
    }

    /// The Appearance page in the pseudo-locale, with its language card: every word of it is put
    /// through `tr!`, so none shows without accents and brackets, and the longer text (40% more)
    /// wraps or makes room, and is never cut.
    #[test]
    fn the_appearance_page_draws_in_the_pseudo_locale() {
        use crate::i18n::{Locale, with_locale};
        use crate::ui::render_tests::{Screen, gallery_dir};
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        // Taller than the window, so the language card at the foot of the page is in the picture.
        let mut screen = Screen::new(WINDOW_SIZE - Vec2::new(SIDEBAR_WIDTH, -320.0));
        theme::apply(&screen.ctx, crate::ui::theme::AppTheme::Dark);
        let (chosen, last) = draw_appearance_page(&mut screen, Locale::PSEUDO);
        with_locale(Locale::PSEUDO, || {
            assert!(SettingsSection::Appearance.title().starts_with('['));
        });
        // Nothing was clicked, and nothing was cut.
        assert_eq!(chosen, None);
        assert_eq!(Screen::truncated_text(&last), Vec::<String>::new());
        if gallery_dir().is_some() {
            screen.save("settings-appearance-pseudo", last);
        }
    }

    /// The same page in English shows every word too: the check that finds a label cut in a longer
    /// language also finds one cut in the language the interface is written in.
    #[test]
    fn the_appearance_page_shows_every_word_in_english() {
        use crate::i18n::Locale;
        use crate::ui::render_tests::Screen;
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        let mut screen = Screen::new(WINDOW_SIZE - Vec2::new(SIDEBAR_WIDTH, -320.0));
        theme::apply(&screen.ctx, crate::ui::theme::AppTheme::Dark);
        let (_, last) = draw_appearance_page(&mut screen, Locale::ENGLISH);
        assert_eq!(Screen::truncated_text(&last), Vec::<String>::new());
    }

    /// One frame of the restart question, with `events` arriving in it.
    fn restart_question_frame(
        ctx: &egui::Context,
        state: &mut SettingsState,
        time: f64,
        events: Vec<egui::Event>,
    ) -> Vec<SettingsAction> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(raw, |ui| ask_to_restart(ui.ctx(), state, &mut actions));
        // Nothing paints the textures this frame asked for.
        output.textures_delta.clear();
        actions
    }

    fn key_press(pressed: bool) -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn nothing_is_asked_until_a_language_is_picked() {
        let ctx = egui::Context::default();
        let mut state = SettingsState::default();
        for step in 0..3 {
            assert!(
                restart_question_frame(&ctx, &mut state, f64::from(step) * 0.1, vec![]).is_empty()
            );
        }
        assert!(!state.restart_prompt);
    }

    #[test]
    fn later_closes_the_question_and_asks_for_no_restart() {
        let ctx = egui::Context::default();
        let mut state = SettingsState {
            restart_prompt: true,
            ..SettingsState::default()
        };
        for step in 0..3 {
            let actions = restart_question_frame(&ctx, &mut state, f64::from(step) * 0.1, vec![]);
            assert!(actions.is_empty());
        }
        assert!(state.restart_prompt, "it waits for an answer");
        // Escape dismisses the dialog.
        let mut actions = restart_question_frame(&ctx, &mut state, 0.4, vec![key_press(true)]);
        actions.extend(restart_question_frame(
            &ctx,
            &mut state,
            0.5,
            vec![key_press(false)],
        ));
        assert!(actions.is_empty(), "{actions:?}");
        assert!(!state.restart_prompt);
    }

    #[test]
    fn restart_now_asks_the_host_to_restart() {
        let ctx = egui::Context::default();
        let mut state = SettingsState {
            restart_prompt: true,
            ..SettingsState::default()
        };
        for step in 0..3 {
            restart_question_frame(&ctx, &mut state, f64::from(step) * 0.1, vec![]);
        }
        let enter = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut actions = restart_question_frame(&ctx, &mut state, 0.4, vec![enter(true)]);
        actions.extend(restart_question_frame(
            &ctx,
            &mut state,
            0.5,
            vec![enter(false)],
        ));
        assert!(
            matches!(actions.as_slice(), [SettingsAction::Restart]),
            "{actions:?}"
        );
        assert!(!state.restart_prompt);
    }

    #[test]
    fn sections_have_unique_keys_and_open_on_appearance() {
        let keys: std::collections::HashSet<_> = SettingsSection::ALL
            .iter()
            .map(|section| section.key())
            .collect();
        assert_eq!(keys.len(), SettingsSection::ALL.len());
        // Swift opens Settings on Appearance, first in the sidebar.
        assert_eq!(SettingsSection::default(), SettingsSection::Appearance);
        assert_eq!(SettingsSection::ALL[0], SettingsSection::Appearance);
        assert_eq!(SettingsSection::Webhooks.title(), "Webhooks");
        assert_eq!(SettingsSection::Storage.title(), "Storage");
        // Storage sits before About, which stays last.
        assert_eq!(
            SettingsSection::ALL[SettingsSection::ALL.len() - 1],
            SettingsSection::About
        );
        let tints: std::collections::HashSet<_> = SettingsSection::ALL
            .iter()
            .map(|section| section.tint())
            .collect();
        assert_eq!(
            tints.len(),
            SettingsSection::ALL.len(),
            "each badge is distinct"
        );
        assert_ne!(
            SettingsSection::Notifications.tint(),
            SettingsSection::Webhooks.tint()
        );
    }

    #[test]
    fn provider_lines_say_why_or_that_all_is_well() {
        assert_eq!(provider_label(Some("Rate limited"), true), "Rate limited");
        assert_eq!(provider_label(None, true), "Healthy");
        assert_eq!(provider_label(None, false), "Waiting for data");
        assert_eq!(gaps_title(1), "1 unreconciled data gap");
        assert_eq!(gaps_title(3), "3 unreconciled data gaps");
    }

    #[test]
    fn each_switch_changes_only_its_own_setting() {
        let base = AlertNotificationSettings::default();
        for switch in NotificationSwitch::ALL {
            assert!(switch.get(&base), "{} starts on", switch.title());
            let off = switch.set(&base, false);
            assert!(!switch.get(&off));
            let others_on = NotificationSwitch::ALL
                .iter()
                .filter(|other| **other != switch)
                .all(|other| other.get(&off));
            assert!(
                others_on,
                "turning {} off touched another switch",
                switch.title()
            );
            assert_eq!(switch.set(&off, true), base);
        }
        assert!(NotificationSwitch::Delivery.hint().contains("armed alerts"));
        assert_eq!(
            NotificationSwitch::MacosNotifications.title(),
            if cfg!(windows) {
                "Windows Notifications"
            } else {
                "macOS Notifications"
            }
        );
        assert_eq!(
            NotificationSwitch::available()
                .any(|switch| switch == NotificationSwitch::MacosNotifications),
            platform::has_desktop_notifications()
        );
    }

    /// The AI page with the Claude subscription card: off, on, and not signed in.
    #[test]
    fn the_ai_page_offers_the_claude_subscription() {
        use crate::service::doji::claude::Status;
        use crate::service::llm::prefs::AiPrefs;
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::settings::ai::{self, AiSettingsInput, DojiEngine};
        use crate::ui::theme::AppTheme;
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        let ready = Status::Ready {
            path: "/usr/local/bin/claude".into(),
            version: (2, 1, 332),
        };
        for (name, status, app_theme) in [
            ("off", ready.clone(), AppTheme::Dark),
            ("on", ready, AppTheme::Light),
            ("missing", Status::Missing, AppTheme::Dark),
        ] {
            let mut screen = Screen::new(WINDOW_SIZE - Vec2::new(SIDEBAR_WIDTH, 0.0));
            theme::apply(&screen.ctx, app_theme);
            let prefs = AiPrefs {
                claude_code: name != "off",
                ..AiPrefs::default()
            };
            let mut state = ai::AiSettingsState::default();
            let input = AiSettingsInput {
                prefs: &prefs,
                doji_always_allow: false,
                doji: Some(DojiEngine {
                    status,
                    busy: false,
                }),
            };
            let mut actions = Vec::new();
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    page_shell(&mut page, SettingsSection::Ai, "AI", |ui| {
                        ai::body(ui, &mut state, &input, &mut actions)
                    });
                }));
            }
            let words = Screen::words(last.as_ref().expect("a frame"));
            assert!(words.iter().any(|text| text == "Check Claude Code"));
            assert_eq!(
                words.iter().any(|text| text == "Get Claude Code"),
                name == "missing",
                "{words:?}"
            );
            if gallery_dir().is_some() {
                screen.save(
                    &format!("settings-ai-claude-{name}"),
                    last.expect("a frame"),
                );
            }
        }
    }
}
