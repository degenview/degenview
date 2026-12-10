//! What of the price chart is painted over what, as on TradingView. From the bottom: the volume,
//! the scripts behind the chart (one applied later goes further back), the built-in indicators,
//! the compared markets, the candles, and the scripts in front of them. Whatever is selected, and
//! over it whatever the pointer rests on, is lifted to the top, the candles too.

use super::indicator_hit::{self, Targets};
use crate::model::IndicatorKey;
use crate::model::overlay::OverlayId;
use eframe::egui::{Painter, Pos2};

/// One thing that moves up and down the order as a whole.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Source {
    Indicator(IndicatorKey),
    Compared(OverlayId),
    /// The chart's own candles or line.
    Series,
}

/// What the pointer may lift this frame.
#[derive(Clone, Copy, Debug, Default)]
pub(super) enum Raising {
    #[default]
    Off,
    /// A drag moves the chart under the pointer: what was lifted stays up.
    Held,
    /// What lies at this point.
    At(Pos2),
}

/// What a click on an indicator asks for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Click {
    Select,
    Remove,
}

/// One source's painting. A source is painted from the same call whether it is seen or only
/// measured, so what can be hit is what is seen.
pub(super) struct Layer<'a> {
    source: Source,
    targets: Targets,
    paint: Box<dyn Fn(&Painter) + 'a>,
}

/// The layers of one frame, bottom first.
#[derive(Default)]
pub(super) struct Stack<'a> {
    layers: Vec<Layer<'a>>,
}

impl<'a> Stack<'a> {
    pub fn push(&mut self, source: Source, targets: Targets, paint: impl Fn(&Painter) + 'a) {
        self.layers.push(Layer {
            source,
            targets,
            paint: Box::new(paint),
        });
    }

    /// Lifts `source` over every other, keeping the order of the rest.
    pub fn raise(&mut self, source: Source) {
        self.layers.sort_by_key(|layer| layer.source == source);
    }

    /// The source seen at `at`. `held` is the one lifted there already, which stays while it is
    /// still under the pointer: lifted, it is the one on top.
    pub fn under(&self, painter: &Painter, at: Pos2, held: Option<Source>) -> Option<Source> {
        let covers = |layer: &&Layer| {
            indicator_hit::covers(painter, at, layer.targets, |painter| (layer.paint)(painter))
        };
        self.layers
            .iter()
            .filter(|layer| Some(layer.source) == held)
            .find(covers)
            .or_else(|| self.layers.iter().rev().find(covers))
            .map(|layer| layer.source)
    }

    /// Bottom first.
    pub fn sources(&self) -> impl Iterator<Item = Source> + '_ {
        self.layers.iter().map(|layer| layer.source)
    }

    pub fn paint(&self, painter: &Painter) {
        for layer in &self.layers {
            (layer.paint)(painter);
        }
    }
}
