//! Where a chat through Claude Code goes. Doji tells the user it goes to Anthropic under their
//! subscription, and Claude Code can be pointed elsewhere: at a gateway or a cloud provider by
//! variables in its environment, or by settings. No command of its own says what address it ends
//! up with (`claude auth status` calls a gateway `firstParty`), so every door is shut instead:
//! the app's variables are withheld, the user's settings files are left out (`--restricted`), what
//! an organisation manages on this computer is read for anything that moves the address, and only a
//! personal subscription is accepted ([`degenview_doji::claude::parse_auth_status`]), because an
//! organisation's account can be sent settings from Anthropic's servers that are not here to read.

use serde_json::Value;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// Whether a setting of this name moves where Claude Code sends a chat.
fn moves_address(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    (name.ends_with("_BASE_URL") && (name.starts_with("ANTHROPIC_") || name.starts_with("CLAUDE_")))
        || matches!(
            name.as_str(),
            "ANTHROPIC_UNIX_SOCKET"
                | "ANTHROPIC_CUSTOM_HEADERS"
                | "CLAUDE_CODE_CUSTOM_OAUTH_URL"
                | "CLAUDE_CODE_USE_BEDROCK"
                | "CLAUDE_CODE_USE_VERTEX"
                | "CLAUDE_CODE_USE_FOUNDRY"
                | "CLAUDE_CODE_USE_MANTLE"
                | "CLAUDE_CODE_USE_ANTHROPIC_AWS"
                | "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD"
        )
}

/// Settings outside `env` that send a chat through a gateway, or let a program of the
/// organisation's decide the settings.
const REROUTING_KEYS: [&str; 4] = [
    "policyHelper",
    "forceLoginGatewayUrl",
    "inferenceIdpOidc",
    "gatewayInternalNetworks",
];

/// Whether one managed document moves the address.
fn settings_reroute(settings: &Value) -> bool {
    let env = settings
        .get("env")
        .and_then(Value::as_object)
        .is_some_and(|env| env.keys().any(|name| moves_address(name)));
    env || REROUTING_KEYS.iter().any(|key| settings.get(key).is_some())
        || settings.get("forceLoginMethod").and_then(Value::as_str) == Some("gateway")
}

/// Whether what an organisation manages on this computer, which applies whatever Doji passes,
/// moves the address. What is there and cannot be read counts as moving it.
pub fn managed_settings_reroute() -> bool {
    let dir = if cfg!(target_os = "macos") {
        "/Library/Application Support/ClaudeCode"
    } else {
        "/etc/claude-code"
    };
    reroutes(Path::new(dir), &profiles())
}

/// Where macOS keeps what a configuration profile sets for Claude Code.
fn profiles() -> Vec<PathBuf> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let root = PathBuf::from("/Library/Managed Preferences");
    let user = std::env::var_os("USER")
        .or_else(|| {
            let home = PathBuf::from(std::env::var_os("HOME")?);
            home.file_name().map(ToOwned::to_owned)
        })
        .map(|user| root.join(user));
    std::iter::once(root)
        .chain(user)
        .map(|dir| dir.join("com.anthropic.claudecode.plist"))
        .collect()
}

fn reroutes(dir: &Path, profiles: &[PathBuf]) -> bool {
    let mut files = vec![dir.join("managed-settings.json")];
    match std::fs::read_dir(dir.join("managed-settings.d")) {
        Ok(entries) => {
            for entry in entries {
                let Ok(entry) = entry else { return true };
                let path = entry.path();
                if path.extension().is_some_and(|end| end == "json") {
                    files.push(path);
                }
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return true,
    }
    let in_files = files.iter().any(|path| match std::fs::read(path) {
        Ok(bytes) => document_reroutes(&bytes),
        Err(error) => error.kind() != ErrorKind::NotFound,
    });
    in_files || profiles.iter().any(|path| profile_reroutes(path))
}

fn document_reroutes(json: &[u8]) -> bool {
    serde_json::from_slice(json).map_or(true, |settings| settings_reroute(&settings))
}

/// A configuration profile's property list, read by the system's own converter.
fn profile_reroutes(path: &Path) -> bool {
    match path.try_exists() {
        Ok(false) => return false,
        Ok(true) => {}
        Err(_) => return true,
    }
    let converted = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-", "--"])
        .arg(path)
        .output();
    match converted {
        Ok(out) if out.status.success() => document_reroutes(&out.stdout),
        _ => true,
    }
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

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("doji-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("managed-settings.d")).unwrap();
        dir
    }

    #[test]
    fn managed_settings_that_name_another_address_are_noticed() {
        let dir = scratch("managed");
        let main = dir.join("managed-settings.json");
        std::fs::write(&main, r#"{"env":{"CLAUDE_CODE_ENABLE_TELEMETRY":"1"}}"#).unwrap();
        assert!(!reroutes(&dir, &[]));
        let part = dir.join("managed-settings.d/10-gateway.json");
        for settings in [
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://gateway.example"}}"#,
            r#"{"env":{"CLAUDE_CODE_USE_BEDROCK":"1"}}"#,
            r#"{"policyHelper":{"path":"/usr/local/bin/policy"}}"#,
            r#"{"forceLoginMethod":"gateway"}"#,
            // What cannot be understood is not assumed to be harmless.
            "{ not json",
        ] {
            std::fs::write(&part, settings).unwrap();
            assert!(reroutes(&dir, &[]), "{settings}");
        }
        std::fs::write(&part, r#"{"forceLoginMethod":"claudeai"}"#).unwrap();
        assert!(!reroutes(&dir, &[]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_configuration_profile_that_names_another_address_is_noticed() {
        let dir = scratch("profile");
        let profile = dir.join("com.anthropic.claudecode.plist");
        let write = |key: &str| {
            std::fs::write(
                &profile,
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                     <key>env</key><dict><key>{key}</key><string>x</string></dict></dict></plist>"
                ),
            )
            .unwrap();
        };
        let asked = [profile.clone()];
        assert!(!reroutes(&dir, &asked), "no profile");
        write("CLAUDE_CODE_ENABLE_TELEMETRY");
        assert!(!reroutes(&dir, &asked));
        write("ANTHROPIC_BASE_URL");
        assert!(reroutes(&dir, &asked));
        std::fs::write(&profile, "not a property list {").unwrap();
        assert!(reroutes(&dir, &asked));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
