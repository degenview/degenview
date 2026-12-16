//! Noticing that a socket's login changed: a key saved, replaced or removed while the app runs.

use degenview_market::venue::streams::QuoteStream;
use degenview_market_core::DataSource;
use std::collections::HashMap;

/// What each streamed source's login was when the quote loop last looked
/// (`QuoteStream::login_stamp`).
pub(super) struct LoginWatch(HashMap<DataSource, u64>);

impl LoginWatch {
    pub(super) fn new(streamed: &[(DataSource, &dyn QuoteStream)]) -> Self {
        Self(
            streamed
                .iter()
                .map(|&(source, stream)| (source, stream.login_stamp()))
                .collect(),
        )
    }

    /// The sources whose login changed since the last call.
    pub(super) fn changed(
        &mut self,
        streamed: &[(DataSource, &dyn QuoteStream)],
    ) -> Vec<DataSource> {
        let mut changed = Vec::new();
        for &(source, stream) in streamed {
            let stamp = stream.login_stamp();
            if self.0.insert(source, stamp) != Some(stamp) {
                changed.push(source);
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market::ports::fakes::Rig;
    use degenview_market::venues::Venues;

    #[test]
    fn a_key_saved_replaced_or_removed_is_a_changed_login_and_nothing_else_is() {
        let rig = Rig::new();
        let venues = Venues::new(&rig.context());
        let streamed: Vec<(DataSource, &dyn QuoteStream)> =
            [DataSource::Alpaca, DataSource::Coinbase]
                .into_iter()
                .map(|source| {
                    (
                        source,
                        venues.venue(source).quote_stream().expect("a socket"),
                    )
                })
                .collect();
        let mut watch = LoginWatch::new(&streamed);
        assert!(watch.changed(&streamed).is_empty(), "nothing happened yet");

        rig.credentials.save_alpaca("key-id", "secret");
        assert_eq!(watch.changed(&streamed), [DataSource::Alpaca]);
        assert!(watch.changed(&streamed).is_empty(), "seen once");

        rig.credentials.save_alpaca("other-id", "other");
        assert_eq!(watch.changed(&streamed), [DataSource::Alpaca], "replaced");

        rig.credentials.forget_alpaca();
        assert_eq!(watch.changed(&streamed), [DataSource::Alpaca], "removed");
    }
}
