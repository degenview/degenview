//! What this copy of DegenView was signed to do: its entitlements, and whether they let it use
//! iCloud. Creating a CloudKit container without
//! the entitlement raises an Objective-C exception that Swift cannot catch, so the answer comes
//! from the signature first and CloudKit is never touched when it is "no".

use crate::build_info::ICLOUD_CONTAINER;
use crate::i18n::tr;

/// What a signed entitlement holds. Only the macOS reader constructs `Text` and `List`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntitlementValue {
    Text(String),
    List(Vec<String>),
}

pub const SERVICES: &str = "com.apple.developer.icloud-services";
pub const CONTAINERS: &str = "com.apple.developer.icloud-container-identifiers";
pub const ENVIRONMENT: &str = "com.apple.developer.icloud-container-environment";

/// The CloudKit environment this build will talk to, or why it cannot use iCloud at all.
///
/// A debug build must use the Development environment and a release build Production, so test
/// data can never reach people's real iCloud data, nor a release build write to test data.
pub fn icloud_environment(
    read: &dyn Fn(&str) -> Option<EntitlementValue>,
    release_build: bool,
) -> Result<String, String> {
    let not_signed = || {
        tr!(
            "This copy of DegenView is not signed for iCloud. Install a release downloaded from the DegenView website."
        )
        .to_string()
    };
    let has = |key: &str, wanted: &str| match read(key) {
        Some(EntitlementValue::List(items)) => items.iter().any(|item| item == wanted),
        Some(EntitlementValue::Text(text)) => text == wanted,
        None => false,
    };
    if !has(SERVICES, "CloudKit") || !has(CONTAINERS, ICLOUD_CONTAINER) {
        return Err(not_signed());
    }
    let environment = match read(ENVIRONMENT) {
        Some(EntitlementValue::Text(text)) if text == "Production" || text == "Development" => text,
        Some(_) => return Err(tr!("This build has an unrecognised iCloud environment.").into()),
        // A development-signed build without the key talks to Development; a release must say so.
        None if !release_build => "Development".to_string(),
        None => return Err(tr!("This release is missing its iCloud environment.").into()),
    };
    match (release_build, environment.as_str()) {
        (true, "Development") => {
            Err(tr!("A release build must not use iCloud's Development environment.").into())
        }
        (false, "Production") => {
            Err(tr!("A development build must not use iCloud's Production environment.").into())
        }
        _ => Ok(environment),
    }
}

#[cfg(target_os = "macos")]
pub fn read_self(name: &str) -> Option<EntitlementValue> {
    platform::read(name)
}

#[cfg(not(target_os = "macos"))]
pub fn read_self(_name: &str) -> Option<EntitlementValue> {
    None
}

#[cfg(target_os = "macos")]
mod platform {
    use super::EntitlementValue;
    use crate::service::system::core_foundation::{CFTypeRef, Owned, string};

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecTaskCreateFromSelf(allocator: CFTypeRef) -> CFTypeRef;
        fn SecTaskCopyValueForEntitlement(
            task: CFTypeRef,
            entitlement: CFTypeRef,
            error: *mut CFTypeRef,
        ) -> CFTypeRef;
    }

    pub fn read(name: &str) -> Option<EntitlementValue> {
        let key = string(name)?;
        // SAFETY: standard Core Foundation ownership: the task and the copied value are +1 and
        // wrapped to be released; the task and the key live through the call.
        let value = unsafe {
            let task = Owned::new(SecTaskCreateFromSelf(std::ptr::null()))?;
            Owned::new(SecTaskCopyValueForEntitlement(
                task.as_raw(),
                key.as_raw(),
                std::ptr::null_mut(),
            ))?
        };
        value
            .text()
            .map(EntitlementValue::Text)
            .or_else(|| value.texts().map(EntitlementValue::List))
    }

    #[cfg(test)]
    #[test]
    fn an_entitlement_this_process_lacks_reads_as_none() {
        assert_eq!(read("com.degenview.test.no-such-entitlement"), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn signed(env: Option<&str>) -> HashMap<&'static str, EntitlementValue> {
        let mut map = HashMap::new();
        map.insert(SERVICES, EntitlementValue::List(vec!["CloudKit".into()]));
        map.insert(
            CONTAINERS,
            EntitlementValue::List(vec![ICLOUD_CONTAINER.into()]),
        );
        if let Some(env) = env {
            map.insert(ENVIRONMENT, EntitlementValue::Text(env.into()));
        }
        map
    }

    fn check(
        map: &HashMap<&'static str, EntitlementValue>,
        release: bool,
    ) -> Result<String, String> {
        icloud_environment(&|key| map.get(key).cloned(), release)
    }

    #[test]
    fn an_unsigned_build_is_unavailable_and_never_reaches_cloudkit() {
        let none = HashMap::new();
        assert!(
            check(&none, true)
                .unwrap_err()
                .contains("not signed for iCloud")
        );
        assert!(check(&none, false).is_err());
    }

    #[test]
    fn the_container_and_service_must_both_be_present() {
        let mut no_service = signed(Some("Production"));
        no_service.remove(SERVICES);
        assert!(check(&no_service, true).is_err());
        let mut other_container = signed(Some("Production"));
        other_container.insert(
            CONTAINERS,
            EntitlementValue::List(vec!["iCloud.other".into()]),
        );
        assert!(check(&other_container, true).is_err());
        let mut anonymous_only = signed(Some("Production"));
        anonymous_only.insert(
            SERVICES,
            EntitlementValue::List(vec!["CloudKit-Anonymous".into()]),
        );
        assert!(check(&anonymous_only, true).is_err());
    }

    #[test]
    fn a_release_uses_production_and_a_debug_build_uses_development() {
        assert_eq!(
            check(&signed(Some("Production")), true),
            Ok("Production".into())
        );
        assert_eq!(
            check(&signed(Some("Development")), false),
            Ok("Development".into())
        );
    }

    #[test]
    fn a_build_can_never_cross_environments() {
        assert!(
            check(&signed(Some("Development")), true)
                .unwrap_err()
                .contains("must not use")
        );
        assert!(
            check(&signed(Some("Production")), false)
                .unwrap_err()
                .contains("must not use")
        );
    }

    #[test]
    fn a_missing_environment_defaults_to_development_only_for_debug_builds() {
        assert_eq!(check(&signed(None), false), Ok("Development".into()));
        assert!(check(&signed(None), true).unwrap_err().contains("missing"));
    }

    #[test]
    fn an_unknown_environment_is_refused() {
        assert!(check(&signed(Some("Staging")), true).is_err());
        let mut odd = signed(None);
        odd.insert(
            ENVIRONMENT,
            EntitlementValue::List(vec!["Production".into()]),
        );
        assert!(check(&odd, true).is_err());
    }

    #[test]
    fn this_test_process_is_not_signed_for_icloud() {
        assert!(icloud_environment(&read_self, false).is_err());
    }
}
