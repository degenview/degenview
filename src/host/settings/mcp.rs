//! What Settings ▸ MCP Server shows, copied out of the MCP host. The page draws and asks; the app
//! queues what it asks for on that host (`SettingsHostAction::Mcp`).

use crate::host::mcp::{FreshToken, McpHost};
use crate::mcp::state::McpStatus;
use crate::model::mcp::{McpAuditEntry, McpClient, McpSettings, PermissionSet};
use crate::ui::settings::mcp::McpSettingsInput;
use std::sync::Arc;

pub struct McpView {
    pub status: McpStatus,
    pub settings: McpSettings,
    pub clients: Vec<McpClient>,
    pub global: PermissionSet,
    pub fresh_token: Option<FreshToken>,
    pub load_error: Option<String>,
    pub can_reset: bool,
    pub notice: Option<String>,
    pub activity: Arc<Vec<McpAuditEntry>>,
    pub activity_unreadable: usize,
    pub tls_fingerprint: Option<String>,
}

impl McpView {
    pub fn of(host: &McpHost) -> Self {
        Self {
            status: host.status(),
            settings: host.settings().clone(),
            clients: host.clients(),
            global: host.global_permissions(),
            fresh_token: host.fresh_token().cloned(),
            load_error: host.load_error().map(str::to_owned),
            can_reset: host.can_reset(),
            notice: host.notice().map(str::to_owned),
            activity: host.activity(),
            activity_unreadable: host.activity_unreadable(),
            tls_fingerprint: host.tls_fingerprint().map(str::to_owned),
        }
    }

    pub(super) fn input(&self, now_ms: i64) -> McpSettingsInput<'_> {
        McpSettingsInput {
            status: &self.status,
            settings: &self.settings,
            clients: &self.clients,
            global: &self.global,
            fresh_token: self
                .fresh_token
                .as_ref()
                .map(|fresh| (fresh.client_name.as_str(), fresh.token.as_str())),
            load_error: self.load_error.as_deref(),
            can_reset: self.can_reset,
            notice: self.notice.as_deref(),
            activity: &self.activity,
            activity_unreadable: self.activity_unreadable,
            now_ms,
            utc_offset: crate::model::timezone::effective_offset_secs,
            tls_fingerprint: self.tls_fingerprint.as_deref(),
        }
    }
}
