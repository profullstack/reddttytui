//! Images drawn as terminal cells.
//!
//! * **Half-blocks** (`▀` with a top and bottom color): two pixels per cell,
//!   truecolor. Works in every terminal and over SSH, tmux and mosh, because
//!   it is only text.
//! * **Kitty Unicode placeholders**: the picture is uploaded once, out of band,
//!   and each cell holds U+10EEEE plus row/column diacritics with the image id
//!   as its foreground color. Because the image is addressed by ordinary
//!   cells, it diffs, scrolls and clips like text — the cell grid never needs
//!   to know a picture is there.

use std::io::Cursor;
use std::sync::atomic::{AtomicU32, Ordering};

use base64::Engine;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView};

use super::diacritics::DIACRITICS;
use crate::tui::{Buffer, Color, Rect, Size, Style, Widget};

/// The placeholder codepoint Kitty replaces with image pixels.
pub const PLACEHOLDER: char = '\u{10EEEE}';

/// Assumed cell size in pixels when the terminal does not tell us.
const CELL_PX: (u32, u32) = (10, 20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageMode {
    HalfBlocks,
    Kitty { tmux: bool },
}

impl ImageMode {
    pub fn label(self) -> &'static str {
        match self {
            ImageMode::HalfBlocks => "half-blocks",
            ImageMode::Kitty { .. } => "kitty",
        }
    }

    /// The best mode for the terminal we are in. Kitty and Ghostty draw
    /// placeholders; everything else (including WezTerm and anything behind
    /// mosh) gets half-blocks. `REDDTTYTUI_IMAGES=kitty|halfblocks` overrides.
    pub fn detect(program: &str, tmux: bool) -> ImageMode {
        match std::env::var("REDDTTYTUI_IMAGES").ok().as_deref() {
            Some("kitty") => return ImageMode::Kitty { tmux },
            Some("halfblocks") | Some("blocks") => return ImageMode::HalfBlocks,
            _ => {}
        }
        let kitty_env = std::env::var_os("KITTY_WINDOW_ID").is_some()
            || std::env::var("TERM").is_ok_and(|t| t == "xterm-kitty" || t == "xterm-ghostty")
            || std::env::var("TERM_PROGRAM").is_ok_and(|t| t.eq_ignore_ascii_case("ghostty"));
        if (program == "kitty" || program == "ghostty" || kitty_env) && !tmux {
            ImageMode::Kitty { tmux: false }
        } else {
            ImageMode::HalfBlocks
        }
    }
}

/// A finished image plus its out-of-band upload, if the mode needs one.
#[derive(Clone, Debug)]
pub struct Encoded {
    pub image: TermImage,
    pub upload: Option<String>,
}

impl Encoded {
    pub fn size(&self) -> Size {
        self.image.size()
    }
}

#[derive(Clone, Debug)]
enum Body {
    /// Row-major [top, bottom] colors, `size.width * size.height` entries.
    Blocks(Vec<[Color; 2]>),
    Kitty {
        id: u32,
    },
}

/// An image already fitted to a cell grid.
#[derive(Clone, Debug)]
pub struct TermImage {
    size: Size,
    body: Body,
}

impl TermImage {
    pub fn size(&self) -> Size {
        self.size
    }

    pub fn kitty_id(&self) -> Option<u32> {
        match self.body {
            Body::Kitty { id } => Some(id),
            Body::Blocks(_) => None,
        }
    }

    pub fn estimated_bytes(&self) -> usize {
        match &self.body {
            Body::Blocks(cells) => cells.len() * std::mem::size_of::<[Color; 2]>(),
            Body::Kitty { .. } => (self.size.width as usize * self.size.height as usize) * 16,
        }
    }
}

/// Draws a `TermImage` at the top-left of the area, clipped to it.
pub struct Image<'a> {
    image: &'a TermImage,
}

impl<'a> Image<'a> {
    pub fn new(image: &'a TermImage) -> Image<'a> {
        Image { image }
    }

    /// Kept for call sites written against clipping-aware image widgets;
    /// cell images always clip.
    pub fn allow_clipping(self, _allow: bool) -> Image<'a> {
        self
    }
}

impl Widget for Image<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        let w = self.image.size.width.min(area.width);
        let h = self.image.size.height.min(area.height);
        match &self.image.body {
            Body::Blocks(cells) => {
                let stride = self.image.size.width as usize;
                for row in 0..h {
                    for col in 0..w {
                        let [top, bottom] = cells[row as usize * stride + col as usize];
                        buf.set_string(
                            area.x + col,
                            area.y + row,
                            "▀",
                            Style::new().fg(top).bg(bottom),
                        );
                    }
                }
            }
            Body::Kitty { id } => {
                let color = Color::Rgb((id >> 16) as u8, (id >> 8) as u8, *id as u8);
                for row in 0..h.min(DIACRITICS.len() as u16) {
                    for col in 0..w.min(DIACRITICS.len() as u16) {
                        // Every cell names its row and column. Cells may be
                        // copied between buffers (partially visible cards), so
                        // nothing may depend on the cell to its left.
                        let mut cell = String::with_capacity(12);
                        cell.push(PLACEHOLDER);
                        cell.push(DIACRITICS[row as usize]);
                        cell.push(DIACRITICS[col as usize]);
                        buf.set_string(area.x + col, area.y + row, &cell, Style::new().fg(color));
                    }
                }
            }
        }
    }
}

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

fn next_id() -> u32 {
    // 24-bit ids travel as an RGB foreground color; never 0, never black.
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed) % 0xff_fffe;
    id.max(1) + 0x10
}

/// Fit an image inside `cells`, keeping its aspect ratio. Returns the image
/// and, in Kitty mode, the escape sequence that uploads it.
pub fn encode(
    img: &DynamicImage,
    cells: Size,
    mode: ImageMode,
) -> Result<(TermImage, Option<String>), String> {
    if cells.width == 0 || cells.height == 0 {
        return Err("no room for the image".into());
    }
    let (iw, ih) = img.dimensions();
    if iw == 0 || ih == 0 {
        return Err("empty image".into());
    }
    match mode {
        ImageMode::HalfBlocks => {
            // One cell = one pixel wide, two pixels tall; cells are about
            // twice as tall as wide, so pixels come out square.
            let max_w = cells.width as f64;
            let max_h = cells.height as f64 * 2.0;
            let scale = (max_w / iw as f64).min(max_h / ih as f64);
            let pw = ((iw as f64 * scale).round() as u32).clamp(1, cells.width as u32);
            let ph = ((ih as f64 * scale).round() as u32).clamp(1, cells.height as u32 * 2);
            let small = img.resize_exact(pw, ph, FilterType::Triangle).to_rgba8();
            let rows = ph.div_ceil(2);
            let mut out = Vec::with_capacity((pw * rows) as usize);
            for row in 0..rows {
                for x in 0..pw {
                    let px = |y: u32| -> Color {
                        if y >= ph {
                            return Color::Reset;
                        }
                        let p = small.get_pixel(x, y).0;
                        // Composite onto black so transparent PNGs stay legible.
                        let a = p[3] as u32;
                        Color::Rgb(
                            (p[0] as u32 * a / 255) as u8,
                            (p[1] as u32 * a / 255) as u8,
                            (p[2] as u32 * a / 255) as u8,
                        )
                    };
                    out.push([px(row * 2), px(row * 2 + 1)]);
                }
            }
            Ok((
                TermImage {
                    size: Size::new(pw as u16, rows as u16),
                    body: Body::Blocks(out),
                },
                None,
            ))
        }
        ImageMode::Kitty { tmux } => {
            let max_px_w = cells.width as f64 * CELL_PX.0 as f64;
            let max_px_h = cells.height as f64 * CELL_PX.1 as f64;
            let scale = (max_px_w / iw as f64)
                .min(max_px_h / ih as f64)
                .min(1.0_f64.max(scale_up(iw, ih)));
            let pw = ((iw as f64 * scale).round() as u32).max(1);
            let ph = ((ih as f64 * scale).round() as u32).max(1);
            let cols = pw.div_ceil(CELL_PX.0).clamp(1, cells.width as u32) as u16;
            let rows = ph.div_ceil(CELL_PX.1).clamp(1, cells.height as u32) as u16;
            let fitted = img.resize_exact(pw, ph, FilterType::Triangle);
            let mut png = Vec::new();
            fitted
                .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
                .map_err(|e| format!("could not encode image: {e}"))?;
            let id = next_id();
            let upload = kitty_upload(id, cols, rows, &png, tmux);
            Ok((
                TermImage {
                    size: Size::new(cols, rows),
                    body: Body::Kitty { id },
                },
                Some(upload),
            ))
        }
    }
}

/// Small images may be scaled up to fill their slot, but no further than 4x.
fn scale_up(iw: u32, ih: u32) -> f64 {
    if iw.max(ih) < 200 { 4.0 } else { 1.0 }
}

/// Transmit a PNG and create a virtual placement `cols`×`rows` cells big.
pub fn kitty_upload(id: u32, cols: u16, rows: u16, png: &[u8], tmux: bool) -> String {
    let data = base64::engine::general_purpose::STANDARD.encode(png);
    let chunks: Vec<&[u8]> = data.as_bytes().chunks(4096).collect();
    let mut out = String::new();
    for (i, chunk) in chunks.iter().enumerate() {
        let more = if i + 1 < chunks.len() { 1 } else { 0 };
        let chunk = std::str::from_utf8(chunk).unwrap_or("");
        let seq = if i == 0 {
            format!("\x1b_Ga=T,U=1,f=100,t=d,i={id},c={cols},r={rows},q=2,m={more};{chunk}\x1b\\")
        } else {
            format!("\x1b_Gm={more};{chunk}\x1b\\")
        };
        out.push_str(&wrap_tmux(&seq, tmux));
    }
    out
}

/// Free one uploaded image.
pub fn kitty_delete(id: u32, tmux: bool) -> String {
    wrap_tmux(&format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\"), tmux)
}

/// Free every image this program uploaded (on exit).
pub fn kitty_delete_all(tmux: bool) -> String {
    wrap_tmux("\x1b_Ga=d,d=A,q=2\x1b\\", tmux)
}

fn wrap_tmux(seq: &str, tmux: bool) -> String {
    if !tmux {
        return seq.to_string();
    }
    format!("\x1bPtmux;{}\x1b\\", seq.replace('\x1b', "\x1b\x1b"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x * 7) as u8, (y * 7) as u8, 90])
        }))
    }

    #[test]
    fn halfblocks_fit_inside_and_keep_aspect() {
        let (img, upload) = encode(
            &gradient(200, 100),
            Size::new(40, 40),
            ImageMode::HalfBlocks,
        )
        .unwrap();
        assert!(upload.is_none());
        assert_eq!(img.size().width, 40);
        // 200x100 at 40 px wide is 20 px tall = 10 rows.
        assert_eq!(img.size().height, 10);
    }

    #[test]
    fn halfblocks_render_as_upper_half_cells() {
        let (img, _) = encode(&gradient(4, 4), Size::new(4, 2), ImageMode::HalfBlocks).unwrap();
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        Image::new(&img).render(buf.area, &mut buf);
        let cell = buf.cell((0, 0)).unwrap();
        assert_eq!(cell.symbol(), "▀");
        assert!(matches!(cell.fg, Color::Rgb(..)));
        assert!(matches!(cell.bg, Color::Rgb(..)));
    }

    #[test]
    fn kitty_cells_are_single_width_placeholder_clusters() {
        let (img, upload) = encode(
            &gradient(100, 40),
            Size::new(10, 4),
            ImageMode::Kitty { tmux: false },
        )
        .unwrap();
        let upload = upload.unwrap();
        assert!(upload.starts_with("\x1b_Ga=T,U=1,f=100"));
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 4));
        Image::new(&img).render(buf.area, &mut buf);
        let first = buf.cell((0, 0)).unwrap();
        assert!(first.symbol().starts_with(PLACEHOLDER));
        assert_eq!(first.symbol().chars().count(), 3);
        let second = buf.cell((1, 0)).unwrap();
        assert!(second.symbol().starts_with(PLACEHOLDER));
        let id = img.kitty_id().unwrap();
        assert_eq!(
            first.fg,
            Color::Rgb((id >> 16) as u8, (id >> 8) as u8, id as u8)
        );
    }

    #[test]
    fn tmux_wrapping_doubles_escapes() {
        let wrapped = kitty_delete(7, true);
        assert!(wrapped.starts_with("\x1bPtmux;\x1b\x1b_G"));
        assert!(wrapped.ends_with("\x1b\x1b\\\x1b\\"));
    }
}
