use super::*;
use degenview_market_core::DataSource;

#[test]
fn only_a_missing_key_reads_as_nobody_signed_in() {
    let refused = |kind| signed_in::<()>(Err(ProviderError::new(DataSource::Alpaca, kind)));
    assert!(matches!(refused(ErrorKind::MissingKey), Ok(None)));
    assert!(refused(ErrorKind::Unauthorized).is_err());
    assert!(matches!(signed_in(Ok(1)), Ok(Some(1))));
}
