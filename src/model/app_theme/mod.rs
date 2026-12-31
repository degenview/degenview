//! What the app looks like: every colour a theme gives, the themes the app ships, the ones a
//! person made and which of them is worn. Pure: no egui types and no storage. `ui::theme`
//! resolves a palette into colours once per change.
//!
//! [`AppColor`] is matched exhaustively by every built-in theme, so adding a token is a compile
//! error until each theme says what it looks like.
//!
//! Names, ids and the reasons a change is refused are the editor themes'
//! ([`crate::model::editor_theme`]), so both kinds of theme behave the same.

mod builtin;
pub mod codec;
mod color;
mod mode;
mod palette;
mod seeds;
mod slots;
mod theme;

pub use builtin::AppBuiltIn;
pub use color::{AppColor, AppColorGroup};
pub use mode::{AppTheme, THEME_KEY};
pub use palette::AppPalette;
pub use slots::{AppThemeRef, AppThemeSlots, SLOTS_KEY};
pub use theme::{AppThemeBook, CustomTheme, MIN_TEXT_CONTRAST, NewAppTheme};
