//! Colors, text attributes and styles, stored the way hqtui stores them.

use std::ops::{BitAnd, BitOr, BitOrAssign, Not, Sub};

/// A terminal color. `Reset` is the terminal's own default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Color {
    #[default]
    Reset,
    Rgb(u8, u8, u8),
    Indexed(u8),
}

impl Color {
    /// The hqtui encoding of this color.
    pub const fn to_hq(self) -> hqtui::Color {
        match self {
            Color::Reset => hqtui::Color::DEFAULT,
            Color::Rgb(r, g, b) => hqtui::Color::rgb(r, g, b),
            Color::Indexed(i) => hqtui::Color::ansi256(i),
        }
    }

    pub fn from_hq(color: hqtui::Color) -> Color {
        let raw = color.raw();
        if raw == 0 {
            Color::Reset
        } else if raw & 0x200_0000 != 0 {
            Color::Indexed((raw & 0xff) as u8)
        } else {
            Color::Rgb(color.red(), color.green(), color.blue())
        }
    }

    /// From a `0xRRGGBB` literal.
    pub const fn hex(value: u32) -> Color {
        Color::Rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
    }
}

impl From<hqtui::Color> for Color {
    fn from(color: hqtui::Color) -> Color {
        Color::from_hq(color)
    }
}

/// Text attributes. The bit layout matches `hqtui::Attrs`, so conversion is a
/// copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifier(u16);

impl Modifier {
    pub const BOLD: Modifier = Modifier(1 << 0);
    pub const DIM: Modifier = Modifier(1 << 1);
    pub const ITALIC: Modifier = Modifier(1 << 2);
    pub const UNDERLINED: Modifier = Modifier(1 << 3);
    pub const SLOW_BLINK: Modifier = Modifier(1 << 4);
    pub const REVERSED: Modifier = Modifier(1 << 5);
    pub const CROSSED_OUT: Modifier = Modifier(1 << 6);

    pub const fn empty() -> Modifier {
        Modifier(0)
    }
    pub const fn all() -> Modifier {
        Modifier(0x7f)
    }
    pub const fn bits(self) -> u16 {
        self.0
    }
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub const fn contains(self, other: Modifier) -> bool {
        self.0 & other.0 == other.0
    }
    pub const fn intersects(self, other: Modifier) -> bool {
        self.0 & other.0 != 0
    }
    pub fn insert(&mut self, other: Modifier) {
        self.0 |= other.0;
    }
    pub fn remove(&mut self, other: Modifier) {
        self.0 &= !other.0;
    }
    pub const fn to_hq(self) -> hqtui::Attrs {
        hqtui::Attrs::from_bits(self.0)
    }
    pub const fn from_hq(attrs: hqtui::Attrs) -> Modifier {
        Modifier(attrs.bits() & 0x7f)
    }
}

impl BitOr for Modifier {
    type Output = Modifier;
    fn bitor(self, rhs: Modifier) -> Modifier {
        Modifier(self.0 | rhs.0)
    }
}
impl BitOrAssign for Modifier {
    fn bitor_assign(&mut self, rhs: Modifier) {
        self.0 |= rhs.0;
    }
}
impl BitAnd for Modifier {
    type Output = Modifier;
    fn bitand(self, rhs: Modifier) -> Modifier {
        Modifier(self.0 & rhs.0)
    }
}
impl Sub for Modifier {
    type Output = Modifier;
    fn sub(self, rhs: Modifier) -> Modifier {
        Modifier(self.0 & !rhs.0)
    }
}
impl Not for Modifier {
    type Output = Modifier;
    fn not(self) -> Modifier {
        Modifier(!self.0 & 0x7f)
    }
}

/// A style is a patch: unset fields leave whatever is underneath alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub add_modifier: Modifier,
    pub sub_modifier: Modifier,
}

impl Style {
    pub const fn new() -> Style {
        Style {
            fg: None,
            bg: None,
            add_modifier: Modifier(0),
            sub_modifier: Modifier(0),
        }
    }

    /// A style that clears everything back to the terminal default.
    pub const fn reset() -> Style {
        Style {
            fg: Some(Color::Reset),
            bg: Some(Color::Reset),
            add_modifier: Modifier(0),
            sub_modifier: Modifier::all(),
        }
    }

    pub const fn fg(mut self, color: Color) -> Style {
        self.fg = Some(color);
        self
    }

    pub const fn bg(mut self, color: Color) -> Style {
        self.bg = Some(color);
        self
    }

    pub const fn add_modifier(mut self, modifier: Modifier) -> Style {
        self.sub_modifier = Modifier(self.sub_modifier.0 & !modifier.0);
        self.add_modifier = Modifier(self.add_modifier.0 | modifier.0);
        self
    }

    pub const fn remove_modifier(mut self, modifier: Modifier) -> Style {
        self.add_modifier = Modifier(self.add_modifier.0 & !modifier.0);
        self.sub_modifier = Modifier(self.sub_modifier.0 | modifier.0);
        self
    }

    pub const fn bold(self) -> Style {
        self.add_modifier(Modifier::BOLD)
    }
    pub const fn italic(self) -> Style {
        self.add_modifier(Modifier::ITALIC)
    }
    pub const fn dim(self) -> Style {
        self.add_modifier(Modifier::DIM)
    }
    pub const fn underlined(self) -> Style {
        self.add_modifier(Modifier::UNDERLINED)
    }
    pub const fn reversed(self) -> Style {
        self.add_modifier(Modifier::REVERSED)
    }

    /// `other` on top of `self`.
    pub fn patch(mut self, other: impl Into<Style>) -> Style {
        let other = other.into();
        self.fg = other.fg.or(self.fg);
        self.bg = other.bg.or(self.bg);
        self.add_modifier = (self.add_modifier - other.sub_modifier) | other.add_modifier;
        self.sub_modifier = (self.sub_modifier - other.add_modifier) | other.sub_modifier;
        self
    }

    /// Apply this patch to a concrete cell modifier.
    pub fn apply_to(self, current: Modifier) -> Modifier {
        (current - self.sub_modifier) | self.add_modifier
    }
}

impl From<Color> for Style {
    fn from(color: Color) -> Style {
        Style::new().fg(color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_round_trips_through_hqtui() {
        for color in [Color::Reset, Color::Rgb(1, 2, 3), Color::Indexed(200)] {
            assert_eq!(Color::from_hq(color.to_hq()), color);
        }
    }

    #[test]
    fn patch_layers_like_a_stack() {
        let base = Style::new()
            .fg(Color::Rgb(1, 1, 1))
            .add_modifier(Modifier::BOLD);
        let top = Style::new()
            .bg(Color::Rgb(2, 2, 2))
            .remove_modifier(Modifier::BOLD);
        let merged = base.patch(top);
        assert_eq!(merged.fg, Some(Color::Rgb(1, 1, 1)));
        assert_eq!(merged.bg, Some(Color::Rgb(2, 2, 2)));
        assert!(!merged.apply_to(Modifier::empty()).contains(Modifier::BOLD));
    }
}
