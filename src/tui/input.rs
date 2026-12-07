//! Key and mouse events the app's state machine matches on, converted from
//! hqtui's parser. The names follow the common Rust TUI convention so key
//! handling reads the same as it always has.

use std::ops::{BitOr, BitOrAssign};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyCode {
    Char(char),
    Enter,
    Esc,
    Backspace,
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    Insert,
    F(u8),
    Null,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
    pub const NONE: KeyModifiers = KeyModifiers(0);
    pub const SHIFT: KeyModifiers = KeyModifiers(1);
    pub const CONTROL: KeyModifiers = KeyModifiers(2);
    pub const ALT: KeyModifiers = KeyModifiers(4);

    pub const fn contains(self, other: KeyModifiers) -> bool {
        self.0 & other.0 == other.0
    }
    pub const fn intersects(self, other: KeyModifiers) -> bool {
        self.0 & other.0 != 0
    }
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn insert(&mut self, other: KeyModifiers) {
        self.0 |= other.0;
    }
    pub fn remove(&mut self, other: KeyModifiers) {
        self.0 &= !other.0;
    }
    pub const fn empty() -> KeyModifiers {
        KeyModifiers(0)
    }
}

impl BitOr for KeyModifiers {
    type Output = KeyModifiers;
    fn bitor(self, rhs: KeyModifiers) -> KeyModifiers {
        KeyModifiers(self.0 | rhs.0)
    }
}
impl BitOrAssign for KeyModifiers {
    fn bitor_assign(&mut self, rhs: KeyModifiers) {
        self.0 |= rhs.0;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KeyEventKind {
    #[default]
    Press,
    Repeat,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyEvent {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
    pub kind: KeyEventKind,
}

impl KeyEvent {
    pub const fn new(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
        }
    }
}

impl From<KeyCode> for KeyEvent {
    fn from(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseEventKind {
    Down(MouseButton),
    Up(MouseButton),
    Drag(MouseButton),
    Moved,
    ScrollDown,
    ScrollUp,
    ScrollLeft,
    ScrollRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MouseEvent {
    pub kind: MouseEventKind,
    pub column: u16,
    pub row: u16,
    pub modifiers: KeyModifiers,
    /// 1 for a single click, 2 for a double click on the same cell.
    pub clicks: u8,
}

impl MouseEvent {
    pub const fn new(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
            clicks: 1,
        }
    }
}

/// Everything the terminal can tell us.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Key(KeyEvent),
    Mouse(MouseEvent),
    Paste(String),
    Resize(u16, u16),
    FocusGained,
    FocusLost,
}

/// Convert one hqtui key. `None` for keys the app has no use for.
pub fn key_from_hq(key: &hqtui::KeyEvent) -> Option<KeyEvent> {
    let mut modifiers = KeyModifiers::NONE;
    if key.ctrl {
        modifiers |= KeyModifiers::CONTROL;
    }
    if key.alt {
        modifiers |= KeyModifiers::ALT;
    }
    if key.shift {
        modifiers |= KeyModifiers::SHIFT;
    }
    let code = match key.name.as_str() {
        "enter" => KeyCode::Enter,
        "escape" => KeyCode::Esc,
        "backspace" => KeyCode::Backspace,
        "tab" if key.shift || key.key == "shift+tab" => {
            modifiers |= KeyModifiers::SHIFT;
            KeyCode::BackTab
        }
        "shift+tab" => {
            modifiers |= KeyModifiers::SHIFT;
            KeyCode::BackTab
        }
        "tab" => KeyCode::Tab,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "delete" => KeyCode::Delete,
        "insert" => KeyCode::Insert,
        "space" => KeyCode::Char(' '),
        name if name.len() > 1 && name.starts_with('f') && name[1..].parse::<u8>().is_ok() => {
            KeyCode::F(name[1..].parse().unwrap_or(0))
        }
        name => {
            let mut chars = name.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            if c.is_uppercase() {
                modifiers |= KeyModifiers::SHIFT;
            }
            KeyCode::Char(c)
        }
    };
    Some(KeyEvent::new(code, modifiers))
}

/// Convert one hqtui mouse event. `None` for releases of buttons we never
/// pressed and other noise.
pub fn mouse_from_hq(event: &hqtui::MouseEvent) -> Option<MouseEvent> {
    use hqtui::input::{MouseAction, MouseButton as HqButton};
    let button = match event.button {
        HqButton::Left => Some(MouseButton::Left),
        HqButton::Right => Some(MouseButton::Right),
        HqButton::Middle => Some(MouseButton::Middle),
        HqButton::None => None,
    };
    let kind = match event.action {
        MouseAction::Press => MouseEventKind::Down(button?),
        MouseAction::Release => MouseEventKind::Up(button.unwrap_or(MouseButton::Left)),
        MouseAction::Drag => MouseEventKind::Drag(button.unwrap_or(MouseButton::Left)),
        MouseAction::Move => MouseEventKind::Moved,
        MouseAction::Scroll => {
            if event.scroll < 0 {
                MouseEventKind::ScrollUp
            } else {
                MouseEventKind::ScrollDown
            }
        }
    };
    let mut modifiers = KeyModifiers::NONE;
    if event.ctrl {
        modifiers |= KeyModifiers::CONTROL;
    }
    if event.alt {
        modifiers |= KeyModifiers::ALT;
    }
    if event.shift {
        modifiers |= KeyModifiers::SHIFT;
    }
    Some(MouseEvent {
        kind,
        column: event.x.min(u16::MAX as usize) as u16,
        row: event.y.min(u16::MAX as usize) as u16,
        modifiers,
        clicks: 1,
    })
}

/// Counts presses so a second click on the same cell within 400 ms reads as a
/// double click, the same rule hqtui's own App uses.
#[derive(Debug, Default)]
pub struct ClickCounter {
    last: Option<(std::time::Instant, u16, u16, MouseButton, u8)>,
}

impl ClickCounter {
    pub fn count(&mut self, event: &mut MouseEvent) {
        let MouseEventKind::Down(button) = event.kind else {
            return;
        };
        let now = std::time::Instant::now();
        let clicks = match self.last {
            Some((at, x, y, b, n))
                if b == button
                    && y == event.row
                    && x.abs_diff(event.column) <= 1
                    && now.duration_since(at).as_millis() <= 400 =>
            {
                n.saturating_add(1).min(3)
            }
            _ => 1,
        };
        event.clicks = clicks;
        self.last = Some((now, event.column, event.row, button, clicks));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hq(name: &str, ctrl: bool, shift: bool) -> hqtui::KeyEvent {
        hqtui::KeyEvent {
            name: name.into(),
            ctrl,
            alt: false,
            shift,
            char: None,
            key: name.into(),
            raw: String::new(),
        }
    }

    #[test]
    fn sgr_mouse_bytes_become_clicks() {
        let mut parser = hqtui::InputParser::new();
        let events = parser.parse("\x1b[<2;61;19M\x1b[<2;61;19m\x1b[<0;5;7M");
        let mice: Vec<MouseEvent> = events
            .iter()
            .filter_map(|e| match e {
                hqtui::InputEvent::Mouse(m) => mouse_from_hq(m),
                _ => None,
            })
            .collect();
        assert_eq!(
            mice[0].kind,
            MouseEventKind::Down(MouseButton::Right),
            "{events:?}"
        );
        assert_eq!((mice[0].column, mice[0].row), (60, 18));
        assert_eq!(
            mice.last().unwrap().kind,
            MouseEventKind::Down(MouseButton::Left)
        );
    }

    #[test]
    fn converts_named_and_printable_keys() {
        assert_eq!(
            key_from_hq(&hq("up", false, false)).unwrap().code,
            KeyCode::Up
        );
        assert_eq!(
            key_from_hq(&hq("escape", false, false)).unwrap().code,
            KeyCode::Esc
        );
        assert_eq!(
            key_from_hq(&hq("space", false, false)).unwrap().code,
            KeyCode::Char(' ')
        );
        assert_eq!(
            key_from_hq(&hq("f5", false, false)).unwrap().code,
            KeyCode::F(5)
        );
        let ctrl_c = key_from_hq(&hq("c", true, false)).unwrap();
        assert_eq!(ctrl_c.code, KeyCode::Char('c'));
        assert!(ctrl_c.modifiers.contains(KeyModifiers::CONTROL));
        let upper = key_from_hq(&hq("J", false, false)).unwrap();
        assert!(upper.modifiers.contains(KeyModifiers::SHIFT));
        assert_eq!(
            key_from_hq(&hq("shift+tab", false, false)).unwrap().code,
            KeyCode::BackTab
        );
    }
}
