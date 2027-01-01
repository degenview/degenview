//! The macOS Keychain: one generic-password item per secret. Talks to the Security framework
//! directly (a few C calls), so it adds no crate to the build.
//!
//! Items go in the shared `es.nico.degenview.shared` access group when their scope asks for it and
//! this process is entitled to it, which both the app and the login-item alert agent are, and are
//! then read from that group only. The agent has no UI to answer a Keychain prompt, so reads fail
//! instead of asking, and a missing item is simply "unavailable". Without the entitlement
//! (Debug builds) the app can still store and read its own item, but the agent cannot see
//! it.

use super::shared_access_group;
use crate::service::keychain::backend::{Scope, SecretStoreError};
use crate::service::system::core_foundation::{
    Borrowed, CFTypeRef, Owned, data, dictionary, string, yes,
};
use crate::service::system::entitlements::{EntitlementValue, read_self};

type OSStatus = i32;

const ERR_SEC_SUCCESS: OSStatus = 0;
const ERR_SEC_ITEM_NOT_FOUND: OSStatus = -25300;
const ERR_SEC_INTERACTION_NOT_ALLOWED: OSStatus = -25308;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: CFTypeRef;
    static kSecClassGenericPassword: CFTypeRef;
    static kSecAttrService: CFTypeRef;
    static kSecAttrAccount: CFTypeRef;
    static kSecAttrAccessGroup: CFTypeRef;
    static kSecReturnData: CFTypeRef;
    static kSecReturnAttributes: CFTypeRef;
    static kSecMatchLimit: CFTypeRef;
    static kSecMatchLimitOne: CFTypeRef;
    static kSecValueData: CFTypeRef;
    static kSecUseAuthenticationUI: CFTypeRef;
    static kSecUseAuthenticationUIFail: CFTypeRef;

    fn SecItemCopyMatching(query: CFTypeRef, result: *mut CFTypeRef) -> OSStatus;
    fn SecItemAdd(attributes: CFTypeRef, result: *mut CFTypeRef) -> OSStatus;
    fn SecItemUpdate(query: CFTypeRef, attributes: CFTypeRef) -> OSStatus;
    fn SecItemDelete(query: CFTypeRef) -> OSStatus;
}

/// The shared group out of this process's `keychain-access-groups` entitlement, if it has one.
fn access_group() -> Option<String> {
    match read_self("keychain-access-groups")? {
        EntitlementValue::List(groups) => shared_access_group(&groups).map(str::to_owned),
        EntitlementValue::Text(_) => None,
    }
}

/// What a lookup is to give back.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Wanted {
    /// The secret itself.
    Value,
    /// That the item is there, without its secret.
    Attributes,
}

/// The attributes that identify an item.
struct Query {
    service: Owned,
    account: Owned,
    group: Option<Owned>,
}

impl Query {
    fn new(scope: Scope, account: &str) -> Option<Self> {
        let group = scope.shared_group.then(access_group).flatten();
        Self::in_group(scope.service, account, group.as_deref())
    }

    fn in_group(service: &str, account: &str, group: Option<&str>) -> Option<Self> {
        Some(Self {
            service: string(service)?,
            account: string(account)?,
            group: group.and_then(string),
        })
    }

    /// Identity attributes, plus `extra` pairs, as a dictionary.
    fn dictionary(&self, extra: &[(Borrowed<'_>, Borrowed<'_>)]) -> Option<Owned> {
        // SAFETY: reading the framework's constant keys/values.
        let mut pairs = unsafe {
            vec![
                (
                    Borrowed::constant(kSecClass),
                    Borrowed::constant(kSecClassGenericPassword),
                ),
                (Borrowed::constant(kSecAttrService), self.service.borrow()),
                (Borrowed::constant(kSecAttrAccount), self.account.borrow()),
            ]
        };
        if let Some(group) = &self.group {
            // SAFETY: as above.
            let key = unsafe { Borrowed::constant(kSecAttrAccessGroup) };
            pairs.push((key, group.borrow()));
        }
        pairs.extend_from_slice(extra);
        dictionary(&pairs)
    }

    /// The query that looks the item up. It always fails rather than ask the user for access.
    fn lookup(&self, wanted: Wanted) -> Option<Owned> {
        // SAFETY: constants from the framework.
        unsafe {
            let wanted = match wanted {
                Wanted::Value => kSecReturnData,
                Wanted::Attributes => kSecReturnAttributes,
            };
            self.dictionary(&[
                (Borrowed::constant(wanted), yes()),
                (
                    Borrowed::constant(kSecMatchLimit),
                    Borrowed::constant(kSecMatchLimitOne),
                ),
                (
                    Borrowed::constant(kSecUseAuthenticationUI),
                    Borrowed::constant(kSecUseAuthenticationUIFail),
                ),
            ])
        }
    }
}

/// Runs a lookup: its status, and what it found.
fn copy_matching(query: &Owned) -> (OSStatus, Option<Owned>) {
    let mut result: CFTypeRef = std::ptr::null();
    // SAFETY: `query` is a valid query; `result` receives an object that is ours, or stays NULL.
    unsafe {
        let status = SecItemCopyMatching(query.as_raw(), &mut result);
        (status, Owned::new(result))
    }
}

pub fn read(scope: Scope, account: &str) -> Option<String> {
    let query = Query::new(scope, account)?.lookup(Wanted::Value)?;
    let (status, found) = copy_matching(&query);
    if status != ERR_SEC_SUCCESS {
        return None;
    }
    String::from_utf8(found?.bytes()?).ok()
}

pub fn exists(scope: Scope, account: &str) -> bool {
    let Some(query) = Query::new(scope, account).and_then(|query| query.lookup(Wanted::Attributes))
    else {
        return false;
    };
    let (status, _) = copy_matching(&query);
    // An item that exists but would need to prompt still exists.
    status == ERR_SEC_SUCCESS || status == ERR_SEC_INTERACTION_NOT_ALLOWED
}

pub fn write(scope: Scope, account: &str, secret: &str) -> Result<(), SecretStoreError> {
    let fail = |reason: &str| SecretStoreError(reason.to_owned());
    let query = Query::new(scope, account).ok_or_else(|| fail("Keychain unavailable"))?;
    let value = data(secret.as_bytes()).ok_or_else(|| fail("Keychain unavailable"))?;
    // SAFETY: constant from the framework.
    let value_key = unsafe { Borrowed::constant(kSecValueData) };

    let key = query
        .dictionary(&[])
        .ok_or_else(|| fail("Keychain unavailable"))?;
    let update =
        dictionary(&[(value_key, value.borrow())]).ok_or_else(|| fail("Keychain unavailable"))?;
    // SAFETY: both dictionaries are valid for the call.
    let status = unsafe { SecItemUpdate(key.as_raw(), update.as_raw()) };
    if status == ERR_SEC_SUCCESS {
        return Ok(());
    }
    if status != ERR_SEC_ITEM_NOT_FOUND {
        return Err(SecretStoreError(format!("Keychain error {status}")));
    }
    let item = query
        .dictionary(&[(value_key, value.borrow())])
        .ok_or_else(|| fail("Keychain unavailable"))?;
    // SAFETY: `item` is a valid attribute dictionary; no result is requested.
    let added = unsafe { SecItemAdd(item.as_raw(), std::ptr::null_mut()) };
    if added == ERR_SEC_SUCCESS {
        Ok(())
    } else {
        Err(SecretStoreError(format!("Keychain error {added}")))
    }
}

/// Removes the item. Not finding it is success; any other status is an error, because the item
/// is then still in the Keychain.
pub fn delete(scope: Scope, account: &str) -> Result<(), SecretStoreError> {
    let fail = |reason: &str| SecretStoreError(reason.to_owned());
    let query = Query::new(scope, account).ok_or_else(|| fail("Keychain unavailable"))?;
    let key = query
        .dictionary(&[])
        .ok_or_else(|| fail("Keychain unavailable"))?;
    // SAFETY: `key` is a valid query dictionary.
    let status = unsafe { SecItemDelete(key.as_raw()) };
    if status == ERR_SEC_SUCCESS || status == ERR_SEC_ITEM_NOT_FOUND {
        Ok(())
    } else {
        Err(SecretStoreError(format!("Keychain error {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::system::core_foundation::dictionary_holds;

    /// The whole of what identifies an item and of how it is looked up. Building a query reaches
    /// no Keychain. A lookup without "fail rather than ask" would raise a dialog, in the alert
    /// helper with nobody to answer it.
    #[test]
    fn a_lookup_names_the_item_and_never_asks_the_user() {
        // SAFETY: constants from the framework.
        let constant = |raw| unsafe { Borrowed::constant(raw) };
        let (service, account) = (string("a.service").unwrap(), string("an-account").unwrap());
        let group = string("TEAMID.a.group").unwrap();
        for (wanted, in_group) in [
            (Wanted::Value, true),
            (Wanted::Value, false),
            (Wanted::Attributes, true),
            (Wanted::Attributes, false),
        ] {
            let query = Query::in_group(
                "a.service",
                "an-account",
                in_group.then_some("TEAMID.a.group"),
            )
            .unwrap();
            // SAFETY: as above.
            let mut expected = unsafe {
                vec![
                    (constant(kSecClass), constant(kSecClassGenericPassword)),
                    (constant(kSecAttrService), service.borrow()),
                    (constant(kSecAttrAccount), account.borrow()),
                ]
            };
            if in_group {
                // SAFETY: as above.
                expected.push((constant(unsafe { kSecAttrAccessGroup }), group.borrow()));
            }
            let identity = query.dictionary(&[]).unwrap();
            let all = |count: usize| (count, vec![true; count]);
            assert_eq!(dictionary_holds(&identity, &expected), all(expected.len()));
            // SAFETY: as above.
            expected.extend(unsafe {
                [
                    (
                        constant(match wanted {
                            Wanted::Value => kSecReturnData,
                            Wanted::Attributes => kSecReturnAttributes,
                        }),
                        yes(),
                    ),
                    (constant(kSecMatchLimit), constant(kSecMatchLimitOne)),
                    (
                        constant(kSecUseAuthenticationUI),
                        constant(kSecUseAuthenticationUIFail),
                    ),
                ]
            });
            let lookup = query.lookup(wanted).unwrap();
            assert_eq!(
                dictionary_holds(&lookup, &expected),
                all(expected.len()),
                "{wanted:?}, in a group: {in_group}"
            );
        }
    }

    /// A test binary carries no entitlement, so even a shared scope names no group.
    #[test]
    fn without_the_entitlement_no_group_is_named() {
        let scope = Scope {
            service: "a.service",
            shared_group: true,
        };
        assert!(Query::new(scope, "an-account").unwrap().group.is_none());
    }

    /// A round trip through the real Keychain, for a human to run once after changing the
    /// FFI: `cargo test keychain_round_trip -- --ignored`. It cannot run in the normal
    /// suite (`is_disabled` is true under test), and a rebuilt binary may prompt.
    #[test]
    #[ignore = "touches the real Keychain"]
    fn keychain_round_trip() {
        let account = format!("test-{}", std::process::id());
        for scope in [
            Scope {
                service: "es.nico.degenview.test",
                shared_group: true,
            },
            Scope {
                service: "es.nico.degenview.test",
                shared_group: false,
            },
        ] {
            delete(scope, &account).unwrap();
            assert!(!exists(scope, &account));
            write(scope, &account, "s3cret ünï/😀").unwrap();
            assert!(exists(scope, &account));
            assert_eq!(read(scope, &account).as_deref(), Some("s3cret ünï/😀"));
            write(scope, &account, "replaced").unwrap();
            assert_eq!(read(scope, &account).as_deref(), Some("replaced"));
            delete(scope, &account).unwrap();
            assert_eq!(read(scope, &account), None);
        }
    }
}
