//! What a horizontal limit or move is measured over.
//!
//! A [`HorizontalViewport`](super::HorizontalViewport) holds two different measures: its offset
//! counts bars (slot coordinates, bar `i` filling `[i, i + 1)`), its `visible` counts ordinary
//! slot widths ("units"). Where every slot is even the two are the same number; where volume sets
//! the widths they are not, and only [`BarAxis`] turns one into the other.

use super::bar_widths::{BarWidths, slot_at, units_at};

/// The bars a viewport looks at, and how they lie.
#[derive(Clone, Copy, Debug, Default)]
pub struct BarAxis<'a> {
    /// The bars the chart has.
    pub total: usize,
    /// The free slots past the newest bar that share the plot.
    pub reserved: usize,
    /// How wide each bar's slot is; `None` where every slot is one unit.
    pub widths: Option<&'a BarWidths>,
}

impl<'a> BarAxis<'a> {
    pub fn new(total: usize, reserved: usize, widths: Option<&'a BarWidths>) -> Self {
        Self {
            total,
            reserved,
            widths,
        }
    }

    /// The units from the first bar's left edge to the slot coordinate `slot`.
    pub fn units_at(&self, slot: f64) -> f64 {
        units_at(self.widths, slot)
    }

    /// The inverse of [`Self::units_at`].
    pub fn slot_at(&self, units: f64) -> f64 {
        slot_at(self.widths, units)
    }

    /// The slot coordinate at the plot's right edge when nothing is scrolled: past the bars and
    /// the free slots.
    pub fn end(&self) -> f64 {
        (self.total + self.reserved) as f64
    }

    /// The units at the plot's right edge at `offset` bars back.
    pub fn right_edge(&self, offset: f64) -> f64 {
        self.units_at(self.end() - offset)
    }

    /// The offset that puts the plot's right edge `units` from the first bar: the inverse of
    /// [`Self::right_edge`].
    pub fn offset_at(&self, units: f64) -> f64 {
        self.end() - self.slot_at(units)
    }

    /// `offset` after the plot's right edge moves `units` back in time.
    pub fn moved(&self, offset: f64, units: f64) -> f64 {
        match self.widths {
            None => offset + units,
            Some(_) => self.offset_at(self.right_edge(offset) - units),
        }
    }
}

/// Even slots with nothing reserved: all most gesture tests need.
#[cfg(test)]
impl From<usize> for BarAxis<'_> {
    fn from(total: usize) -> Self {
        Self::new(total, 0, None)
    }
}
