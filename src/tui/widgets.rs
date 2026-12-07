//! The handful of widgets the screens are built from. Borders use hqtui's
//! glyph sets; text measurement and clustering are hqtui's.

use std::ops::BitOr;

use hqtui::BorderStyle;
use hqtui::unicode::graphemes;

use super::buffer::Buffer;
use super::layout::{Alignment, Position, Rect};
use super::style::Style;
use super::text::{Line, Span, Text};

/// Anything that can draw itself into a rectangle of a buffer.
pub trait Widget {
    fn render(self, area: Rect, buf: &mut Buffer);
}

/// Wipes an area back to blank cells in the terminal's default colors.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clear;

impl Widget for Clear {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                if let Some(mut cell) = buf.cell_mut((x, y)) {
                    cell.reset();
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Borders(u8);

impl Borders {
    pub const NONE: Borders = Borders(0);
    pub const TOP: Borders = Borders(1);
    pub const RIGHT: Borders = Borders(2);
    pub const BOTTOM: Borders = Borders(4);
    pub const LEFT: Borders = Borders(8);
    pub const ALL: Borders = Borders(15);

    pub const fn contains(self, other: Borders) -> bool {
        self.0 & other.0 == other.0
    }
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for Borders {
    type Output = Borders;
    fn bitor(self, rhs: Borders) -> Borders {
        Borders(self.0 | rhs.0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BorderType {
    #[default]
    Plain,
    Rounded,
    Double,
    Thick,
}

impl BorderType {
    fn hq(self) -> BorderStyle {
        match self {
            BorderType::Plain => BorderStyle::Single,
            BorderType::Rounded => BorderStyle::Rounded,
            BorderType::Double => BorderStyle::Double,
            BorderType::Thick => BorderStyle::Thick,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Padding {
    pub left: u16,
    pub right: u16,
    pub top: u16,
    pub bottom: u16,
}

impl Padding {
    pub const ZERO: Padding = Padding {
        left: 0,
        right: 0,
        top: 0,
        bottom: 0,
    };

    pub const fn new(left: u16, right: u16, top: u16, bottom: u16) -> Padding {
        Padding {
            left,
            right,
            top,
            bottom,
        }
    }
    pub const fn horizontal(n: u16) -> Padding {
        Padding {
            left: n,
            right: n,
            top: 0,
            bottom: 0,
        }
    }
    pub const fn vertical(n: u16) -> Padding {
        Padding {
            left: 0,
            right: 0,
            top: n,
            bottom: n,
        }
    }
    pub const fn uniform(n: u16) -> Padding {
        Padding {
            left: n,
            right: n,
            top: n,
            bottom: n,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Block<'a> {
    borders: Borders,
    border_type: BorderType,
    border_style: Style,
    style: Style,
    titles: Vec<Line<'a>>,
    bottom_titles: Vec<Line<'a>>,
    title_alignment: Alignment,
    padding: Padding,
}

impl<'a> Block<'a> {
    pub fn new() -> Block<'a> {
        Block::default()
    }
    pub fn bordered() -> Block<'a> {
        Block::default().borders(Borders::ALL)
    }
    pub fn borders(mut self, borders: Borders) -> Block<'a> {
        self.borders = borders;
        self
    }
    pub fn border_type(mut self, border_type: BorderType) -> Block<'a> {
        self.border_type = border_type;
        self
    }
    pub fn border_style(mut self, style: impl Into<Style>) -> Block<'a> {
        self.border_style = style.into();
        self
    }
    pub fn style(mut self, style: impl Into<Style>) -> Block<'a> {
        self.style = style.into();
        self
    }
    pub fn title(mut self, title: impl Into<Line<'a>>) -> Block<'a> {
        self.titles.push(title.into());
        self
    }
    pub fn title_bottom(mut self, title: impl Into<Line<'a>>) -> Block<'a> {
        self.bottom_titles.push(title.into());
        self
    }
    pub fn title_alignment(mut self, alignment: Alignment) -> Block<'a> {
        self.title_alignment = alignment;
        self
    }
    pub fn padding(mut self, padding: Padding) -> Block<'a> {
        self.padding = padding;
        self
    }

    /// The area left for content once borders and padding are taken.
    pub fn inner(&self, area: Rect) -> Rect {
        let mut x = area.x;
        let mut y = area.y;
        let mut right = area.right();
        let mut bottom = area.bottom();
        if self.borders.contains(Borders::LEFT) {
            x = x.saturating_add(1).min(right);
        }
        if self.borders.contains(Borders::TOP) || !self.titles.is_empty() {
            y = y.saturating_add(1).min(bottom);
        }
        if self.borders.contains(Borders::RIGHT) {
            right = right.saturating_sub(1).max(x);
        }
        if self.borders.contains(Borders::BOTTOM) {
            bottom = bottom.saturating_sub(1).max(y);
        }
        x = x.saturating_add(self.padding.left).min(right);
        y = y.saturating_add(self.padding.top).min(bottom);
        right = right.saturating_sub(self.padding.right).max(x);
        bottom = bottom.saturating_sub(self.padding.bottom).max(y);
        Rect::new(x, y, right - x, bottom - y)
    }

    fn render_titles(&self, titles: &[Line], y: u16, area: Rect, buf: &mut Buffer) {
        let left = area.x + u16::from(self.borders.contains(Borders::LEFT));
        let right = area.right() - u16::from(self.borders.contains(Borders::RIGHT));
        let space = right.saturating_sub(left);
        for title in titles {
            let width = (title.width() as u16).min(space);
            let x = match title.alignment.unwrap_or(self.title_alignment) {
                Alignment::Left => left,
                Alignment::Center => left + space.saturating_sub(width) / 2,
                Alignment::Right => right.saturating_sub(width),
            };
            let mut line = title.clone();
            line.style = self.style.patch(line.style);
            buf.set_line(x, y, &line, width);
        }
    }
}

impl Widget for Block<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        buf.set_style(area, self.style);
        let border = self.style.patch(self.border_style);
        if let Some(chars) = self.border_type.hq().chars() {
            let b = self.borders;
            let (l, r, t, bt) = (area.left(), area.right() - 1, area.top(), area.bottom() - 1);
            let glyph = |c: char| c.to_string();
            if b.contains(Borders::TOP) {
                for x in l..=r {
                    buf.set_string(x, t, glyph(chars.h), border);
                }
            }
            if b.contains(Borders::BOTTOM) {
                for x in l..=r {
                    buf.set_string(x, bt, glyph(chars.h), border);
                }
            }
            if b.contains(Borders::LEFT) {
                for y in t..=bt {
                    buf.set_string(l, y, glyph(chars.v), border);
                }
            }
            if b.contains(Borders::RIGHT) {
                for y in t..=bt {
                    buf.set_string(r, y, glyph(chars.v), border);
                }
            }
            if b.contains(Borders::TOP | Borders::LEFT) {
                buf.set_string(l, t, glyph(chars.tl), border);
            }
            if b.contains(Borders::TOP | Borders::RIGHT) {
                buf.set_string(r, t, glyph(chars.tr), border);
            }
            if b.contains(Borders::BOTTOM | Borders::LEFT) {
                buf.set_string(l, bt, glyph(chars.bl), border);
            }
            if b.contains(Borders::BOTTOM | Borders::RIGHT) {
                buf.set_string(r, bt, glyph(chars.br), border);
            }
        }
        self.render_titles(&self.titles, area.top(), area, buf);
        if area.height > 1 {
            self.render_titles(&self.bottom_titles, area.bottom() - 1, area, buf);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Wrap {
    pub trim: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Paragraph<'a> {
    text: Text<'a>,
    block: Option<Block<'a>>,
    style: Style,
    wrap: Option<Wrap>,
    scroll: (u16, u16),
    alignment: Alignment,
}

/// One styled grapheme, the unit wrapping works in.
#[derive(Clone)]
struct Glyph {
    value: hqtui::unicode::Cell,
    width: usize,
    style: Style,
    space: bool,
}

impl<'a> Paragraph<'a> {
    pub fn new(text: impl Into<Text<'a>>) -> Paragraph<'a> {
        Paragraph {
            text: text.into(),
            ..Default::default()
        }
    }
    pub fn block(mut self, block: Block<'a>) -> Paragraph<'a> {
        self.block = Some(block);
        self
    }
    pub fn style(mut self, style: impl Into<Style>) -> Paragraph<'a> {
        self.style = style.into();
        self
    }
    pub fn wrap(mut self, wrap: Wrap) -> Paragraph<'a> {
        self.wrap = Some(wrap);
        self
    }
    pub fn scroll(mut self, offset: (u16, u16)) -> Paragraph<'a> {
        self.scroll = offset;
        self
    }
    pub fn alignment(mut self, alignment: Alignment) -> Paragraph<'a> {
        self.alignment = alignment;
        self
    }
    pub fn centered(self) -> Paragraph<'a> {
        self.alignment(Alignment::Center)
    }
    pub fn right_aligned(self) -> Paragraph<'a> {
        self.alignment(Alignment::Right)
    }

    fn glyphs(line: &Line, base: Style) -> Vec<Glyph> {
        let mut out = Vec::new();
        for span in &line.spans {
            let style = base.patch(line.style).patch(span.style);
            for g in graphemes(&span.content) {
                if g.width == 0 {
                    continue;
                }
                let space = g.value == ' ' as u32 || g.value == '\t' as u32;
                out.push(Glyph {
                    value: g.value,
                    width: g.width,
                    style,
                    space,
                });
            }
        }
        out
    }

    /// Word-wrap one line's glyphs into rows of at most `width` columns.
    fn wrap_glyphs(glyphs: Vec<Glyph>, width: usize, trim: bool) -> Vec<Vec<Glyph>> {
        if width == 0 {
            return vec![];
        }
        let mut rows: Vec<Vec<Glyph>> = Vec::new();
        let mut row: Vec<Glyph> = Vec::new();
        let mut row_width = 0usize;
        let mut i = 0;
        while i < glyphs.len() {
            // A word is a run of non-space glyphs; spaces are their own tokens.
            let start = i;
            if glyphs[i].space {
                i += 1;
            } else {
                while i < glyphs.len() && !glyphs[i].space {
                    i += 1;
                }
            }
            let token = &glyphs[start..i];
            let token_width: usize = token.iter().map(|g| g.width).sum();
            let is_space = token[0].space;

            if is_space {
                if row_width + token_width <= width {
                    if !(trim && row.is_empty() && !rows.is_empty()) {
                        row.extend_from_slice(token);
                        row_width += token_width;
                    }
                } else {
                    rows.push(std::mem::take(&mut row));
                    row_width = 0;
                }
                continue;
            }
            if row_width + token_width <= width {
                row.extend_from_slice(token);
                row_width += token_width;
                continue;
            }
            if token_width <= width {
                if trim {
                    while row.last().is_some_and(|g| g.space) {
                        row.pop();
                    }
                }
                rows.push(std::mem::take(&mut row));
                row.extend_from_slice(token);
                row_width = token_width;
                continue;
            }
            // A word longer than the line breaks mid-word.
            for g in token {
                if row_width + g.width > width {
                    rows.push(std::mem::take(&mut row));
                    row_width = 0;
                }
                row.push(g.clone());
                row_width += g.width;
            }
        }
        if !row.is_empty() || rows.is_empty() {
            rows.push(row);
        }
        rows
    }

    /// How many rows the text takes at this width, including the block.
    pub fn line_count(&self, width: u16) -> usize {
        let inner = self
            .block
            .as_ref()
            .map(|b| b.inner(Rect::new(0, 0, width, u16::MAX)).width)
            .unwrap_or(width);
        match self.wrap {
            None => self.text.lines.len(),
            Some(Wrap { trim }) => self
                .text
                .lines
                .iter()
                .map(|line| {
                    Self::wrap_glyphs(Self::glyphs(line, Style::new()), inner as usize, trim).len()
                })
                .sum(),
        }
    }
}

impl Widget for Paragraph<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        buf.set_style(area, self.style);
        let inner = match &self.block {
            Some(block) => {
                let inner = block.inner(area);
                block.clone().render(area, buf);
                inner
            }
            None => area,
        };
        if inner.is_empty() {
            return;
        }
        let base = self.style.patch(self.text.style);
        let default_align = self.text.alignment.unwrap_or(self.alignment);
        let width = inner.width as usize;

        let mut rows: Vec<(Vec<Glyph>, Alignment)> = Vec::new();
        for line in &self.text.lines {
            let align = line.alignment.unwrap_or(default_align);
            let glyphs = Self::glyphs(line, base);
            match self.wrap {
                Some(Wrap { trim }) => {
                    for row in Self::wrap_glyphs(glyphs, width, trim) {
                        rows.push((row, align));
                    }
                }
                None => rows.push((glyphs, align)),
            }
            if rows.len() > self.scroll.0 as usize + inner.height as usize {
                break;
            }
        }

        let skip_cols = self.scroll.1 as usize;
        for (offset, (row, align)) in rows
            .into_iter()
            .skip(self.scroll.0 as usize)
            .take(inner.height as usize)
            .enumerate()
        {
            let y = inner.y + offset as u16;
            // Horizontal scroll drops whole glyphs from the left.
            let mut dropped = 0usize;
            let row: Vec<Glyph> = row
                .into_iter()
                .skip_while(|g| {
                    if dropped + g.width <= skip_cols {
                        dropped += g.width;
                        true
                    } else {
                        false
                    }
                })
                .collect();
            let row_width: usize = row.iter().map(|g| g.width).sum();
            let visible = row_width.min(width);
            let mut x = match align {
                Alignment::Left => inner.x,
                Alignment::Center => inner.x + ((width - visible) / 2) as u16,
                Alignment::Right => inner.x + (width - visible) as u16,
            };
            for g in row {
                if x as usize + g.width > inner.right() as usize {
                    break;
                }
                let mut text = String::new();
                text.push_str(&hqtui::unicode::cell_text(g.value));
                buf.set_stringn(x, y, &text, g.width, g.style);
                x += g.width as u16;
            }
        }
    }
}

impl Widget for Line<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Paragraph::new(self).render(area, buf);
    }
}

impl Widget for Span<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Paragraph::new(Line::from(self)).render(area, buf);
    }
}

impl Widget for &str {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Paragraph::new(self).render(area, buf);
    }
}

impl Widget for String {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Paragraph::new(self).render(area, buf);
    }
}

/// One frame being drawn: the buffer plus where the text cursor should sit.
pub struct Frame<'a> {
    buffer: &'a mut Buffer,
    cursor: Option<Position>,
    frame_count: u64,
}

impl<'a> Frame<'a> {
    pub fn new(buffer: &'a mut Buffer, frame_count: u64) -> Frame<'a> {
        Frame {
            buffer,
            cursor: None,
            frame_count,
        }
    }
    pub fn area(&self) -> Rect {
        self.buffer.area
    }
    pub fn count(&self) -> u64 {
        self.frame_count
    }
    pub fn buffer_mut(&mut self) -> &mut Buffer {
        self.buffer
    }
    pub fn render_widget<W: Widget>(&mut self, widget: W, area: Rect) {
        widget.render(area, self.buffer);
    }
    pub fn set_cursor_position(&mut self, position: impl Into<Position>) {
        self.cursor = Some(position.into());
    }
    pub fn cursor(&self) -> Option<Position> {
        self.cursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::style::Color;

    fn render(widget: impl Widget, w: u16, h: u16) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        widget.render(buf.area, &mut buf);
        buf
    }

    #[test]
    fn paragraph_word_wraps_and_trims() {
        let buf = render(
            Paragraph::new("hello wider world").wrap(Wrap { trim: true }),
            10,
            3,
        );
        assert_eq!(buf.to_text(), "hello     \nwider     \nworld     \n");
    }

    #[test]
    fn paragraph_aligns_and_scrolls() {
        let buf = render(
            Paragraph::new("a\nbb\nc")
                .alignment(Alignment::Right)
                .scroll((1, 0)),
            4,
            2,
        );
        assert_eq!(buf.to_text(), "  bb\n   c\n");
    }

    #[test]
    fn block_draws_rounded_border_title_and_inner() {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(" T ")
            .style(Style::new().bg(Color::Rgb(1, 1, 1)));
        assert_eq!(block.inner(Rect::new(0, 0, 6, 3)), Rect::new(1, 1, 4, 1));
        let buf = render(block, 6, 3);
        assert_eq!(buf.to_text(), "╭ T ─╮\n│    │\n╰────╯\n");
    }

    #[test]
    fn line_count_matches_wrapped_rows() {
        let p = Paragraph::new("aaa bbb ccc").wrap(Wrap { trim: true });
        assert_eq!(p.line_count(4), 3);
    }
}
