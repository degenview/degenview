//! What one chart is made of: its look, canvas, viewport, price scale, layout, templates, snapshots and the bars it draws.

pub(in crate::model) mod appearance;
pub mod canvas;
pub mod clipboard;
pub mod context;
pub mod countdown;
pub mod date_format;
pub mod events;
pub use degenview_bars::kind;
pub(in crate::model) mod layout;
pub mod legend;
pub mod look;
pub mod moment_format;
pub mod object_tree;
pub(in crate::model) mod persisted;
pub mod price_format;
pub mod price_scale;
pub(in crate::model) mod replay;
pub(in crate::model) mod saved_view;
pub use degenview_bars::session_choice;
pub mod snapshot;
pub mod sync;
pub use degenview_bars::synthetic;
pub mod table;
pub mod template;
pub mod time_format;
pub mod value_format;
pub mod viewport;
