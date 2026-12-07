//! The drawing layer, on hqtui (<https://hqtui.com>).
//!
//! hqtui owns the terminal (raw mode, alternate screen, mouse tracking, signal
//! and panic restoration), the cell grid, grapheme clustering and width
//! measurement, the diffing encoder, border glyph sets, icons and emoji. This
//! module adds the small vocabulary the screens are written in: rectangles,
//! styled spans and lines, paragraphs and blocks.

pub mod buffer;
pub mod input;
pub mod layout;
pub mod style;
pub mod term;
pub mod text;
pub mod widgets;

pub use buffer::{Buffer, CellMut, CellView};
pub use layout::{Alignment, Constraint, Layout, Margin, Position, Rect, Size};
pub use style::{Color, Modifier, Style};
pub use term::{Terminal, TestTerminal};
pub use text::{Line, Span, Text};
pub use widgets::{Block, BorderType, Borders, Clear, Frame, Padding, Paragraph, Widget, Wrap};
