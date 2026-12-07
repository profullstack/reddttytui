//! Styled text: spans make lines, lines make text.

use std::borrow::Cow;

use super::layout::Alignment;
use super::style::Style;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span<'a> {
    pub content: Cow<'a, str>,
    pub style: Style,
}

impl<'a> Span<'a> {
    pub fn raw(content: impl Into<Cow<'a, str>>) -> Span<'a> {
        Span {
            content: content.into(),
            style: Style::new(),
        }
    }

    pub fn styled(content: impl Into<Cow<'a, str>>, style: impl Into<Style>) -> Span<'a> {
        Span {
            content: content.into(),
            style: style.into(),
        }
    }

    pub fn style(mut self, style: impl Into<Style>) -> Span<'a> {
        self.style = style.into();
        self
    }

    pub fn width(&self) -> usize {
        hqtui::string_width(&self.content)
    }

    pub fn into_owned(self) -> Span<'static> {
        Span {
            content: Cow::Owned(self.content.into_owned()),
            style: self.style,
        }
    }
}

impl<'a> From<&'a str> for Span<'a> {
    fn from(s: &'a str) -> Span<'a> {
        Span::raw(s)
    }
}
impl From<String> for Span<'static> {
    fn from(s: String) -> Span<'static> {
        Span::raw(s)
    }
}
impl<'a> From<&'a String> for Span<'a> {
    fn from(s: &'a String) -> Span<'a> {
        Span::raw(s.as_str())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Line<'a> {
    pub spans: Vec<Span<'a>>,
    pub style: Style,
    pub alignment: Option<Alignment>,
}

impl<'a> Line<'a> {
    pub fn raw(content: impl Into<Cow<'a, str>>) -> Line<'a> {
        Line::from(vec![Span::raw(content)])
    }

    pub fn styled(content: impl Into<Cow<'a, str>>, style: impl Into<Style>) -> Line<'a> {
        Line::from(vec![Span::styled(content, style)])
    }

    pub fn style(mut self, style: impl Into<Style>) -> Line<'a> {
        self.style = style.into();
        self
    }

    pub fn alignment(mut self, alignment: Alignment) -> Line<'a> {
        self.alignment = Some(alignment);
        self
    }
    pub fn centered(self) -> Line<'a> {
        self.alignment(Alignment::Center)
    }
    pub fn right_aligned(self) -> Line<'a> {
        self.alignment(Alignment::Right)
    }
    pub fn left_aligned(self) -> Line<'a> {
        self.alignment(Alignment::Left)
    }

    pub fn width(&self) -> usize {
        self.spans.iter().map(Span::width).sum()
    }

    pub fn push_span(&mut self, span: impl Into<Span<'a>>) {
        self.spans.push(span.into());
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Span<'a>> {
        self.spans.iter()
    }

    /// Plain text with styles dropped.
    pub fn plain(&self) -> String {
        self.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    pub fn into_owned(self) -> Line<'static> {
        Line {
            spans: self.spans.into_iter().map(Span::into_owned).collect(),
            style: self.style,
            alignment: self.alignment,
        }
    }
}

impl std::fmt::Display for Line<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for span in &self.spans {
            f.write_str(&span.content)?;
        }
        Ok(())
    }
}

impl<'a> From<Vec<Span<'a>>> for Line<'a> {
    fn from(spans: Vec<Span<'a>>) -> Line<'a> {
        Line {
            spans,
            style: Style::new(),
            alignment: None,
        }
    }
}
impl<'a> From<Span<'a>> for Line<'a> {
    fn from(span: Span<'a>) -> Line<'a> {
        Line::from(vec![span])
    }
}
impl<'a> From<&'a str> for Line<'a> {
    fn from(s: &'a str) -> Line<'a> {
        Line::from(vec![Span::raw(s)])
    }
}
impl From<String> for Line<'static> {
    fn from(s: String) -> Line<'static> {
        Line::from(vec![Span::raw(s)])
    }
}
impl<'a> From<&'a String> for Line<'a> {
    fn from(s: &'a String) -> Line<'a> {
        Line::from(vec![Span::raw(s.as_str())])
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Text<'a> {
    pub lines: Vec<Line<'a>>,
    pub style: Style,
    pub alignment: Option<Alignment>,
}

impl<'a> Text<'a> {
    pub fn raw(content: impl Into<Cow<'a, str>>) -> Text<'a> {
        match content.into() {
            Cow::Borrowed(s) => Text::from(s.split('\n').map(Line::from).collect::<Vec<_>>()),
            Cow::Owned(s) => Text::from(
                s.split('\n')
                    .map(|l| Line::from(l.to_string()))
                    .collect::<Vec<_>>(),
            ),
        }
    }

    pub fn style(mut self, style: impl Into<Style>) -> Text<'a> {
        self.style = style.into();
        self
    }

    pub fn height(&self) -> usize {
        self.lines.len()
    }

    pub fn width(&self) -> usize {
        self.lines.iter().map(Line::width).max().unwrap_or(0)
    }
}

impl<'a> From<Vec<Line<'a>>> for Text<'a> {
    fn from(lines: Vec<Line<'a>>) -> Text<'a> {
        Text {
            lines,
            style: Style::new(),
            alignment: None,
        }
    }
}
impl<'a> From<Line<'a>> for Text<'a> {
    fn from(line: Line<'a>) -> Text<'a> {
        Text::from(vec![line])
    }
}
impl<'a> From<Span<'a>> for Text<'a> {
    fn from(span: Span<'a>) -> Text<'a> {
        Text::from(vec![Line::from(span)])
    }
}
impl<'a> From<Vec<Span<'a>>> for Text<'a> {
    fn from(spans: Vec<Span<'a>>) -> Text<'a> {
        Text::from(vec![Line::from(spans)])
    }
}
impl<'a> From<&'a str> for Text<'a> {
    fn from(s: &'a str) -> Text<'a> {
        Text::raw(s)
    }
}
impl From<String> for Text<'static> {
    fn from(s: String) -> Text<'static> {
        Text::raw(s)
    }
}
impl<'a> From<&'a String> for Text<'a> {
    fn from(s: &'a String) -> Text<'a> {
        Text::raw(s.as_str())
    }
}
