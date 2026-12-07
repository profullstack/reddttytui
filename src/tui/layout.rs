//! Rectangles and a minimal constraint splitter. Terminal coordinates are u16
//! cells, top-left origin.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Position {
    pub x: u16,
    pub y: u16,
}

impl Position {
    pub const fn new(x: u16, y: u16) -> Position {
        Position { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Size {
    pub width: u16,
    pub height: u16,
}

impl Size {
    pub const fn new(width: u16, height: u16) -> Size {
        Size { width, height }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Alignment {
    #[default]
    Left,
    Center,
    Right,
}

impl Alignment {
    pub fn to_hq(self) -> hqtui::Align {
        match self {
            Alignment::Left => hqtui::Align::Left,
            Alignment::Center => hqtui::Align::Center,
            Alignment::Right => hqtui::Align::Right,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Rect {
    pub const ZERO: Rect = Rect {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };

    /// Width and height are clipped so the rectangle never runs past u16::MAX.
    pub const fn new(x: u16, y: u16, width: u16, height: u16) -> Rect {
        let max_w = u16::MAX - x;
        let max_h = u16::MAX - y;
        Rect {
            x,
            y,
            width: if width > max_w { max_w } else { width },
            height: if height > max_h { max_h } else { height },
        }
    }

    pub const fn area(self) -> u32 {
        self.width as u32 * self.height as u32
    }
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }
    pub const fn left(self) -> u16 {
        self.x
    }
    pub const fn right(self) -> u16 {
        self.x.saturating_add(self.width)
    }
    pub const fn top(self) -> u16 {
        self.y
    }
    pub const fn bottom(self) -> u16 {
        self.y.saturating_add(self.height)
    }
    pub const fn as_size(self) -> Size {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    pub const fn contains(self, position: Position) -> bool {
        position.x >= self.x
            && position.x < self.right()
            && position.y >= self.y
            && position.y < self.bottom()
    }

    pub fn intersection(self, other: Rect) -> Rect {
        let x1 = self.x.max(other.x);
        let y1 = self.y.max(other.y);
        let x2 = self.right().min(other.right());
        let y2 = self.bottom().min(other.bottom());
        if x2 <= x1 || y2 <= y1 {
            return Rect::new(x1, y1, 0, 0);
        }
        Rect::new(x1, y1, x2 - x1, y2 - y1)
    }

    pub fn intersects(self, other: Rect) -> bool {
        !self.intersection(other).is_empty()
    }

    pub fn union(self, other: Rect) -> Rect {
        let x1 = self.x.min(other.x);
        let y1 = self.y.min(other.y);
        let x2 = self.right().max(other.right());
        let y2 = self.bottom().max(other.bottom());
        Rect::new(x1, y1, x2 - x1, y2 - y1)
    }

    /// Shrink by a margin on every side.
    pub fn inner(self, margin: Margin) -> Rect {
        let dw = margin.horizontal.saturating_mul(2);
        let dh = margin.vertical.saturating_mul(2);
        if self.width < dw || self.height < dh {
            return Rect::new(self.x, self.y, 0, 0);
        }
        Rect::new(
            self.x + margin.horizontal,
            self.y + margin.vertical,
            self.width - dw,
            self.height - dh,
        )
    }

    pub fn to_hq(self) -> hqtui::Rect {
        hqtui::Rect::new(
            self.x as isize,
            self.y as isize,
            self.width as usize,
            self.height as usize,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Margin {
    pub horizontal: u16,
    pub vertical: u16,
}

impl Margin {
    pub const fn new(horizontal: u16, vertical: u16) -> Margin {
        Margin {
            horizontal,
            vertical,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Constraint {
    Length(u16),
    Min(u16),
    Max(u16),
    Percentage(u16),
    Fill(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Horizontal,
    Vertical,
}

/// Splits a rectangle along one axis. Fixed sizes are honoured first, then the
/// remaining space goes to `Min`/`Fill` slots in proportion.
#[derive(Clone, Debug)]
pub struct Layout {
    axis: Axis,
    constraints: Vec<Constraint>,
}

impl Layout {
    pub fn vertical(constraints: impl IntoIterator<Item = Constraint>) -> Layout {
        Layout {
            axis: Axis::Vertical,
            constraints: constraints.into_iter().collect(),
        }
    }

    pub fn horizontal(constraints: impl IntoIterator<Item = Constraint>) -> Layout {
        Layout {
            axis: Axis::Horizontal,
            constraints: constraints.into_iter().collect(),
        }
    }

    pub fn split(&self, area: Rect) -> Vec<Rect> {
        let total = match self.axis {
            Axis::Horizontal => area.width,
            Axis::Vertical => area.height,
        } as u32;
        let mut sizes: Vec<u32> = self
            .constraints
            .iter()
            .map(|c| match *c {
                Constraint::Length(n) => n as u32,
                Constraint::Min(n) => n as u32,
                Constraint::Max(_) => 0,
                Constraint::Percentage(p) => total * p.min(100) as u32 / 100,
                Constraint::Fill(_) => 0,
            })
            .collect();
        let used: u32 = sizes.iter().sum();
        if used > total {
            // Over-constrained: shrink from the end, like a row that overflows.
            let mut excess = used - total;
            for size in sizes.iter_mut().rev() {
                let take = excess.min(*size);
                *size -= take;
                excess -= take;
                if excess == 0 {
                    break;
                }
            }
        } else {
            let mut spare = total - used;
            // Max slots take up to their cap first.
            for (i, c) in self.constraints.iter().enumerate() {
                if let Constraint::Max(n) = *c {
                    let take = spare.min(n as u32);
                    sizes[i] += take;
                    spare -= take;
                }
            }
            let weights: Vec<u32> = self
                .constraints
                .iter()
                .map(|c| match *c {
                    Constraint::Min(_) => 1,
                    Constraint::Fill(w) => w.max(1) as u32,
                    _ => 0,
                })
                .collect();
            let weight_sum: u32 = weights.iter().sum();
            if weight_sum > 0 && spare > 0 {
                let mut given = 0;
                let last = weights.iter().rposition(|w| *w > 0).unwrap_or(0);
                for (i, w) in weights.iter().enumerate() {
                    if *w == 0 {
                        continue;
                    }
                    let share = if i == last {
                        spare - given
                    } else {
                        spare * w / weight_sum
                    };
                    sizes[i] += share;
                    given += share;
                }
            }
        }
        let mut offset = 0u32;
        sizes
            .into_iter()
            .map(|size| {
                let rect = match self.axis {
                    Axis::Horizontal => {
                        Rect::new(area.x + offset as u16, area.y, size as u16, area.height)
                    }
                    Axis::Vertical => {
                        Rect::new(area.x, area.y + offset as u16, area.width, size as u16)
                    }
                };
                offset += size;
                rect
            })
            .collect()
    }

    pub fn areas<const N: usize>(&self, area: Rect) -> [Rect; N] {
        let parts = self.split(area);
        std::array::from_fn(|i| parts.get(i).copied().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_split_gives_min_the_rest() {
        let [a, b, c] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(Rect::new(0, 0, 80, 24));
        assert_eq!((a.y, a.height), (0, 1));
        assert_eq!((b.y, b.height), (1, 22));
        assert_eq!((c.y, c.height), (23, 1));
    }

    #[test]
    fn overflow_shrinks_from_the_end() {
        let [a, b] = Layout::horizontal([Constraint::Length(8), Constraint::Length(8)])
            .areas(Rect::new(0, 0, 10, 1));
        assert_eq!((a.width, b.width), (8, 2));
    }
}
