//! A platform with no secret store: nothing is stored or read.

use crate::service::keychain::backend::{Scope, SecretStoreError};

pub fn read(_: Scope, _: &str) -> Option<String> {
    None
}
pub fn exists(_: Scope, _: &str) -> bool {
    false
}
pub fn write(_: Scope, _: &str, _: &str) -> Result<(), SecretStoreError> {
    Err(SecretStoreError("no Keychain on this platform".to_owned()))
}
pub fn delete(_: Scope, _: &str) -> Result<(), SecretStoreError> {
    Ok(())
}
