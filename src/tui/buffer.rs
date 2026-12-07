//! A cell grid with an origin, stored as an hqtui `FrameBuffer`.
//!
//! Coordinates are absolute (the same space as `area`), so an off-screen
//! buffer for a card at `Rect::new(0, 0, w, h)` and the screen buffer use the
//! same drawing code. Every character goes through hqtui's `set_cell`, which
//! measures width, interns grapheme clusters and refuses escape sequences.

use hqtui::buffer::FrameBuffer;
use hqtui::unicode::{CONTINUATION, cell_text, graphemes};

use super::layout::{Position, Rect};
use super::style::{Color, Modifier, Style};
use super::text::{Line, Span};

#[derive(Clone, Debug)]
pub struct Buffer {
    pub area: Rect,
    fb: FrameBuffer,
}

/// An owned snapshot of one cell, for tests and inspection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellView {
    pub symbol: String,
    pub fg: Color,
    pub bg: Color,
    pub modifier: Modifier,
}

impl CellView {
    pub fn symbol(&self) -> &str {
        &self.symbol
    }
}

impl Buffer {
    pub fn empty(area: Rect) -> Buffer {
        Buffer {
            area,
            fb: FrameBuffer::new(area.width as usize, area.height as usize),
        }
    }

    pub fn frame_buffer(&self) -> &FrameBuffer {
        &self.fb
    }

    pub fn frame_buffer_mut(&mut self) -> &mut FrameBuffer {
        &mut self.fb
    }

    pub fn resize(&mut self, area: Rect) {
        self.area = area;
        self.fb.resize(area.width as usize, area.height as usize);
    }

    /// Blank every cell back to the terminal default.
    pub fn reset(&mut self) {
        self.fb.clear(hqtui::Color::DEFAULT, hqtui::Color::DEFAULT);
    }

    fn local(&self, x: u16, y: u16) -> Option<(usize, usize)> {
        if !self.area.contains(Position::new(x, y)) {
            return None;
        }
        Some(((x - self.area.x) as usize, (y - self.area.y) as usize))
    }

    fn index(&self, x: u16, y: u16) -> Option<usize> {
        self.local(x, y).map(|(lx, ly)| self.fb.index(lx, ly))
    }

    /// Resolve a patch against what is already in cell `i`.
    fn resolved(&self, i: usize, style: Style) -> hqtui::Style {
        let attrs = style.apply_to(Modifier::from_hq(self.fb.attrs[i]));
        hqtui::Style {
            fg: style.fg.map(Color::to_hq),
            bg: style.bg.map(Color::to_hq),
            attrs: Some(attrs.to_hq()),
        }
    }

    /// Patch the style of every cell in `area`.
    pub fn set_style(&mut self, area: Rect, style: impl Into<Style>) {
        let style = style.into();
        let area = area.intersection(self.area);
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                if let Some(i) = self.index(x, y) {
                    let hq = self.resolved(i, style);
                    if let Some(fg) = hq.fg {
                        self.fb.fg[i] = fg;
                    }
                    if let Some(bg) = hq.bg {
                        self.fb.bg[i] = bg;
                    }
                    if let Some(attrs) = hq.attrs {
                        self.fb.attrs[i] = attrs;
                    }
                }
            }
        }
    }

    /// Write one grapheme. Returns the columns it took (0 when clipped).
    fn put(
        &mut self,
        x: u16,
        y: u16,
        value: hqtui::unicode::Cell,
        width: usize,
        style: Style,
    ) -> usize {
        let Some((lx, ly)) = self.local(x, y) else {
            return 0;
        };
        // A wide glyph that would hang off the right edge of the area is
        // dropped rather than drawn half-clipped.
        if width == 2 && x.saturating_add(1) >= self.area.right() {
            return 0;
        }
        let i = self.fb.index(lx, ly);
        let hq = self.resolved(i, style);
        self.fb.set_cell(lx as isize, ly as isize, value, &hq)
    }

    /// Write a string clipped to `max_width` columns. Returns the position
    /// after the last column written.
    pub fn set_stringn(
        &mut self,
        x: u16,
        y: u16,
        text: impl AsRef<str>,
        max_width: usize,
        style: impl Into<Style>,
    ) -> (u16, u16) {
        let style = style.into();
        let mut cx = x;
        let mut used = 0usize;
        for g in graphemes(text.as_ref()) {
            if g.width == 0 {
                continue;
            }
            if used + g.width > max_width || cx >= self.area.right() {
                break;
            }
            let wrote = self.put(cx, y, g.value, g.width, style);
            if wrote == 0 && g.width == 2 {
                break;
            }
            cx = cx.saturating_add(g.width as u16);
            used += g.width;
        }
        (cx, y)
    }

    pub fn set_string(&mut self, x: u16, y: u16, text: impl AsRef<str>, style: impl Into<Style>) {
        self.set_stringn(x, y, text, usize::MAX, style);
    }

    pub fn set_span(&mut self, x: u16, y: u16, span: &Span, max_width: u16) -> (u16, u16) {
        self.set_stringn(x, y, &span.content, max_width as usize, span.style)
    }

    /// Write a line's spans left to right, layering span style over line style.
    pub fn set_line(&mut self, x: u16, y: u16, line: &Line, max_width: u16) -> (u16, u16) {
        let mut cx = x;
        let mut left = max_width as usize;
        for span in &line.spans {
            if left == 0 {
                break;
            }
            let style = line.style.patch(span.style);
            let (nx, _) = self.set_stringn(cx, y, &span.content, left, style);
            left = left.saturating_sub((nx - cx) as usize);
            cx = nx;
        }
        (cx, y)
    }

    pub fn cell(&self, position: impl Into<Position>) -> Option<CellView> {
        let p = position.into();
        let i = self.index(p.x, p.y)?;
        let raw = self.fb.chars[i];
        Some(CellView {
            symbol: if raw == CONTINUATION {
                String::new()
            } else {
                cell_text(raw)
            },
            fg: Color::from_hq(self.fb.fg[i]),
            bg: Color::from_hq(self.fb.bg[i]),
            modifier: Modifier::from_hq(self.fb.attrs[i]),
        })
    }

    pub fn cell_mut(&mut self, position: impl Into<Position>) -> Option<CellMut<'_>> {
        let p = position.into();
        self.index(p.x, p.y)?;
        Some(CellMut {
            buffer: self,
            x: p.x,
            y: p.y,
        })
    }

    /// Copy one raw cell (glyph, colors, attributes) from another buffer.
    pub fn copy_cell_from(&mut self, to: Position, source: &Buffer, from: Position) {
        let (Some(dst), Some(src)) = (self.index(to.x, to.y), source.index(from.x, from.y)) else {
            return;
        };
        let mut value = source.fb.chars[src];
        // A wide glyph's tail without its head would eat a column: blank it.
        if value == CONTINUATION && to.x == self.area.x {
            value = 32;
        }
        self.fb.chars[dst] = value;
        self.fb.fg[dst] = source.fb.fg[src];
        self.fb.bg[dst] = source.fb.bg[src];
        self.fb.attrs[dst] = source.fb.attrs[src];
    }

    /// Whole buffer as plain text, one row per line, for tests.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for y in 0..self.fb.height {
            out.push_str(&self.fb.row_text(y));
            out.push('\n');
        }
        out
    }
}

impl From<(u16, u16)> for Position {
    fn from((x, y): (u16, u16)) -> Position {
        Position::new(x, y)
    }
}

/// A handle to one cell, for the chained `set_symbol(..).set_fg(..)` style.
pub struct CellMut<'a> {
    buffer: &'a mut Buffer,
    x: u16,
    y: u16,
}

impl CellMut<'_> {
    fn i(&self) -> usize {
        self.buffer.index(self.x, self.y).unwrap_or(0)
    }

    pub fn set_symbol(&mut self, symbol: &str) -> &mut Self {
        if let Some(g) = graphemes(symbol).into_iter().next() {
            self.buffer
                .put(self.x, self.y, g.value, g.width.max(1), Style::new());
        } else {
            self.buffer.put(self.x, self.y, 32, 1, Style::new());
        }
        self
    }

    pub fn set_char(&mut self, ch: char) -> &mut Self {
        let mut tmp = [0u8; 4];
        self.set_symbol(ch.encode_utf8(&mut tmp))
    }

    pub fn set_fg(&mut self, color: Color) -> &mut Self {
        let i = self.i();
        self.buffer.fb.fg[i] = color.to_hq();
        self
    }

    pub fn set_bg(&mut self, color: Color) -> &mut Self {
        let i = self.i();
        self.buffer.fb.bg[i] = color.to_hq();
        self
    }

    pub fn set_style(&mut self, style: impl Into<Style>) -> &mut Self {
        let area = Rect::new(self.x, self.y, 1, 1);
        self.buffer.set_style(area, style);
        self
    }

    pub fn reset(&mut self) -> &mut Self {
        let i = self.i();
        self.buffer.fb.chars[i] = 32;
        self.buffer.fb.fg[i] = hqtui::Color::DEFAULT;
        self.buffer.fb.bg[i] = hqtui::Color::DEFAULT;
        self.buffer.fb.attrs[i] = hqtui::Attrs::NONE;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_are_clipped_to_the_area() {
        let mut buf = Buffer::empty(Rect::new(2, 1, 4, 1));
        buf.set_string(0, 1, "abcdef", Style::new());
        buf.set_string(3, 1, "xyz123", Style::new());
        assert_eq!(buf.to_text(), "cxyz\n");
    }

    #[test]
    fn wide_glyphs_take_two_columns_and_never_hang_off() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 1));
        let (end, _) = buf.set_stringn(0, 0, "日本", 10, Style::new());
        assert_eq!(end, 2);
        assert_eq!(buf.cell((0, 0)).unwrap().symbol(), "日");
    }

    #[test]
    fn style_patches_keep_unset_fields() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        buf.set_style(buf.area, Style::new().bg(Color::Rgb(9, 9, 9)));
        buf.set_string(0, 0, "a", Style::new().fg(Color::Rgb(1, 2, 3)).bold());
        let cell = buf.cell((0, 0)).unwrap();
        assert_eq!(cell.bg, Color::Rgb(9, 9, 9));
        assert_eq!(cell.fg, Color::Rgb(1, 2, 3));
        assert!(cell.modifier.contains(Modifier::BOLD));
    }
}
