//! A paragraph's text with its formatting, character by character.
//!
//! In Insert mode the app shows a paragraph as its text, with no tags
//! ([`sicompass_sdk::markup::field_text`]), and hands back the text as edited.
//! [`Rich::edit`] puts it back into the paragraph's inline markup: what was typed
//! takes the formatting of what it replaced, or of the character before it, and
//! everything else keeps its own. Ctrl+: formats a range with [`Rich::format`].
//! A picture inside the text takes no room in the field and stays where it is.

use sicompass_sdk::{markup, tags};

use crate::doc;

/// The formatting of one character: the inline elements round it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// The classes of the `<span>`s round it, in [`crate::styles::SPAN_CLASSES`]
    /// or not, sorted.
    pub classes: Vec<String>,
    /// Where the link round it goes.
    pub link: Option<String>,
}

/// One thing in a paragraph's text.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Char(char, Marks),
    /// A picture or a video, written as it goes into the markup.
    Atom(String, Marks),
}

impl Piece {
    fn marks_mut(&mut self) -> &mut Marks {
        match self {
            Piece::Char(_, m) | Piece::Atom(_, m) => m,
        }
    }
}

/// A paragraph's text and its formatting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rich {
    pieces: Vec<Piece>,
}

/// What Ctrl+: does to a range of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Underline,
    /// A span class: a colour (which replaces any other colour) or the highlight.
    Class(&'static str),
    Link(String),
    /// Every mark taken off.
    Plain,
}

impl Rich {
    /// The inline markup of a paragraph.
    pub fn parse(inline: &str) -> Rich {
        let mut rich = Rich::default();
        rich.walk(&markup::parse(inline), &Marks::default());
        rich
    }

    /// Text with no formatting, as typed.
    pub fn from_plain(text: &str) -> Rich {
        Rich {
            pieces: text
                .chars()
                .map(|c| Piece::Char(c, Marks::default()))
                .collect(),
        }
    }

    fn walk(&mut self, nodes: &[markup::Node], marks: &Marks) {
        for node in nodes {
            match node {
                markup::Node::Text(text) => {
                    let text = tags::strip_display(text);
                    self.pieces
                        .extend(text.chars().map(|c| Piece::Char(c, marks.clone())));
                }
                markup::Node::Element(e) if e.tag == "img" => {
                    let tag = doc::image_tag(
                        e.src.as_deref().unwrap_or_default(),
                        e.alt.as_deref().unwrap_or_default(),
                    );
                    self.pieces.push(Piece::Atom(tag, marks.clone()));
                }
                markup::Node::Element(e) if e.tag == "video" => {
                    let caption = tags::escape(&markup::field_text(&video_children(e)));
                    let tag = format!(
                        "<video src=\"{}\">{caption}</video>",
                        markup::escape_attribute(e.src.as_deref().unwrap_or_default())
                    );
                    self.pieces.push(Piece::Atom(tag, marks.clone()));
                }
                markup::Node::Element(e) => {
                    let mut inner = marks.clone();
                    match e.tag {
                        "b" => inner.bold = true,
                        "i" => inner.italic = true,
                        "u" => inner.underline = true,
                        "a" => inner.link = e.href.clone().or(inner.link),
                        _ => {}
                    }
                    if e.tag == "span" {
                        for class in &e.classes {
                            if !inner.classes.contains(class) {
                                inner.classes.push(class.clone());
                            }
                        }
                        inner.classes.sort();
                    }
                    self.walk(&e.children, &inner);
                }
            }
        }
    }

    /// The text, as the field shows it.
    pub fn plain(&self) -> String {
        self.pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Char(c, _) => Some(*c),
                Piece::Atom(..) => None,
            })
            .collect()
    }

    /// The piece index of each character of [`Rich::plain`].
    fn char_indices(&self) -> Vec<usize> {
        self.pieces
            .iter()
            .enumerate()
            .filter(|(_, p)| matches!(p, Piece::Char(..)))
            .map(|(i, _)| i)
            .collect()
    }

    fn marks_of_char(&self, index: usize) -> Option<Marks> {
        let at = *self.char_indices().get(index)?;
        match &self.pieces[at] {
            Piece::Char(_, m) => Some(m.clone()),
            Piece::Atom(..) => None,
        }
    }

    /// Make the text `new`. Every character that is in both keeps its
    /// formatting, so typing at several places before Enter loses none. What is
    /// typed over takes the formatting of what it replaces, what is typed in
    /// that of the character before it (or after it, at the start). Pictures
    /// stay. `false` when nothing changed.
    pub fn edit(&mut self, new: &str) -> bool {
        let old: Vec<char> = self.plain().chars().collect();
        let new: Vec<char> = new.chars().collect();
        if old == new {
            return false;
        }
        let chars = self.char_indices();
        let mut out: Vec<Piece> = Vec::with_capacity(self.pieces.len() + new.len());
        // The pieces up to here are in `out`.
        let mut next_piece = 0;
        // The formatting of the last character written, and of the last one
        // taken out since a character was kept.
        let mut before: Option<Marks> = None;
        let mut replaced: Option<Marks> = None;
        for op in diff(&old, &new) {
            match op {
                Op::Keep(c) | Op::Take(c) => {
                    let at = chars[c];
                    // The pictures before it stay.
                    out.extend(self.pieces[next_piece..at].iter().cloned());
                    next_piece = at + 1;
                    let marks = match &self.pieces[at] {
                        Piece::Char(_, m) | Piece::Atom(_, m) => m.clone(),
                    };
                    if matches!(op, Op::Keep(_)) {
                        out.push(self.pieces[at].clone());
                        before = Some(marks);
                        replaced = None;
                    } else if replaced.is_none() {
                        replaced = Some(marks);
                    }
                }
                Op::Put(ch, next_old) => {
                    let marks = replaced
                        .clone()
                        .or_else(|| before.clone())
                        .or_else(|| next_old.and_then(|c| self.marks_of_char(c)))
                        .unwrap_or_default();
                    before = Some(marks.clone());
                    out.push(Piece::Char(ch, marks));
                }
            }
        }
        out.extend(self.pieces[next_piece..].iter().cloned());
        self.pieces = out;
        true
    }

    /// Format the characters `from..to` of [`Rich::plain`], and the pictures
    /// among them.
    pub fn format(&mut self, from: usize, to: usize, format: &Format) {
        let chars = self.char_indices();
        let (Some(&first), Some(&last)) = (chars.get(from), chars.get(to.saturating_sub(1))) else {
            return;
        };
        if from >= to {
            return;
        }
        for piece in &mut self.pieces[first..=last] {
            let marks = piece.marks_mut();
            match format {
                Format::Bold => marks.bold = true,
                Format::Italic => marks.italic = true,
                Format::Underline => marks.underline = true,
                Format::Class(class) => {
                    if crate::styles::is_color(class) {
                        marks.classes.retain(|c| !crate::styles::is_color(c));
                    }
                    if !marks.classes.iter().any(|c| c == class) {
                        marks.classes.push((*class).to_owned());
                        marks.classes.sort();
                    }
                }
                Format::Link(href) => marks.link = Some(href.clone()),
                Format::Plain => *marks = Marks::default(),
            }
        }
    }

    /// The paragraph's inline markup.
    pub fn to_markup(&self) -> String {
        let mut out = String::new();
        let mut at = 0;
        while at < self.pieces.len() {
            let marks = match &self.pieces[at] {
                Piece::Char(_, m) | Piece::Atom(_, m) => m.clone(),
            };
            let mut end = at;
            let mut inside = String::new();
            while let Some(piece) = self.pieces.get(end) {
                match piece {
                    Piece::Char(c, m) if *m == marks => {
                        inside.push_str(&tags::escape(&c.to_string()));
                    }
                    Piece::Atom(tag, m) if *m == marks => inside.push_str(tag),
                    _ => break,
                }
                end += 1;
            }
            out.push_str(&wrap(&marks, &inside));
            at = end;
        }
        out
    }
}

/// `inside` in the elements `marks` stands for, the link outermost.
fn wrap(marks: &Marks, inside: &str) -> String {
    let mut open = String::new();
    let mut close = String::new();
    if let Some(href) = &marks.link {
        open.push_str(&format!("<a href=\"{}\">", markup::escape_attribute(href)));
        close.insert_str(0, "</a>");
    }
    if !marks.classes.is_empty() {
        open.push_str(&format!(
            "<span class=\"{}\">",
            markup::escape_attribute(&marks.classes.join(" "))
        ));
        close.insert_str(0, "</span>");
    }
    for (on, tag) in [
        (marks.bold, "b"),
        (marks.italic, "i"),
        (marks.underline, "u"),
    ] {
        if on {
            open.push_str(&format!("<{tag}>"));
            close.insert_str(0, &format!("</{tag}>"));
        }
    }
    format!("{open}{inside}{close}")
}

/// A video's caption, as markup.
fn video_children(e: &markup::Element) -> String {
    fn write(nodes: &[markup::Node], out: &mut String) {
        for node in nodes {
            match node {
                markup::Node::Text(t) => out.push_str(t),
                markup::Node::Element(e) => write(&e.children, out),
            }
        }
    }
    let mut out = String::new();
    write(&e.children, &mut out);
    out
}

/// One step from the old text to the new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    /// The old character at this index stays.
    Keep(usize),
    /// The old character at this index goes.
    Take(usize),
    /// This character is put in, before the old character at the index given.
    Put(char, Option<usize>),
}

/// The longest common subsequence's work, past which a change in the middle is
/// taken as all of it replaced. Two paragraphs of 2000 characters.
const MAX_DIFF_CELLS: usize = 4_000_000;

/// How `old` becomes `new`, keeping as many characters as can be kept (the
/// longest common subsequence of what lies between their common start and end).
fn diff(old: &[char], new: &[char]) -> Vec<Op> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - start;
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    let (o, n) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    let mut ops: Vec<Op> = (0..start).map(Op::Keep).collect();
    let next = |i: usize| (start + i < old.len()).then_some(start + i);
    if o.len().saturating_mul(n.len()) > MAX_DIFF_CELLS {
        ops.extend((0..o.len()).map(|i| Op::Take(start + i)));
        ops.extend(n.iter().map(|&c| Op::Put(c, next(o.len()))));
    } else {
        // lcs[i][j]: the longest common subsequence of o[i..] and n[j..].
        let width = n.len() + 1;
        let mut lcs = vec![0u32; (o.len() + 1) * width];
        for i in (0..o.len()).rev() {
            for j in (0..n.len()).rev() {
                lcs[i * width + j] = if o[i] == n[j] {
                    lcs[(i + 1) * width + j + 1] + 1
                } else {
                    lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < o.len() || j < n.len() {
            if i < o.len() && j < n.len() && o[i] == n[j] {
                ops.push(Op::Keep(start + i));
                i += 1;
                j += 1;
            } else if i < o.len()
                && (j == n.len() || lcs[(i + 1) * width + j] >= lcs[i * width + j + 1])
            {
                // On a tie, taken out before put in, so what is typed over is
                // known first.
                ops.push(Op::Take(start + i));
                i += 1;
            } else {
                ops.push(Op::Put(n[j], next(i)));
                j += 1;
            }
        }
    }
    ops.extend((old.len() - end..old.len()).map(Op::Keep));
    ops
}

/// The character offset of byte `at` in `text`, for a field's caret.
pub fn char_offset(text: &str, at: usize) -> usize {
    let at = at.min(text.len());
    text.char_indices().take_while(|(i, _)| *i < at).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edited(inline: &str, new: &str) -> String {
        let mut rich = Rich::parse(inline);
        rich.edit(new);
        rich.to_markup()
    }

    #[test]
    fn its_text_is_what_the_app_puts_in_the_field() {
        for inline in [
            "plain",
            "a <b>b</b> <i>c <u>d</u></i>",
            r#"x <span class="red highlight">y</span> <a href="u">z</a>"#,
            r#"pic <img src="a.png" alt="a"> after"#,
            r"1 \< 2",
            "",
        ] {
            assert_eq!(
                Rich::parse(inline).plain(),
                markup::field_text(inline),
                "{inline}"
            );
        }
    }

    #[test]
    fn markup_round_trips() {
        for inline in [
            "plain",
            "a <b>b</b> c",
            r#"<a href="https://x.org">x</a>"#,
            r#"one <img src="a.png" alt="a"> two"#,
            r"1 \< 2",
        ] {
            assert_eq!(Rich::parse(inline).to_markup(), inline);
        }
    }

    #[test]
    fn typing_keeps_the_formatting_round_it() {
        // At the end of a bold word: bold, as in any word processor.
        assert_eq!(edited("a <b>bc</b>", "a bcd"), "a <b>bcd</b>");
        // Before it, after a plain space: plain.
        assert_eq!(edited("a <b>bc</b>", "a xbc"), "a x<b>bc</b>");
        // Typed over a bold word: bold.
        assert_eq!(edited("a <b>bc</b> d", "a xy d"), "a <b>xy</b> d");
        // Taken out: the rest stays.
        assert_eq!(edited("a <i>bc</i> d", "a  d"), "a  d");
        assert_eq!(edited("<u>ab</u>", "<u>"), "<u>\\<u\\></u>");
    }

    /// Typing at several places before Enter: every character kept keeps its
    /// formatting.
    #[test]
    fn edits_at_both_ends_keep_the_middle() {
        assert_eq!(
            edited("a <b>bold</b> <i>z</i>", "x a bold zz!"),
            "x a <b>bold</b> <i>zz!</i>"
        );
        assert_eq!(edited("<b>Last</b>", "The Lastly"), "<b>The Lastly</b>");
        assert_eq!(
            edited("one <u>two</u> three", "one tw three"),
            "one <u>tw</u> three"
        );
    }

    #[test]
    fn a_typed_bracket_is_text() {
        assert_eq!(edited("", "1 < 2 <b>"), r"1 \< 2 \<b\>");
        assert_eq!(Rich::parse(r"1 \< 2 \<b\>").plain(), "1 < 2 <b>");
    }

    #[test]
    fn a_picture_stays_where_it_is() {
        let inline = r#"ab<img src="p.png" alt="p">cd"#;
        assert_eq!(edited(inline, "abd"), r#"ab<img src="p.png" alt="p">d"#);
        assert_eq!(edited(inline, "xabcd"), r#"xab<img src="p.png" alt="p">cd"#);
        assert_eq!(edited(inline, ""), r#"<img src="p.png" alt="p">"#);
    }

    #[test]
    fn nothing_changed_nothing_to_do() {
        let mut rich = Rich::parse("a <b>b</b>");
        assert!(!rich.edit("a b"));
    }

    #[test]
    fn a_range_is_formatted_and_a_colour_replaces_a_colour() {
        let mut rich = Rich::parse("one two three");
        rich.format(4, 7, &Format::Bold);
        assert_eq!(rich.to_markup(), "one <b>two</b> three");
        rich.format(4, 13, &Format::Class("red"));
        rich.format(8, 13, &Format::Class("green"));
        rich.format(8, 13, &Format::Class("highlight"));
        assert_eq!(
            rich.to_markup(),
            r#"one <span class="red"><b>two</b></span><span class="red"> </span><span class="green highlight">three</span>"#
        );
        rich.format(0, 13, &Format::Plain);
        assert_eq!(rich.to_markup(), "one two three");
        rich.format(0, 3, &Format::Link("https://x.org".into()));
        assert_eq!(
            rich.to_markup(),
            r#"<a href="https://x.org">one</a> two three"#
        );
    }

    #[test]
    fn a_caret_in_bytes_is_a_character_in_the_text() {
        assert_eq!(char_offset("één", 2), 1);
        assert_eq!(char_offset("één", 99), 3);
    }
}
