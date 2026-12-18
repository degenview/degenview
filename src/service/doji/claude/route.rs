//! Where a chat through Claude Code goes. Doji tells the user it goes to Anthropic under their
//! subscription, and Claude Code can be pointed elsewhere: at a gateway or a cloud provider by
//! variables in its environment, or by settings. The user's settings files are left out
//! (`--restricted`), so what remains is what it inherits from the app and what an organisation
//! manages.

use std::path::Path;

/// Kept although they are Claude Code's own: where its sign-in lives, and a subscription token.
const KEPT: [&str; 2] = ["CLAUDE_CONFIG_DIR", "CLAUDE_CODE_OAUTH_TOKEN"];

/// Whether a variable of the app's environment is withheld from `claude`: anything that could send
/// the chat elsewhere or sign it in as something else, and the app's own keys (`DEGENVIEW_…`).
pub fn is_withheld(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    let steers = ["ANTHROPIC_", "CLAUDE_", "DEGENVIEW_"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || matches!(name.as_str(), "USE_LOCAL_OAUTH" | "USE_STAGING_OAUTH");
    steers && !KEPT.contains(&name.as_str())
}

/// Whether a setting of this name moves where Claude Code sends a chat. `claude auth status` says
/// which provider and credential answer, but not at which address.
fn moves_address(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    (name.ends_with("_BASE_URL") && (name.starts_with("ANTHROPIC_") || name.starts_with("CLAUDE_")))
        || matches!(
            name.as_str(),
            "ANTHROPIC_UNIX_SOCKET" | "CLAUDE_CODE_CUSTOM_OAUTH_URL"
        )
}

/// Whether an organisation's managed settings, which apply whatever Doji passes, move the address.
pub fn managed_settings_reroute() -> bool {
    let dir = if cfg!(target_os = "macos") {
        "/Library/Application Support/ClaudeCode"
    } else {
        "/etc/claude-code"
    };
    reroutes(Path::new(dir))
}

fn reroutes(dir: &Path) -> bool {
    let parts = std::fs::read_dir(dir.join("managed-settings.d"))
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|end| end == "json"));
    std::iter::once(dir.join("managed-settings.json"))
        .chain(parts)
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .any(|settings| {
            settings
                .get("env")
                .and_then(|env| env.as_object())
                .is_some_and(|env| env.keys().any(|name| moves_address(name)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_could_steer_a_chat_is_withheld_and_the_sign_in_is_not() {
        for name in [
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_UNIX_SOCKET",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_API_BASE_URL",
            "USE_STAGING_OAUTH",
            "DEGENVIEW_OPENAI_KEY",
        ] {
            assert!(is_withheld(name), "{name}");
        }
        for name in [
            "HOME",
            "PATH",
            "HTTPS_PROXY",
            "NODE_EXTRA_CA_CERTS",
            "CLAUDE_CONFIG_DIR",
            "CLAUDE_CODE_OAUTH_TOKEN",
        ] {
            assert!(!is_withheld(name), "{name}");
        }
    }

    #[test]
    fn managed_settings_that_name_another_address_are_noticed() {
        let dir = std::env::temp_dir().join(format!("doji-managed-{}", std::process::id()));
        let parts = dir.join("managed-settings.d");
        std::fs::create_dir_all(&parts).unwrap();
        let main = dir.join("managed-settings.json");
        std::fs::write(&main, r#"{"env":{"CLAUDE_CODE_ENABLE_TELEMETRY":"1"}}"#).unwrap();
        assert!(!reroutes(&dir));
        std::fs::write(
            parts.join("10-gateway.json"),
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://gateway.example"}}"#,
        )
        .unwrap();
        assert!(reroutes(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
