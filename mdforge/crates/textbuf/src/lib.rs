//! Estrutura de texto do mdforge: rope própria, movimentos de cursor, histórico e diff.

mod buffer;
mod diff;
mod motion;
mod rope;
mod width;

pub use buffer::Buffer;
pub use diff::{diff, Change};
pub use motion::{Cursor, Motion};
pub use rope::{Lines, Point, Rope, TextError};
pub use width::{cell_width, display_grapheme, TAB_WIDTH};
