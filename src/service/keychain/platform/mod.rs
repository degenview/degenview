//! Where this system keeps secrets, one file per system behind the same four functions: `read`,
//! `exists`, `write` and `delete`. Only [`KeychainBackend`](super::backend::KeychainBackend) calls
//! them, so everything that keeps a secret goes through a [`KeyBackend`](super::backend::KeyBackend).
//! Under [`is_disabled`](super::backend::is_disabled) the stores are given one that stays in memory.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(super) use macos::{delete, exists, read, write};

/// Linux keeps secrets in the Secret Service, or the Secret portal inside a Flatpak.
mod secret_service;
#[cfg(target_os = "linux")]
pub(super) use secret_service::{delete, exists, read, write};

/// Windows keeps secrets in Credential Manager.
pub mod windows_credentials;
#[cfg(windows)]
pub(super) use windows_credentials::{delete, exists, read, write};

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod unsupported;
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub(super) use unsupported::{delete, exists, read, write};

/// How the group the app and its alert helper share ends; a team id comes before it.
#[cfg(any(target_os = "macos", test))]
const ACCESS_GROUP_SUFFIX: &str = "es.nico.degenview.shared";

/// Picks the shared group out of the process's `keychain-access-groups` entitlement.
#[cfg(any(target_os = "macos", test))]
fn shared_access_group(groups: &[String]) -> Option<&str> {
    groups
        .iter()
        .map(String::as_str)
        .find(|group| group.ends_with(ACCESS_GROUP_SUFFIX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_shared_group_is_used() {
        let groups = vec![
            "TEAMID.com.example.other".to_owned(),
            "TEAMID.es.nico.degenview.shared".to_owned(),
        ];
        assert_eq!(
            shared_access_group(&groups),
            Some("TEAMID.es.nico.degenview.shared")
        );
        assert_eq!(shared_access_group(&groups[..1]), None);
        assert_eq!(shared_access_group(&[]), None);
    }
}
