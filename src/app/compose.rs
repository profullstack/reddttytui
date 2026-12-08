//! The compose box: reply to a post or comment, or write a new post.
//!
//! Everything is reachable with arrows + Enter: ↑/↓ (and Tab) move between
//! fields, Enter on **Send** posts, Esc closes and keeps the draft. Ctrl+S
//! sends from any field.

use crate::app::ViewId;
use crate::providers::NewPost;

/// What the compose box will create.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposeTarget {
    /// A reply. `parent` is a fullname: `t3_<post>` or `t1_<comment>`.
    Comment {
        view: ViewId,
        parent: String,
        /// "the post" or "u/name", shown in the title.
        replying_to: String,
        /// The first line of what is being replied to, for context.
        quote: String,
    },
    Post,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposeField {
    Subreddit,
    Title,
    Kind,
    /// Self text (text post / comment) or the URL (link post).
    Body,
    Send,
    Cancel,
}

/// A one-line text input with a cursor (in chars).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineInput {
    pub value: String,
    pub cursor: usize,
}

impl LineInput {
    pub fn with(value: &str) -> Self {
        Self {
            value: value.to_string(),
            cursor: value.chars().count(),
        }
    }

    fn byte(&self, char_index: usize) -> usize {
        self.value
            .char_indices()
            .nth(char_index)
            .map(|(i, _)| i)
            .unwrap_or(self.value.len())
    }

    pub fn insert(&mut self, c: char) {
        if c.is_control() {
            return;
        }
        let at = self.byte(self.cursor);
        self.value.insert(at, c);
        self.cursor += 1;
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let (start, end) = (self.byte(self.cursor - 1), self.byte(self.cursor));
        self.value.replace_range(start..end, "");
        self.cursor -= 1;
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.value.chars().count() {
            return;
        }
        let (start, end) = (self.byte(self.cursor), self.byte(self.cursor + 1));
        self.value.replace_range(start..end, "");
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.value.chars().count());
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.chars().count();
    }
}

/// A multi-line editor. `cursor` is a char index into `text`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextArea {
    pub text: String,
    pub cursor: usize,
}

impl TextArea {
    fn chars(&self) -> Vec<char> {
        self.text.chars().collect()
    }

    fn set(&mut self, chars: &[char], cursor: usize) {
        self.text = chars.iter().collect();
        self.cursor = cursor.min(chars.len());
    }

    pub fn insert(&mut self, c: char) {
        if c.is_control() && c != '\n' {
            return;
        }
        let mut chars = self.chars();
        let at = self.cursor.min(chars.len());
        chars.insert(at, c);
        self.set(&chars, at + 1);
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let mut chars = self.chars();
        chars.remove(self.cursor - 1);
        let cursor = self.cursor - 1;
        self.set(&chars, cursor);
    }

    pub fn delete(&mut self) {
        let mut chars = self.chars();
        if self.cursor < chars.len() {
            chars.remove(self.cursor);
            let cursor = self.cursor;
            self.set(&chars, cursor);
        }
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.text.chars().count());
    }

    /// (line index, column) of the cursor in logical lines.
    fn line_col(&self) -> (usize, usize) {
        let mut line = 0;
        let mut col = 0;
        for (i, c) in self.text.chars().enumerate() {
            if i == self.cursor {
                break;
            }
            if c == '\n' {
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
        }
        (line, col)
    }

    fn lines(&self) -> Vec<Vec<char>> {
        self.text.split('\n').map(|l| l.chars().collect()).collect()
    }

    fn index_of(lines: &[Vec<char>], line: usize, col: usize) -> usize {
        lines[..line].iter().map(|l| l.len() + 1).sum::<usize>() + col.min(lines[line].len())
    }

    pub fn on_first_line(&self) -> bool {
        self.line_col().0 == 0
    }

    pub fn on_last_line(&self) -> bool {
        self.line_col().0 + 1 >= self.lines().len()
    }

    pub fn up(&mut self) {
        let (line, col) = self.line_col();
        if line > 0 {
            let lines = self.lines();
            self.cursor = Self::index_of(&lines, line - 1, col);
        }
    }

    pub fn down(&mut self) {
        let (line, col) = self.line_col();
        let lines = self.lines();
        if line + 1 < lines.len() {
            self.cursor = Self::index_of(&lines, line + 1, col);
        }
    }

    pub fn home(&mut self) {
        let (line, _) = self.line_col();
        self.cursor = Self::index_of(&self.lines(), line, 0);
    }

    pub fn end(&mut self) {
        let (line, _) = self.line_col();
        let lines = self.lines();
        self.cursor = Self::index_of(&lines, line, lines[line].len());
    }

    /// Hard-wrap to `width` columns. Returns the visual rows and the cursor's
    /// (row, column) among them.
    pub fn layout(&self, width: usize) -> (Vec<String>, (usize, usize)) {
        let width = width.max(1);
        let mut rows = Vec::new();
        let mut cursor = (0, 0);
        let mut index = 0;
        for line in self.lines() {
            let chunks: Vec<&[char]> = if line.is_empty() {
                vec![&[][..]]
            } else {
                line.chunks(width).collect()
            };
            let chunk_count = chunks.len();
            for (n, chunk) in chunks.into_iter().enumerate() {
                let start = index;
                let end = start + chunk.len();
                let last = n + 1 == chunk_count;
                let owns_cursor =
                    self.cursor >= start && (self.cursor < end || (last && self.cursor == end));
                if owns_cursor {
                    let col = self.cursor - start;
                    // A full last chunk with the cursor at its end wraps the
                    // cursor onto a fresh row.
                    cursor = if col == width {
                        (rows.len() + 1, 0)
                    } else {
                        (rows.len(), col)
                    };
                }
                rows.push(chunk.iter().collect());
                index = end;
            }
            index += 1; // the newline
        }
        if cursor.0 >= rows.len() {
            rows.push(String::new());
        }
        (rows, cursor)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposeModal {
    pub target: ComposeTarget,
    pub subreddit: LineInput,
    pub title: LineInput,
    /// Link post (URL) instead of a text post.
    pub link: bool,
    pub url: LineInput,
    pub body: TextArea,
    pub field: ComposeField,
    pub error: Option<String>,
    /// The request id while a send is in flight.
    pub sending: Option<u64>,
}

impl ComposeModal {
    pub fn reply(view: ViewId, parent: String, replying_to: String, quote: String) -> Self {
        Self::new(
            ComposeTarget::Comment {
                view,
                parent,
                replying_to,
                quote,
            },
            ComposeField::Body,
        )
    }

    pub fn new_post(subreddit: Option<&str>) -> Self {
        let mut modal = Self::new(
            ComposeTarget::Post,
            if subreddit.is_some() {
                ComposeField::Title
            } else {
                ComposeField::Subreddit
            },
        );
        modal.subreddit = LineInput::with(subreddit.unwrap_or(""));
        modal
    }

    fn new(target: ComposeTarget, field: ComposeField) -> Self {
        Self {
            target,
            subreddit: LineInput::default(),
            title: LineInput::default(),
            link: false,
            url: LineInput::default(),
            body: TextArea::default(),
            field,
            error: None,
            sending: None,
        }
    }

    pub fn is_post(&self) -> bool {
        self.target == ComposeTarget::Post
    }

    pub fn title_text(&self) -> String {
        match &self.target {
            ComposeTarget::Comment { replying_to, .. } => format!("Reply to {replying_to}"),
            ComposeTarget::Post => "New post".into(),
        }
    }

    /// Fields in focus order.
    pub fn fields(&self) -> Vec<ComposeField> {
        if self.is_post() {
            vec![
                ComposeField::Subreddit,
                ComposeField::Title,
                ComposeField::Kind,
                ComposeField::Body,
                ComposeField::Send,
                ComposeField::Cancel,
            ]
        } else {
            vec![ComposeField::Body, ComposeField::Send, ComposeField::Cancel]
        }
    }

    pub fn focus_next(&mut self, forward: bool) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.field).unwrap_or(0) as isize;
        let len = fields.len() as isize;
        let next = if forward { at + 1 } else { at - 1 };
        self.field = fields[next.rem_euclid(len) as usize];
    }

    /// The single-line input behind the focused field, if any.
    pub fn line_mut(&mut self) -> Option<&mut LineInput> {
        match self.field {
            ComposeField::Subreddit => Some(&mut self.subreddit),
            ComposeField::Title => Some(&mut self.title),
            ComposeField::Body if self.link => Some(&mut self.url),
            _ => None,
        }
    }

    /// Whether the focused field is the multi-line editor.
    pub fn in_text_area(&self) -> bool {
        self.field == ComposeField::Body && !self.link
    }

    pub fn has_content(&self) -> bool {
        !self.body.text.trim().is_empty()
            || !self.title.value.trim().is_empty()
            || !self.url.value.trim().is_empty()
    }

    pub fn paste(&mut self, text: &str) {
        if self.in_text_area() {
            for c in text.replace("\r\n", "\n").chars() {
                self.body.insert(c);
            }
        } else if let Some(line) = self.line_mut() {
            for c in text.chars().filter(|c| !c.is_control()) {
                line.insert(c);
            }
        }
        self.error = None;
    }

    /// Validate and build the post to send.
    pub fn new_post_request(&self) -> Result<NewPost, (ComposeField, String)> {
        let subreddit = self
            .subreddit
            .value
            .trim()
            .trim_start_matches("/r/")
            .trim_start_matches("r/")
            .trim_end_matches('/')
            .to_string();
        if subreddit.is_empty() {
            return Err((ComposeField::Subreddit, "Pick a subreddit.".into()));
        }
        if self.title.value.trim().is_empty() {
            return Err((ComposeField::Title, "A post needs a title.".into()));
        }
        let url = if self.link {
            let url = self.url.value.trim();
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err((
                    ComposeField::Body,
                    "A link post needs a URL starting with https://".into(),
                ));
            }
            Some(url.to_string())
        } else {
            None
        };
        Ok(NewPost {
            subreddit,
            title: self.title.value.trim().to_string(),
            url,
            body: self.body.text.clone(),
        })
    }

    /// Validate a reply. Returns the parent fullname and the text.
    pub fn comment_request(&self) -> Result<(String, String), (ComposeField, String)> {
        let ComposeTarget::Comment { parent, .. } = &self.target else {
            return Err((ComposeField::Body, "Not a reply.".into()));
        };
        if self.body.text.trim().is_empty() {
            return Err((ComposeField::Body, "Write something first.".into()));
        }
        Ok((parent.clone(), self.body.text.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(text: &str) -> TextArea {
        TextArea {
            text: text.into(),
            cursor: text.chars().count(),
        }
    }

    #[test]
    fn text_area_edits_and_moves_between_lines() {
        let mut a = TextArea::default();
        for c in "hello\nworld".chars() {
            a.insert(c);
        }
        assert_eq!(a.text, "hello\nworld");
        assert!(a.on_last_line());
        a.up();
        assert!(a.on_first_line());
        assert_eq!(a.cursor, 5);
        a.home();
        assert_eq!(a.cursor, 0);
        a.down();
        assert_eq!(a.cursor, 6);
        a.end();
        a.backspace();
        assert_eq!(a.text, "hello\nworl");
    }

    #[test]
    fn up_keeps_the_column_when_the_line_is_long_enough() {
        let mut a = area("abcdef\nxy");
        a.up();
        assert_eq!(a.cursor, 2);
    }

    #[test]
    fn layout_wraps_and_places_the_cursor() {
        let a = area("abcdefgh\nij");
        let (rows, cursor) = a.layout(4);
        assert_eq!(rows, vec!["abcd", "efgh", "ij"]);
        assert_eq!(cursor, (2, 2));

        let b = area("abcd");
        let (rows, cursor) = b.layout(4);
        assert_eq!(rows, vec!["abcd", ""]);
        assert_eq!(cursor, (1, 0));

        let empty = TextArea::default();
        assert_eq!(empty.layout(10), (vec![String::new()], (0, 0)));
    }

    #[test]
    fn post_validation_points_at_the_missing_field() {
        let mut m = ComposeModal::new_post(None);
        assert_eq!(m.field, ComposeField::Subreddit);
        assert_eq!(m.new_post_request().unwrap_err().0, ComposeField::Subreddit);
        m.subreddit = LineInput::with("r/rust/");
        assert_eq!(m.new_post_request().unwrap_err().0, ComposeField::Title);
        m.title = LineInput::with("Hi");
        m.link = true;
        assert_eq!(m.new_post_request().unwrap_err().0, ComposeField::Body);
        m.url = LineInput::with("https://example.com");
        let post = m.new_post_request().unwrap();
        assert_eq!(post.subreddit, "rust");
        assert_eq!(post.url.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn focus_cycles_through_fields() {
        let mut m = ComposeModal::reply(ViewId(1), "t3_a".into(), "the post".into(), "".into());
        assert_eq!(m.field, ComposeField::Body);
        m.focus_next(true);
        assert_eq!(m.field, ComposeField::Send);
        m.focus_next(true);
        m.focus_next(true);
        assert_eq!(m.field, ComposeField::Body);
        m.focus_next(false);
        assert_eq!(m.field, ComposeField::Cancel);
    }
}
