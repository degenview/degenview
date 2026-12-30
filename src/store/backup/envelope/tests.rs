use super::*;
use serde_json::{Value, json};

const FIXTURE: &[u8] = include_bytes!("fixtures/empty-v1.dgvbackup");
const FIXTURE_PHRASE: &str = "固定 v1 passphrase";

#[test]
fn the_v1_fixture_opens_and_parameters_match_the_fixed_header() {
    let payload: Value = open(FIXTURE, &Passphrase::new(FIXTURE_PHRASE.into())).unwrap();
    assert_eq!(payload["version"], 1);
    assert_eq!(payload["created_ms"], 1_797_249_600_000i64);
    assert_eq!(payload["scripts"], json!([]));
}

#[test]
fn wrong_password_and_changed_header_ciphertext_and_tag_fail_authentication() {
    let passphrase = Passphrase::new(FIXTURE_PHRASE.into());
    assert!(matches!(
        open::<Value>(FIXTURE, &Passphrase::new("wrong".into())),
        Err(Error::Authentication)
    ));
    for index in [9, 25, HEADER, FIXTURE.len() - 1] {
        let mut changed = FIXTURE.to_vec();
        changed[index] ^= 1;
        assert!(matches!(
            open::<Value>(changed.as_slice(), &passphrase),
            Err(Error::Authentication)
        ));
    }
    assert!(matches!(
        open::<Value>(&FIXTURE[..FIXTURE.len() - 1], &passphrase),
        Err(Error::Authentication)
    ));
    assert!(matches!(
        open::<Value>(&FIXTURE[..HEADER - 1], &passphrase),
        Err(Error::Format)
    ));
}

#[test]
fn rejects_future_envelopes_and_stops_reading_growing_files_at_the_limit() {
    let passphrase = Passphrase::new(FIXTURE_PHRASE.into());
    let mut future = FIXTURE[..HEADER].to_vec();
    future[8] = 2;
    assert!(matches!(
        open::<Value>(future.as_slice(), &passphrase),
        Err(Error::Version)
    ));
    let input = FIXTURE[..HEADER].chain(io::repeat(0));
    assert!(matches!(
        open::<Value>(input, &passphrase),
        Err(Error::TooLarge)
    ));
    assert!(matches!(check_json(&[b'['; 65]), Err(Error::TooLarge)));
}

#[test]
fn separate_exports_never_reuse_the_salt_and_nonce() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    let phrase = Passphrase::new("unique test passphrase".into());
    let value = json!({"message": "secret source"});
    write(&first, &value, &phrase).unwrap();
    write(&second, &value, &phrase).unwrap();
    let a = std::fs::read(&first).unwrap();
    let b = std::fs::read(&second).unwrap();
    assert_ne!(a[9..25], b[9..25]);
    assert_ne!(a[25..HEADER], b[25..HEADER]);
    assert_eq!(read::<Value>(&first, &phrase).unwrap(), value);
}
