//! Which built-in tables the Broker page shows, in what order and under what names. The choices
//! are local-only, like the statement itself.
//!
//! The ids are stable, so a store written before a new built-in existed gains it on the next read
//! instead of losing the views it already had.

use serde::{Deserialize, Serialize};

fn yes() -> bool {
    true
}

/// One built-in table of the Broker page.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewId {
    Positions,
    SoldOptions,
    Trades,
    OptionFills,
    BondFills,
}

impl ViewId {
    /// Every built-in, in the order a page that has not been edited shows them.
    pub const ALL: [Self; 5] = [
        Self::Positions,
        Self::SoldOptions,
        Self::Trades,
        Self::OptionFills,
        Self::BondFills,
    ];
}

/// One view's place on the page: whether it is drawn, and the name the user gave it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BrokerView {
    pub id: ViewId,
    #[serde(default = "yes")]
    pub shown: bool,
    /// A name the user typed. `None` is the app's own name for the table, in the language in use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl BrokerView {
    fn new(id: ViewId) -> Self {
        Self {
            id,
            shown: true,
            title: None,
        }
    }
}

/// The page's views, in order. A stored list is merged with the built-ins this version knows, so a
/// new table appears and a table this version no longer knows is dropped.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BrokerViews {
    #[serde(default)]
    pub views: Vec<BrokerView>,
}

impl Default for BrokerViews {
    fn default() -> Self {
        Self {
            views: ViewId::ALL.into_iter().map(BrokerView::new).collect(),
        }
    }
}

impl BrokerViews {
    /// The stored views with every built-in this version has, in the stored order; a built-in the
    /// store does not mention is appended shown.
    pub fn merged(&self) -> Self {
        let mut views: Vec<BrokerView> = Vec::new();
        for view in &self.views {
            if !views.iter().any(|seen| seen.id == view.id) {
                views.push(view.clone());
            }
        }
        for id in ViewId::ALL {
            if !views.iter().any(|seen| seen.id == id) {
                views.push(BrokerView::new(id));
            }
        }
        Self { views }
    }

    /// The views the page draws, in order.
    pub fn visible(&self) -> impl Iterator<Item = &BrokerView> {
        self.views.iter().filter(|view| view.shown)
    }

    pub fn shown(&self, id: ViewId) -> bool {
        self.views.iter().any(|view| view.id == id && view.shown)
    }

    /// Moves the view at `index` one place towards the top.
    pub fn move_up(&mut self, index: usize) {
        if index > 0 && index < self.views.len() {
            self.views.swap(index, index - 1);
        }
    }

    /// Moves the view at `index` one place towards the bottom.
    pub fn move_down(&mut self, index: usize) {
        if index + 1 < self.views.len() {
            self.views.swap(index, index + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_pages_tables_in_their_old_order() {
        let views = BrokerViews::default();
        let ids: Vec<ViewId> = views.views.iter().map(|view| view.id).collect();
        assert_eq!(ids, ViewId::ALL);
        assert!(views.views.iter().all(|view| view.shown));
        assert!(views.views.iter().all(|view| view.title.is_none()));
    }

    #[test]
    fn a_stored_list_gains_a_built_in_it_did_not_mention() {
        let stored = BrokerViews {
            views: vec![
                BrokerView {
                    id: ViewId::Trades,
                    shown: false,
                    title: Some("My fills".to_owned()),
                },
                BrokerView::new(ViewId::Positions),
            ],
        };
        let merged = stored.merged();
        let ids: Vec<ViewId> = merged.views.iter().map(|view| view.id).collect();
        assert_eq!(
            ids,
            vec![
                ViewId::Trades,
                ViewId::Positions,
                ViewId::SoldOptions,
                ViewId::OptionFills,
                ViewId::BondFills,
            ]
        );
        assert!(!merged.shown(ViewId::Trades));
        assert_eq!(merged.views[0].title.as_deref(), Some("My fills"));
    }

    #[test]
    fn a_view_moves_and_is_renamed_and_hidden() {
        let mut views = BrokerViews::default();
        views.move_up(1);
        assert_eq!(views.views[0].id, ViewId::SoldOptions);
        views.move_down(0);
        assert_eq!(views.views[0].id, ViewId::Positions);
        let trades = views
            .views
            .iter_mut()
            .find(|view| view.id == ViewId::Trades)
            .expect("the trades view");
        trades.title = Some("My fills".to_owned());
        trades.shown = false;
        assert!(!views.shown(ViewId::Trades));
        assert_eq!(
            views
                .views
                .iter()
                .find(|view| view.id == ViewId::Trades)
                .and_then(|view| view.title.as_deref()),
            Some("My fills")
        );
        let defaults = BrokerViews::default();
        assert!(defaults.shown(ViewId::Trades));
        assert!(defaults.views.iter().all(|view| view.title.is_none()));
    }

    #[test]
    fn a_store_written_before_the_views_existed_reads_as_the_defaults() {
        let views: BrokerViews = serde_json::from_str("{}").expect("an empty store");
        assert_eq!(views.merged(), BrokerViews::default());
    }
}
