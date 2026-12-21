//! What the app looks like: every colour a theme gives, and the themes the app ships. Pure: no
//! egui types and no storage. `ui::theme` resolves a palette into colours once per change.
//!
//! [`AppColor`] is matched exhaustively by every built-in theme, so adding a token is a compile
//! error until each theme says what it looks like.

mod builtin;
mod color;
mod palette;

pub use builtin::AppBuiltIn;
pub use color::AppColor;
pub use palette::AppPalette;
