//! What Copy puts on the clipboard and Paste accepts: a versioned, bounded envelope of drawings.
//!
//! The text is `degenview-clipboard/v1` on its own line, then JSON. Anything else on the system
//! clipboard (a price, a URL, a different version) is refused before a byte of it is trusted, and
//! every drawing inside is checked the way a saved chart's rows are, so a hostile or corrupt
//! payload cannot put a non-finite price, a rogue vertex count or a ruler on a chart.
//!
//! Pure: no egui, no clipboard access. The caller owns where the text comes from and goes.

use crate::model::drawings::synced::{Reach, SyncedDrawing};
use crate::model::drawings::{self, Anchor, Drawing, MAX_POINTS};
use serde::{Deserialize, Serialize};

const HEADER: &str = "degenview-clipboard/v1\n";
const VERSION: u32 = 1;
const KIND: &str = "drawings";
/// The longest payload written or read: a full selection of the largest everyday drawings, grouped,
/// far below a memory problem.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
/// The most drawings one payload may carry.
pub const MAX_DRAWINGS: usize = 500;

/// Why a payload was refused, in words a toast can show.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ClipError {
    /// Nothing DegenView wrote.
    #[error("The clipboard holds no DegenView drawings.")]
    NotDrawings,
    /// Larger than [`MAX_BYTES`], or more drawings or points than one payload may carry.
    #[error("The copied drawings are too large to paste.")]
    TooLarge,
    /// A DegenView payload this version cannot read.
    #[error("These drawings come from a different version of DegenView.")]
    Unsupported,
    /// Readable but empty or holding a drawing that cannot be drawn.
    #[error("The copied drawings are damaged and were not pasted.")]
    Invalid,
    /// The target price cannot take the copy (log scale needs positive prices).
    #[error("The drawings do not fit at that price on this scale.")]
    OutOfRange,
    /// A drawing from an indicator pane that this chart does not have.
    #[error("The copied drawings belong to an indicator that is not on this chart.")]
    NoPane,
}

#[derive(Deserialize, Serialize)]
struct Wire {
    version: u32,
    kind: String,
    /// The chart they were copied from, for the notice only; never used to route anything.
    #[serde(default)]
    symbol: String,
    /// Where they were copied from. Older builds write none and ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<Origin>,
    /// Where every anchor of every drawing lay on that chart's plot, as fractions of its width
    /// and height.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    screen: Vec<[f32; 2]>,
    /// How far each drawing is shared, in their order; empty when none is. Older builds write
    /// none and ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reach: Vec<Option<Reach>>,
    #[serde(default, with = "drawings::lenient")]
    drawings: Vec<Drawing>,
}

/// The chart a copy was taken from.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Origin {
    /// The market shown (`InstrumentId::key`).
    pub market: String,
    /// The tab and its chart.
    pub tab: u64,
    pub chart: u64,
}

/// Drawings taken off a chart, ready to be written or pasted.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawingClip {
    pub symbol: String,
    from: Option<Origin>,
    screen: Vec<[f32; 2]>,
    drawings: Vec<Drawing>,
}

impl DrawingClip {
    /// The pasteable part of `drawings` (rulers are transient and unreadable rows are not ours to
    /// copy); `None` when nothing is left. [`Self::encode`] says whether it is too much.
    pub fn copy<'a>(symbol: &str, drawings: impl IntoIterator<Item = &'a Drawing>) -> Option<Self> {
        let drawings: Vec<Drawing> = drawings
            .into_iter()
            .filter(|drawing| drawing.tool().is_some() && !drawing.is_ruler())
            .cloned()
            .collect();
        (!drawings.is_empty()).then(|| Self {
            symbol: symbol.to_owned(),
            from: None,
            screen: Vec::new(),
            drawings,
        })
    }

    /// Says which chart the copy was taken from, and where each anchor of [`Self::anchors`] lay
    /// on its plot (empty when the chart has no plot to say).
    pub fn taken_from(mut self, from: Origin, screen: Vec<[f32; 2]>) -> Self {
        self.from = Some(from);
        self.screen = screen;
        self
    }

    pub fn origin(&self) -> Option<&Origin> {
        self.from.as_ref()
    }

    /// Every anchor of every drawing, in the order [`Self::placed`] numbers them.
    pub fn anchors(&self) -> impl Iterator<Item = Anchor> + '_ {
        self.drawings
            .iter()
            .flat_map(|drawing| drawing.anchors().to_vec())
    }

    /// For each of [`Self::anchors`], whether it is a point on a bar
    /// ([`Drawing::stands_on_bars`]).
    pub fn on_bars(&self) -> Vec<bool> {
        self.drawings
            .iter()
            .flat_map(|drawing| vec![drawing.stands_on_bars(); drawing.anchors().len()])
            .collect()
    }

    /// Where anchor `index` lay on the plot it was copied from, if the copy says.
    pub fn screen(&self, index: usize) -> Option<[f32; 2]> {
        let sound = self.screen.len() == self.anchors().count()
            && self.screen.iter().flatten().all(|value| value.is_finite());
        sound.then(|| self.screen.get(index).copied()).flatten()
    }

    /// How many drawings it holds.
    pub fn count(&self) -> usize {
        self.drawings.len()
    }

    /// Whether a payload of `drawings` is more than one may carry, but for its bytes.
    fn too_many(drawings: &[Drawing]) -> bool {
        drawings.len() > MAX_DRAWINGS
            || drawings.iter().map(|d| d.anchors().len()).sum::<usize>() > MAX_POINTS * 2
    }

    /// The text for the clipboard; refused when [`Self::decode`] would refuse it for its size.
    pub fn encode(&self) -> Result<String, ClipError> {
        if Self::too_many(&self.drawings) {
            return Err(ClipError::TooLarge);
        }
        let wire = Wire {
            version: VERSION,
            kind: KIND.to_owned(),
            symbol: self.symbol.clone(),
            from: self.from.clone(),
            screen: self.screen.clone(),
            reach: self.reaches(),
            drawings: self.drawings.clone(),
        };
        // A drawing is plain data; serializing it cannot fail.
        let json = serde_json::to_string(&wire).unwrap_or_default();
        let text = format!("{HEADER}{json}");
        if text.len() > MAX_BYTES {
            return Err(ClipError::TooLarge);
        }
        Ok(text)
    }

    /// Reads and validates clipboard text.
    pub fn decode(text: &str) -> Result<Self, ClipError> {
        if text.len() > MAX_BYTES {
            return Err(ClipError::TooLarge);
        }
        let body = text.strip_prefix(HEADER).ok_or(ClipError::NotDrawings)?;
        let wire: Wire = serde_json::from_str(body).map_err(|_| ClipError::Invalid)?;
        if wire.version != VERSION || wire.kind != KIND {
            return Err(ClipError::Unsupported);
        }
        let sound = !wire.drawings.is_empty()
            && wire
                .drawings
                .iter()
                .all(|drawing| drawing.tool().is_some() && !drawing.is_ruler());
        if Self::too_many(&wire.drawings) {
            return Err(ClipError::TooLarge);
        }
        if !sound {
            return Err(ClipError::Invalid);
        }
        let mut drawings = wire.drawings;
        for (drawing, reach) in drawings.iter_mut().zip(wire.reach) {
            if let Some(filing) = drawing.filing_mut() {
                filing.reach = reach;
            }
        }
        Ok(Self {
            symbol: wire.symbol,
            from: wire.from,
            screen: wire.screen,
            drawings,
        })
    }

    /// How far each drawing is shared; empty when none is.
    fn reaches(&self) -> Vec<Option<Reach>> {
        let reaches: Vec<Option<Reach>> = self
            .drawings
            .iter()
            .map(|drawing| drawing.filing().and_then(|filing| filing.reach))
            .collect();
        if reaches.iter().all(Option::is_none) {
            return Vec::new();
        }
        reaches
    }

    /// New drawings with this copy's shapes, each anchor where `position` puts it (it is given
    /// the anchor's number in [`Self::anchors`] and the anchor copied). A drawing that is not
    /// shared takes an id counting up from `first_id`, a shared one an id of its own. Locked and
    /// hidden drawings stay so, and shared ones shared, as in TradingView. `log` refuses a price
    /// a logarithmic scale cannot take.
    ///
    /// A drawing from an indicator's pane goes back to that pane, which `panes` (the script
    /// instances the target chart has, empty for a chart the copy was not taken from) must still
    /// have, else the paste is refused: its values mean nothing on any other plot. It stays where
    /// it was, in the pane's own values, and is never shared.
    pub fn placed(
        &self,
        log: bool,
        first_id: u64,
        panes: &[u64],
        mut position: impl FnMut(usize, Anchor) -> Anchor,
    ) -> Result<Vec<Drawing>, ClipError> {
        // The pasted drawings make groups of their own, not more members of the copied ones.
        let mut groups = std::collections::HashMap::new();
        let mut placed = Vec::with_capacity(self.drawings.len());
        let mut next = 0;
        let mut own_id = first_id;
        for drawing in &self.drawings {
            let pane = drawing.pane();
            if pane.is_some_and(|pane| !panes.contains(&pane)) {
                return Err(ClipError::NoPane);
            }
            let id = if pane.is_none()
                && drawing
                    .filing()
                    .is_some_and(|filing| filing.reach.is_some())
            {
                SyncedDrawing::new_id()
            } else {
                own_id += 1;
                own_id - 1
            };
            let mut copy = drawing.clone().with_id(id);
            for anchor in copy.anchors_mut() {
                if pane.is_none() {
                    *anchor = position(next, *anchor);
                }
                next += 1;
                // A script's values may be zero or less on any scale; a price on a log one may not.
                if !anchor.price.is_finite() || (log && pane.is_none() && anchor.price <= 0.0) {
                    return Err(ClipError::OutOfRange);
                }
            }
            if let Some(filing) = copy.filing_mut() {
                if pane.is_some() {
                    filing.reach = None;
                }
                filing.regroup(&mut groups);
            }
            placed.push(copy);
        }
        Ok(placed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::drawings::style::Visibility;
    use crate::model::drawings::synced::FIRST_ID;

    fn anchor(time_ms: i64, price: f64) -> Anchor {
        Anchor { time_ms, price }
    }

    fn line(id: u64, a: Anchor, b: Anchor) -> Drawing {
        let mut line = Drawing::build(
            crate::model::Tool::TrendLine,
            id,
            &[a, b],
            crate::model::Tool::TrendLine.default_style(),
        )
        .expect("a trend line");
        line.set_locked(true);
        line.set_hidden(true);
        line.set_visibility(Visibility::default());
        line
    }

    fn clip() -> DrawingClip {
        DrawingClip::copy(
            "BTCUSDT",
            &[
                line(7, anchor(1_000, 100.0), anchor(2_000, 110.0)),
                line(9, anchor(1_500, 90.0), anchor(2_500, 95.0)),
            ],
        )
        .unwrap()
    }

    #[test]
    fn a_pasted_group_is_a_group_of_its_own() {
        use crate::model::drawings::filing::GroupTag;
        let mut grouped = vec![
            line(7, anchor(1_000, 100.0), anchor(2_000, 110.0)),
            line(9, anchor(1_500, 90.0), anchor(2_500, 95.0)),
        ];
        for drawing in &mut grouped {
            drawing.filing_mut().unwrap().groups = vec![GroupTag {
                id: 5,
                name: "Levels".into(),
                rev: 0,
            }];
        }
        let clip = DrawingClip::copy("BTCUSDT", &grouped).unwrap();
        let back = DrawingClip::decode(&clip.encode().unwrap()).unwrap();
        let pasted = back.placed(false, 20, &[], |_, a| a).unwrap();
        let tags: Vec<&GroupTag> = pasted
            .iter()
            .map(|d| &d.filing().unwrap().groups[0])
            .collect();
        assert_eq!(tags[0], tags[1], "still together");
        assert_ne!(tags[0].id, 5, "not the group they were copied from");
        assert_eq!(tags[0].name, "Levels");
    }

    #[test]
    fn a_pane_drawing_goes_back_to_its_pane_in_its_own_values_and_nowhere_else() {
        let mut shared = line(7, anchor(1_000, -5.0), anchor(2_000, 40.0));
        shared.set_pane(Some(4));
        shared.filing_mut().unwrap().reach = Some(Reach::Global);
        let clip = DrawingClip::copy("X", &[shared]).unwrap();
        let back = DrawingClip::decode(&clip.encode().unwrap()).unwrap();

        // Where it is put, its values are kept: on a log scale too, a value may be below zero.
        let pasted = back
            .placed(true, 30, &[4], |_, _| anchor(9, 9.0))
            .expect("pasted on its pane");
        assert_eq!(pasted[0].pane(), Some(4));
        let prices: Vec<f64> = pasted[0].anchors().iter().map(|a| a.price).collect();
        assert_eq!(prices, [-5.0, 40.0]);
        assert_eq!(pasted[0].id(), 30, "a pane's drawings are the chart's own");
        assert_eq!(pasted[0].filing().unwrap().reach, None);

        // Its pane is not there: its values mean nothing on another plot.
        for panes in [&[][..], &[5][..]] {
            assert_eq!(
                back.placed(false, 30, panes, |_, a| a),
                Err(ClipError::NoPane)
            );
        }
    }

    #[test]
    fn a_copy_round_trips_through_text() {
        let original = clip();
        let text = original.encode().unwrap();
        assert!(text.starts_with("degenview-clipboard/v1\n"));
        assert_eq!(DrawingClip::decode(&text), Ok(original));
    }

    #[test]
    fn a_pasted_drawing_stays_as_far_shared_as_the_copied_one() {
        let mut drawings = vec![
            line(7, anchor(1_000, 100.0), anchor(2_000, 110.0)),
            line(FIRST_ID, anchor(1_500, 90.0), anchor(2_500, 95.0)),
        ];
        drawings[1].filing_mut().unwrap().reach = Some(Reach::Global);
        let text = DrawingClip::copy("X", &drawings).unwrap().encode().unwrap();

        let pasted = DrawingClip::decode(&text)
            .unwrap()
            .placed(false, 20, &[], |_, a| a)
            .unwrap();

        assert_eq!(pasted[0].id(), 20);
        assert_eq!(pasted[0].filing().unwrap().reach, None);
        assert!(pasted[1].id() >= FIRST_ID && pasted[1].id() != FIRST_ID);
        assert_eq!(pasted[1].filing().unwrap().reach, Some(Reach::Global));
    }

    #[test]
    fn rulers_and_nothing_are_not_copied() {
        let ruler = Drawing::Ruler {
            id: 1,
            a: anchor(0, 1.0),
            b: anchor(1, 2.0),
            pane: None,
        };
        assert!(DrawingClip::copy("X", &[ruler]).is_none());
        assert!(DrawingClip::copy("X", &[]).is_none());
    }

    #[test]
    fn foreign_text_is_refused_untouched() {
        assert_eq!(
            DrawingClip::decode("118150.99"),
            Err(ClipError::NotDrawings)
        );
        assert_eq!(DrawingClip::decode(""), Err(ClipError::NotDrawings));
        assert_eq!(
            DrawingClip::decode("{\"version\":1}"),
            Err(ClipError::NotDrawings)
        );
    }

    #[test]
    fn damaged_and_unsupported_payloads_are_refused() {
        let header = "degenview-clipboard/v1\n";
        assert_eq!(
            DrawingClip::decode(&format!("{header}not json")),
            Err(ClipError::Invalid)
        );
        assert_eq!(
            DrawingClip::decode(&format!(
                "{header}{{\"version\":2,\"kind\":\"drawings\",\"drawings\":[]}}"
            )),
            Err(ClipError::Unsupported)
        );
        assert_eq!(
            DrawingClip::decode(&format!(
                "{header}{{\"version\":1,\"kind\":\"alerts\",\"drawings\":[]}}"
            )),
            Err(ClipError::Unsupported)
        );
        // Empty, and a row this version cannot draw, are both invalid.
        assert_eq!(
            DrawingClip::decode(&format!(
                "{header}{{\"version\":1,\"kind\":\"drawings\",\"drawings\":[]}}"
            )),
            Err(ClipError::Invalid)
        );
        assert_eq!(
            DrawingClip::decode(&format!(
                "{header}{{\"version\":1,\"kind\":\"drawings\",\"drawings\":[{{\"Spiral\":{{\"id\":1}}}}]}}"
            )),
            Err(ClipError::Invalid)
        );
    }

    #[test]
    fn a_ruler_smuggled_into_a_payload_is_refused() {
        let text = format!(
            "{HEADER}{{\"version\":1,\"kind\":\"drawings\",\"drawings\":[{{\"Ruler\":{{\"id\":1,\"a\":{{\"time_ms\":0,\"price\":1.0}},\"b\":{{\"time_ms\":1,\"price\":2.0}}}}}}]}}"
        );
        assert_eq!(DrawingClip::decode(&text), Err(ClipError::Invalid));
    }

    #[test]
    fn oversized_text_is_refused_before_parsing() {
        let text = format!("{HEADER}{}", " ".repeat(MAX_BYTES));
        assert_eq!(DrawingClip::decode(&text), Err(ClipError::TooLarge));
    }

    #[test]
    fn too_many_drawings_are_refused() {
        // Small ones, so it is their number that is refused and not their size.
        let many: Vec<Drawing> = (0..=MAX_DRAWINGS as u64)
            .map(|id| {
                Drawing::build(
                    crate::model::Tool::Ruler,
                    id,
                    &[anchor(0, 1.0), anchor(1, 2.0)],
                    Default::default(),
                )
                .expect("a ruler")
            })
            .collect();
        let wire = Wire {
            version: VERSION,
            kind: KIND.to_owned(),
            symbol: String::new(),
            from: None,
            screen: Vec::new(),
            reach: Vec::new(),
            drawings: many,
        };
        let text = format!("{HEADER}{}", serde_json::to_string(&wire).unwrap());
        assert_eq!(DrawingClip::decode(&text), Err(ClipError::TooLarge));
    }

    /// Copy refuses what Paste would, instead of reporting a copy nothing can take.
    #[test]
    fn what_cannot_be_pasted_is_not_copied() {
        use crate::model::drawings::filing::{GroupTag, MAX_GROUP_DEPTH, MAX_NAME_CHARS};
        let drawing = |id| line(id, anchor(0, 1.0), anchor(1, 2.0));
        let filed = |count: u64, depth: u64, name: &str| -> Vec<Drawing> {
            (1..=count)
                .map(|id| {
                    let mut drawing = drawing(id);
                    drawing.filing_mut().unwrap().groups = (1..=depth)
                        .map(|group| GroupTag {
                            id: group,
                            name: name.to_owned(),
                            rev: 0,
                        })
                        .collect();
                    drawing
                })
                .collect()
        };
        let copy = |drawings: &[Drawing]| DrawingClip::copy("X", drawings).unwrap().encode();

        // A full selection, a few groups deep, goes and comes back.
        let text = copy(&filed(MAX_DRAWINGS as u64, 5, "Weekly levels")).unwrap();
        assert_eq!(DrawingClip::decode(&text).unwrap().count(), MAX_DRAWINGS);

        let one_more = filed(MAX_DRAWINGS as u64 + 1, 0, "");
        assert_eq!(copy(&one_more), Err(ClipError::TooLarge));
        // Names are counted in characters, the payload in bytes.
        let longest = "€".repeat(MAX_NAME_CHARS);
        let deepest = filed(MAX_DRAWINGS as u64, MAX_GROUP_DEPTH as u64, &longest);
        assert_eq!(copy(&deepest), Err(ClipError::TooLarge));
    }

    #[test]
    fn paste_numbers_anchors_in_order_assigns_new_ids_and_keeps_lock_and_hidden() {
        let mut seen = Vec::new();
        let placed = clip()
            .placed(false, 40, &[], |index, a| {
                seen.push(index);
                anchor(a.time_ms + 1, a.price * 2.0)
            })
            .unwrap();
        assert_eq!(seen, [0, 1, 2, 3]);
        assert_eq!((placed[0].id(), placed[1].id()), (40, 41));
        assert_eq!(placed[0].anchors()[0], anchor(1_001, 200.0));
        assert_eq!(placed[1].anchors()[1], anchor(2_501, 190.0));
        assert!(placed.iter().all(|d| d.locked() && d.hidden()));
    }

    #[test]
    fn paste_refuses_a_price_the_scale_cannot_hold() {
        let at = |price: f64, log| clip().placed(log, 1, &[], |_, a| anchor(a.time_ms, price));
        assert_eq!(at(f64::NAN, false), Err(ClipError::OutOfRange));
        assert_eq!(at(0.0, true), Err(ClipError::OutOfRange));
        assert!(at(-5.0, false).is_ok());
    }

    #[test]
    fn where_a_copy_lay_travels_with_it_and_is_trusted_only_when_whole() {
        let origin = Origin {
            market: "binance:BTCUSDT".into(),
            tab: 3,
            chart: 2,
        };
        let screen = vec![[0.1, 0.2], [0.3, 0.4], [0.5, 0.6], [0.7, 0.8]];
        let taken = clip().taken_from(origin.clone(), screen);
        let back = DrawingClip::decode(&taken.encode().unwrap()).unwrap();
        assert_eq!(back.origin(), Some(&origin));
        assert_eq!(back.screen(1), Some([0.3, 0.4]));

        let short = clip().taken_from(origin, vec![[0.1, 0.2]]);
        assert_eq!(short.screen(0), None);
    }

    #[test]
    fn the_source_drawings_are_untouched() {
        let original = clip();
        let before = original.clone();
        let _ = original.placed(false, 1, &[], |_, _| anchor(5, 5.0));
        assert_eq!(original, before);
    }
}
