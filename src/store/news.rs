//! What the news panel lists: its scope and hidden publishers, one `setting` kept on this Mac.

use super::Store;
use crate::model::news::NewsFilters;
use std::sync::Arc;

const KEY: &str = "news.filters";

impl Store {
    /// The filters, read again only after a write.
    pub fn news_filters(&self) -> Arc<NewsFilters> {
        self.frame_caches.news_filters.get(self.change_stamp(), || {
            self.setting(KEY).unwrap_or_default()
        })
    }

    pub fn set_news_filters(&self, filters: &NewsFilters) -> rusqlite::Result<()> {
        self.set_setting(KEY, filters)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::news::Scope;

    #[test]
    fn filters_are_kept() {
        let store = Store::open_in_memory().expect("open");
        assert_eq!(*store.news_filters(), NewsFilters::default());
        let mut filters = NewsFilters {
            scope: Scope::Watchlist,
            ..NewsFilters::default()
        };
        filters.hidden.insert("Decrypt".to_owned());
        store.set_news_filters(&filters).expect("write");
        assert_eq!(*store.news_filters(), filters);
    }
}
