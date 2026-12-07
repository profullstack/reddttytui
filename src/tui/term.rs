//! The terminal: hqtui owns raw mode, the alternate screen, mouse tracking,
//! signal-safe restoration and the diffing encoder. This wraps it for an
//! async app whose own event loop decides when to draw.

use std::io;

use hqtui::InputEvent;
use hqtui::buffer::FrameBuffer;
use hqtui::capabilities::{Capabilities, ColorDepth};
use hqtui::diff::{Encoder, EncoderOptions};
use hqtui::terminal::{Terminal as HqTerminal, TerminalOptions};

use std::collections::VecDeque;
use std::time::Instant;

use super::buffer::Buffer;
use super::input::{self, ClickCounter, Event};
use super::layout::{Rect, Size};
use super::widgets::Frame;

const BEGIN_SYNC: &str = "\x1b[?2026h";
const END_SYNC: &str = "\x1b[?2026l";

pub struct Terminal {
    term: HqTerminal,
    encoder: Encoder,
    previous: FrameBuffer,
    buffer: Buffer,
    force: bool,
    frames: u64,
    title: String,
    last_poll: Instant,
    idle: std::time::Duration,
    clicks: ClickCounter,
    pending: VecDeque<Event>,
    pub capabilities: Capabilities,
}

impl Terminal {
    /// Enter full-screen mode with mouse tracking (any motion, SGR coords).
    pub fn new(mouse: bool, monochrome: bool) -> io::Result<Terminal> {
        let options = TerminalOptions {
            mouse: Some(mouse),
            bracketed_paste: Some(true),
            focus_events: Some(true),
            ..TerminalOptions::default()
        };
        let mut term = HqTerminal::new(options);
        if !term.capabilities.tty {
            return Err(io::Error::other("stdout is not a terminal"));
        }
        let capabilities = term.capabilities.clone();
        let encoder = Encoder::new(EncoderOptions {
            colors: Some(capabilities.colors),
            monochrome: monochrome || capabilities.colors == ColorDepth::None,
        });
        let size = term.size();
        term.enter();
        let area = Rect::new(0, 0, size.columns as u16, size.rows as u16);
        Ok(Terminal {
            term,
            encoder,
            previous: FrameBuffer::new(area.width as usize, area.height as usize),
            buffer: Buffer::empty(area),
            force: true,
            frames: 0,
            title: String::new(),
            last_poll: Instant::now(),
            idle: std::time::Duration::ZERO,
            clicks: ClickCounter::default(),
            pending: VecDeque::new(),
            capabilities,
        })
    }

    pub fn size(&self) -> Size {
        let s = self.term.size();
        Size::new(
            s.columns.min(u16::MAX as usize) as u16,
            s.rows.min(u16::MAX as usize) as u16,
        )
    }

    /// True once SIGTERM/SIGHUP has asked us to leave.
    pub fn terminated(&self) -> bool {
        self.term.termination_signal().is_some()
    }

    /// True when the window changed size since the last call.
    pub fn take_resize(&self) -> bool {
        self.term.take_resize()
    }

    /// Everything the input thread has parsed, raw. Never blocks.
    pub fn poll_input(&mut self, waited: std::time::Duration) -> Vec<InputEvent> {
        self.term.poll_input(waited)
    }

    /// Everything that happened since the last call, converted, with double
    /// clicks counted and resizes reported. Never blocks.
    pub fn poll_events(&mut self) -> Vec<Event> {
        // hqtui holds a lone ESC until no further byte has arrived for its
        // escape timeout, measured by the time we pass in. That must be the
        // time since input last arrived, not since the last poll, or a 60 Hz
        // loop never lets Escape through until the next keystroke.
        let elapsed = self.last_poll.elapsed();
        self.last_poll = std::time::Instant::now();
        self.idle += elapsed;
        let waited = self.idle;
        let mut out = Vec::new();
        if self.term.take_resize() {
            let size = self.size();
            out.push(Event::Resize(size.width, size.height));
        }
        let raw = self.term.poll_input(waited);
        if !raw.is_empty() {
            self.idle = std::time::Duration::ZERO;
        }
        for event in raw {
            match event {
                InputEvent::Key(key) => {
                    if let Some(key) = input::key_from_hq(&key) {
                        out.push(Event::Key(key));
                    }
                }
                InputEvent::Mouse(mouse) => {
                    if let Some(mut mouse) = input::mouse_from_hq(&mouse) {
                        self.clicks.count(&mut mouse);
                        out.push(Event::Mouse(mouse));
                    }
                }
                InputEvent::Paste(paste) => out.push(Event::Paste(paste.text)),
                InputEvent::Focus(focus) => out.push(if focus.focused {
                    Event::FocusGained
                } else {
                    Event::FocusLost
                }),
            }
        }
        out
    }

    /// Block until something happens. For small modal screens that run before
    /// the async app starts.
    pub fn read(&mut self) -> io::Result<Event> {
        loop {
            if self.terminated() {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "terminated"));
            }
            if let Some(event) = self.pending.pop_front() {
                return Ok(event);
            }
            let events = self.poll_events();
            self.pending.extend(events);
            if self.pending.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        }
    }

    /// Repaint every cell on the next draw.
    pub fn clear(&mut self) {
        self.force = true;
        self.encoder.invalidate_state();
    }

    /// Write bytes straight to the terminal, outside the cell grid. Used for
    /// image uploads, which must land before the cells that reference them.
    pub fn write_raw(&self, data: &str) {
        self.term.write(data);
    }

    pub fn set_title(&mut self, title: &str) {
        if title == self.title {
            return;
        }
        let clean: String = title.chars().filter(|c| !c.is_control()).collect();
        self.term.write(&format!("\x1b]2;{clean}\x07"));
        self.title = title.to_string();
    }

    /// Build a frame and send only what changed.
    pub fn draw(&mut self, render: impl FnOnce(&mut Frame)) -> io::Result<()> {
        let size = self.size();
        let area = Rect::new(0, 0, size.width, size.height);
        if area != self.buffer.area {
            self.buffer.resize(area);
            self.previous
                .resize(area.width as usize, area.height as usize);
            self.force = true;
        }
        self.buffer.reset();
        let cursor = {
            let mut frame = Frame::new(&mut self.buffer, self.frames);
            render(&mut frame);
            frame.cursor()
        };
        let result = self
            .encoder
            .encode(&self.previous, self.buffer.frame_buffer(), self.force);
        self.force = false;
        let mut out = String::new();
        if !result.output.is_empty() {
            out.push_str(&result.output);
        }
        match cursor {
            Some(p) => out.push_str(&format!("\x1b[{};{}H\x1b[?25h", p.y + 1, p.x + 1)),
            None => out.push_str("\x1b[?25l"),
        }
        if self.capabilities.synchronized_output {
            out = format!("{BEGIN_SYNC}{out}{END_SYNC}");
        }
        self.term.write(&out);
        self.previous.copy_from(self.buffer.frame_buffer());
        self.frames += 1;
        Ok(())
    }

    /// Leave full-screen mode. Also happens on drop, panic and SIGTERM.
    pub fn restore(&mut self) {
        self.term.write("\x1b[?25h");
        self.term.restore();
    }
}

/// A headless terminal for tests: same drawing path, no TTY.
pub struct TestTerminal {
    buffer: Buffer,
    frames: u64,
    cursor: Option<super::layout::Position>,
}

impl TestTerminal {
    pub fn new(width: u16, height: u16) -> TestTerminal {
        TestTerminal {
            buffer: Buffer::empty(Rect::new(0, 0, width, height)),
            frames: 0,
            cursor: None,
        }
    }

    pub fn draw(&mut self, render: impl FnOnce(&mut Frame)) -> io::Result<()> {
        self.buffer.reset();
        let mut frame = Frame::new(&mut self.buffer, self.frames);
        render(&mut frame);
        self.cursor = frame.cursor();
        self.frames += 1;
        Ok(())
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn cursor(&self) -> Option<super::layout::Position> {
        self.cursor
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        self.buffer.resize(Rect::new(0, 0, width, height));
    }

    /// The colored frame as escape sequences, for screenshots.
    pub fn ansi(&self) -> String {
        hqtui::diff::encode_full(
            self.buffer.frame_buffer(),
            EncoderOptions {
                colors: Some(ColorDepth::TrueColor),
                monochrome: false,
            },
        )
    }
}
