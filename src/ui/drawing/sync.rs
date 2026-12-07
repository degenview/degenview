//! How the three sync modes of a drawing are named and drawn, wherever they are offered.

use crate::i18n::tr;
use crate::model::drawings::synced::Reach;
use crate::ui::icons::Icon;

/// The modes in the order they are offered: not shared, in the layout, everywhere.
pub const REACHES: [Option<Reach>; 3] = [None, Some(Reach::Layout), Some(Reach::Global)];

pub fn label(reach: Option<Reach>) -> &'static str {
    match reach {
        None => tr!("No sync"),
        Some(Reach::Layout) => tr!("Sync in layout"),
        Some(Reach::Global) => tr!("Sync globally"),
    }
}

pub fn icon(reach: Option<Reach>) -> Icon {
    match reach {
        None => Icon::ChartLine,
        Some(Reach::Layout) => Icon::Link,
        Some(Reach::Global) => Icon::Globe,
    }
}
