//! A drawing shared between charts, as it is stored and synced: its own row, not part of any
//! chart's list.
//!
//! A drawing that is not shared stays in its chart's [`super::market::MarketDrawings`].

use super::{Drawing, lenient, market};
use degenview_market_core::InstrumentId;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Synced drawings are numbered from here: above any counter of a chart's own drawings, so the two
/// never meet in one list.
pub const FIRST_ID: u64 = 1 << 32;
/// One past the highest: the largest number every JSON reader holds exactly.
pub const END_ID: u64 = 1 << 53;

/// Which charts of the drawing's market show it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Every one, in every layout.
    Global,
    /// Those of one layout.
    Layout(u64),
}

/// How far a drawing is shared, whichever layout that is: the further one is the greater.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Reach {
    Layout,
    Global,
}

impl Reach {
    /// The scope of a drawing shared this far from within `layout`.
    pub fn scope(self, layout: u64) -> Scope {
        match self {
            Self::Layout => Scope::Layout(layout),
            Self::Global => Scope::Global,
        }
    }
}

impl Scope {
    pub fn reach(self) -> Reach {
        match self {
            Self::Layout(_) => Reach::Layout,
            Self::Global => Reach::Global,
        }
    }
}

/// One shared drawing.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SyncedDrawing {
    /// Also the id the drawing itself carries.
    pub id: u64,
    pub scope: Scope,
    /// What it is drawn on (`InstrumentId::key`).
    #[serde(deserialize_with = "current_market")]
    pub market: String,
    /// Where it is stacked: a higher one is drawn over a lower one. Spaced, so one can be put
    /// between two without renumbering them.
    pub z: i64,
    #[serde(serialize_with = "write", deserialize_with = "read")]
    pub drawing: Drawing,
}

impl SyncedDrawing {
    /// A fresh id. Random, since every Mac hands them out on its own.
    pub fn new_id() -> u64 {
        let mut bytes = [0; 8];
        // Without a random source the clock still tells two drawings of one Mac apart.
        if getrandom::fill(&mut bytes).is_err() {
            bytes = crate::model::watchlist::new_id().to_le_bytes();
        }
        FIRST_ID + u64::from_le_bytes(bytes) % (END_ID - FIRST_ID)
    }

    /// Whether the row holds together: one a crafted or damaged record could break.
    pub fn is_sound(&self) -> bool {
        (FIRST_ID..END_ID).contains(&self.id)
            && self.drawing.stored_id() == self.id
            && !self.drawing.is_ruler()
            && !self.market.is_empty()
    }
}

fn current_market<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let market = String::deserialize(deserializer)?;
    Ok(InstrumentId::current_key(&market).unwrap_or(market))
}

fn write<S: Serializer>(drawing: &Drawing, serializer: S) -> Result<S::Ok, S::Error> {
    market::versioned(drawing)
        .map_err(serde::ser::Error::custom)?
        .serialize(serializer)
}

fn read<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Drawing, D::Error> {
    Ok(lenient::read(serde_json::Value::deserialize(deserializer)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::drawings::format::DRAWING_FORMAT;
    use crate::model::{Anchor, Tool};

    fn shared(id: u64) -> SyncedDrawing {
        let anchors = [(0, 1.0), (10, 2.0)].map(|(time_ms, price)| Anchor { time_ms, price });
        let drawing = Drawing::build(
            Tool::Rectangle,
            id,
            &anchors,
            Tool::Rectangle.default_style(),
        )
        .expect("rectangle");
        SyncedDrawing {
            id,
            scope: Scope::Layout(7),
            market: "BINANCE:BTCUSDT".into(),
            z: 15,
            drawing,
        }
    }

    #[test]
    fn a_row_reads_back_as_it_was_written() {
        for scope in [Scope::Global, Scope::Layout(7)] {
            let mut row = shared(FIRST_ID + 3);
            row.scope = scope;
            let text = serde_json::to_string(&row).unwrap();
            let back: SyncedDrawing = serde_json::from_str(&text).unwrap();
            assert_eq!(back, row);
            assert!(back.is_sound());
        }
    }

    #[test]
    fn a_newer_builds_drawing_is_kept_as_it_was() {
        let mut value = serde_json::to_value(shared(FIRST_ID)).unwrap();
        let body = &mut value["drawing"]["Shape"];
        body["since"] = (DRAWING_FORMAT + 1).into();
        body["shadow"] = 4.into();
        let row: SyncedDrawing = serde_json::from_value(value.clone()).unwrap();
        assert!(matches!(row.drawing, Drawing::Unreadable(_)));
        assert!(row.is_sound());
        assert_eq!(serde_json::to_value(&row).unwrap(), value);
    }

    #[test]
    fn a_scope_of_a_newer_build_does_not_read_as_another() {
        let mut value = serde_json::to_value(shared(FIRST_ID)).unwrap();
        value["scope"] = serde_json::json!({"folder": 3});
        assert!(serde_json::from_value::<SyncedDrawing>(value).is_err());
    }

    #[test]
    fn a_row_whose_ids_disagree_is_not_sound() {
        let mut row = shared(FIRST_ID);
        row.id = FIRST_ID + 1;
        assert!(!row.is_sound());
        assert!(!shared(5).is_sound(), "a chart's own counter reaches that");
    }

    #[test]
    fn new_ids_are_apart_and_in_range() {
        let ids: std::collections::HashSet<u64> =
            (0..1_000).map(|_| SyncedDrawing::new_id()).collect();
        assert_eq!(ids.len(), 1_000);
        assert!(ids.iter().all(|id| (FIRST_ID..END_ID).contains(id)));
    }
}
