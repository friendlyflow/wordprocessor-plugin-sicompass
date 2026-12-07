//! The document laid out on pages: where every line, picture and marker goes.
//!
//! One layout, two uses: the page on `d` ([`crate::page`]) draws it on a canvas, and
//! the PDF ([`crate::pdf`]) writes it, so what is exported is what was shown. Units
//! are points (1/72 inch), the page's top left at 0, 0, `y` growing down.
//!
//! A paragraph's text is broken into lines at spaces, measured in the faces it is
//! drawn in ([`crate::fonts`]). A word too long for a line is broken where it has to
//! be. Lines go down the page until the next would pass the bottom margin, and on
//! to the next page. A picture that does not fit what is left of a page starts the
//! next one, and one taller than a page is made smaller to fit.

use std::path::{Path, PathBuf};

use sicompass_sdk::ff::Node;
use sicompass_sdk::markup;

use crate::doc::{self, Block, Settings};
use crate::fonts::{self, FontSet};
use crate::styles::{self, Align};

pub const PT_PER_MM: f32 = 72.0 / 25.4;
pub const TEXT_COLOR: u32 = 0x000000FF;

/// One thing on a page.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A run of text in one style, its baseline at `y`, `size` the em.
    Text {
        x: f32,
        y: f32,
        size: f32,
        /// The family as the document names it, which is what the app looks up.
        family: String,
        bold: bool,
        italic: bool,
        underline: bool,
        color: u32,
        text: String,
    },
    /// A colour behind text (a highlight).
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: u32,
    },
    /// A picture, scaled into its box.
    Image {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        src: PathBuf,
        alt: String,
    },
}

/// One page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub items: Vec<Item>,
    /// The paragraph the page starts in (its node path), for leaving the page view
    /// onto it.
    pub first: Option<Vec<usize>>,
    /// What the page says, in reading order, for the screen reader.
    pub text: String,
}

/// The whole document laid out.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The page's size, in points.
    pub width: f32,
    pub height: f32,
    pub pages: Vec<Page>,
}

/// A run of text in one style, before it is broken into lines.
#[derive(Debug, Clone, PartialEq)]
struct Run {
    text: String,
    style: RunStyle,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct RunStyle {
    bold: bool,
    italic: bool,
    underline: bool,
    color: Option<u32>,
    background: Option<u32>,
}

/// What a paragraph holds: text, and pictures among it.
enum Piece {
    Text(Vec<Run>),
    Picture { src: String, alt: String },
}

/// Inline markup as runs, a picture cutting the text where it is.
fn pieces(inline: &str, base: RunStyle) -> Vec<Piece> {
    let mut out = vec![Piece::Text(Vec::new())];
    collect(&markup::parse(inline), base, &mut out);
    out.retain(|p| !matches!(p, Piece::Text(runs) if runs.is_empty()));
    out
}

fn collect(nodes: &[markup::Node], style: RunStyle, out: &mut Vec<Piece>) {
    for node in nodes {
        match node {
            markup::Node::Text(text) => {
                let text = sicompass_sdk::tags::strip_display(text);
                if text.is_empty() {
                    continue;
                }
                if !matches!(out.last(), Some(Piece::Text(_))) {
                    out.push(Piece::Text(Vec::new()));
                }
                if let Some(Piece::Text(runs)) = out.last_mut() {
                    runs.push(Run { text, style });
                }
            }
            markup::Node::Element(e) if e.tag == "img" => {
                if let Some(src) = &e.src {
                    out.push(Piece::Picture {
                        src: src.clone(),
                        alt: e.alt.clone().unwrap_or_default(),
                    });
                }
            }
            markup::Node::Element(e) => {
                let mut inner = style;
                match e.tag {
                    "b" | "h1" | "h2" | "h3" => inner.bold = true,
                    "i" => inner.italic = true,
                    "u" => inner.underline = true,
                    "a" => {
                        inner.underline = true;
                        inner.color = Some(styles::LINK_COLOR);
                    }
                    _ => {}
                }
                for class in &e.classes {
                    if let Some(span) = styles::span_class(class) {
                        inner.color = span.color.or(inner.color);
                        inner.background = span.background.or(inner.background);
                    }
                }
                collect(&e.children, inner, out);
            }
        }
    }
}

/// A piece of a line: text in one style, where it starts and how wide it is.
#[derive(Debug, Clone)]
struct Frag {
    text: String,
    style: RunStyle,
    width: f32,
}

/// One line, its fragments in order.
#[derive(Debug, Default)]
struct Line {
    frags: Vec<Frag>,
    width: f32,
}

/// The layout's state as it goes down the pages.
struct Pen<'a> {
    settings: &'a Settings,
    fonts: &'a mut FontSet,
    width: f32,
    height: f32,
    margin: f32,
    y: f32,
    pages: Vec<Page>,
    /// The paragraph being laid out, for each page's `first`.
    current: Vec<usize>,
}

impl Pen<'_> {
    fn page(&mut self) -> &mut Page {
        if self.pages.is_empty() {
            self.new_page();
        }
        self.pages.last_mut().expect("a page")
    }

    fn new_page(&mut self) {
        self.pages.push(Page {
            first: Some(self.current.clone()),
            ..Page::default()
        });
        self.y = self.margin;
    }

    fn bottom(&self) -> f32 {
        self.height - self.margin
    }

    /// Room for `h` more on this page, or the next one. A page with nothing on it
    /// takes anything, so a line taller than a page is not pushed on for ever.
    fn room_for(&mut self, h: f32) {
        let empty = self.pages.last().is_none_or(|p| p.items.is_empty());
        if self.pages.is_empty() || (self.y + h > self.bottom() && !empty) {
            self.new_page();
        }
    }

    fn say(&mut self, text: &str) {
        let page = self.page();
        if !page.text.is_empty() {
            page.text.push(' ');
        }
        page.text.push_str(text.trim());
    }
}

/// How a paragraph's text is set.
struct Setting<'a> {
    family: &'a str,
    size: f32,
    line_h: f32,
    left: f32,
    right: f32,
    align: Align,
}

/// Lay the document at `root` out, its settings from its header, pictures found
/// relative to `base` (the document's folder), their sizes from `picture_size`.
pub fn lay_out(
    root: &Node,
    base: &Path,
    fonts: &mut FontSet,
    picture_size: &dyn Fn(&Path) -> Option<(u32, u32)>,
) -> Layout {
    let settings = doc::settings(root);
    let (w_mm, h_mm) = settings.page_mm();
    let (width, height) = (w_mm * PT_PER_MM, h_mm * PT_PER_MM);
    let margin = (settings.margin_mm * PT_PER_MM)
        .min(width / 3.0)
        .min(height / 3.0);
    let mut pen = Pen {
        settings: &settings,
        fonts,
        width,
        height,
        margin,
        y: margin,
        pages: Vec::new(),
        current: Vec::new(),
    };
    for para in doc::flow(root) {
        pen.current = para.path.clone();
        paragraph(&mut pen, &para, base, picture_size);
    }
    if pen.pages.is_empty() {
        pen.new_page();
    }
    Layout {
        width,
        height,
        pages: pen.pages,
    }
}

fn paragraph(
    pen: &mut Pen,
    para: &doc::Flow,
    base: &Path,
    picture_size: &dyn Fn(&Path) -> Option<(u32, u32)>,
) {
    let block = &para.block;
    let style = block.style();
    let base_size = pen.settings.font_size_pt;
    let size = base_size * style.size;
    let family = if style.heading {
        pen.settings.heading_family().to_owned()
    } else {
        pen.settings.font.clone()
    };
    let indent_step = base_size * 1.8;
    let left = pen.margin + style.indent * base_size + para.depth as f32 * indent_step;
    let right = pen.width - pen.margin - style.indent * base_size;
    if block.has_class(styles::PAGE_BREAK) && pen.pages.last().is_some_and(|p| !p.items.is_empty())
    {
        pen.new_page();
    }
    if pen.y > pen.margin {
        pen.y += style.before * size;
    }
    let set = Setting {
        family: &family,
        size,
        line_h: size * pen.settings.line_height,
        left,
        right: right.max(left + size),
        align: styles::align_of(&block.classes),
    };
    let base_style = RunStyle {
        bold: style.bold,
        italic: style.italic,
        ..RunStyle::default()
    };
    let mut parts = pieces(&block.inline, base_style);
    if parts.is_empty() {
        // An empty paragraph is an empty line, as in any word processor.
        parts.push(Piece::Text(vec![Run {
            text: String::new(),
            style: base_style,
        }]));
    }
    let mut marker = para.marker.clone();
    for piece in parts {
        match piece {
            Piece::Text(runs) => {
                text_lines(pen, &set, &runs, marker.take());
            }
            Piece::Picture { src, alt } => {
                let share = if block.is_picture() {
                    styles::picture_width(&block.classes)
                } else {
                    styles::picture_width(&[])
                };
                picture(pen, &set, base, &src, &alt, share, picture_size);
                marker = None;
            }
        }
    }
    pen.y += style.after * size;
}

/// `runs` broken into lines of `set`, laid down the page. `marker` goes before the
/// first line, in the space left of it.
fn text_lines(pen: &mut Pen, set: &Setting, runs: &[Run], marker: Option<String>) {
    let lines = break_lines(pen.fonts, set, runs);
    let mut marker = marker;
    for line in lines {
        pen.room_for(set.line_h);
        let top = pen.y;
        let mut ascent: f32 = 0.0;
        let mut descent: f32 = 0.0;
        for frag in &line.frags {
            let face = pen
                .fonts
                .face(set.family, frag.style.bold, frag.style.italic);
            ascent = ascent.max(face.ascender(set.size));
            descent = descent.max(face.descender(set.size));
        }
        if line.frags.is_empty() {
            let face = pen.fonts.face(set.family, false, false);
            ascent = face.ascender(set.size);
            descent = face.descender(set.size);
        }
        let baseline = top + ((set.line_h - (ascent + descent)) / 2.0).max(0.0) + ascent;
        let free = (set.right - set.left - line.width).max(0.0);
        let mut x = set.left
            + match set.align {
                Align::Left => 0.0,
                Align::Center => free / 2.0,
                Align::Right => free,
            };
        if let Some(m) = marker.take() {
            let face = pen.fonts.face(set.family, false, false);
            let mw = fonts::width(&face, &m, set.size);
            let gap = set.size * 0.5;
            let item = Item::Text {
                x: set.left - mw - gap,
                y: baseline,
                size: set.size,
                family: set.family.to_owned(),
                bold: false,
                italic: false,
                underline: false,
                color: TEXT_COLOR,
                text: m.clone(),
            };
            pen.page().items.push(item);
            pen.say(&m);
        }
        let mut said = String::new();
        for frag in line.frags {
            if let Some(back) = frag.style.background {
                pen.page().items.push(Item::Rect {
                    x,
                    y: baseline - ascent,
                    w: frag.width,
                    h: ascent + descent,
                    color: back,
                });
            }
            said.push_str(&frag.text);
            if !frag.text.trim().is_empty() {
                pen.page().items.push(Item::Text {
                    x,
                    y: baseline,
                    size: set.size,
                    family: set.family.to_owned(),
                    bold: frag.style.bold,
                    italic: frag.style.italic,
                    underline: frag.style.underline,
                    color: frag.style.color.unwrap_or(TEXT_COLOR),
                    text: frag.text,
                });
            }
            x += frag.width;
        }
        pen.say(&said);
        pen.y = top + set.line_h;
    }
}

/// `runs` broken into lines no wider than `set` allows, at spaces where it can.
fn break_lines(fonts: &mut FontSet, set: &Setting, runs: &[Run]) -> Vec<Line> {
    let max = set.right - set.left;
    let mut lines = vec![Line::default()];
    // Words with the space after them, each a list of styled pieces: a word can
    // change style halfway (`un<b>break</b>able`).
    let mut words: Vec<Vec<(String, RunStyle)>> = vec![Vec::new()];
    for run in runs {
        for (i, part) in run.text.split('\n').enumerate() {
            if i > 0 {
                // A newline typed with Ctrl+Enter: a line of its own.
                words.push(vec![("\n".to_owned(), run.style)]);
                words.push(Vec::new());
            }
            let mut rest = part;
            while !rest.is_empty() {
                let cut = rest.find(' ').map_or(rest.len(), |at| at + 1);
                let (piece, after) = rest.split_at(cut);
                words
                    .last_mut()
                    .expect("a word")
                    .push((piece.to_owned(), run.style));
                if piece.ends_with(' ') {
                    words.push(Vec::new());
                }
                rest = after;
            }
        }
    }
    for word in words.into_iter().filter(|w| !w.is_empty()) {
        if word.len() == 1 && word[0].0 == "\n" {
            lines.push(Line::default());
            continue;
        }
        let measured: Vec<Frag> = word
            .into_iter()
            .map(|(text, style)| {
                let face = fonts.face(set.family, style.bold, style.italic);
                let width = fonts::width(&face, &text, set.size);
                Frag { text, style, width }
            })
            .collect();
        // Its width without the space it ends in, which may hang past the edge.
        let ink: f32 = measured
            .iter()
            .map(|f| {
                if f.text.ends_with(' ') {
                    let face = fonts.face(set.family, f.style.bold, f.style.italic);
                    fonts::width(&face, f.text.trim_end_matches(' '), set.size)
                } else {
                    f.width
                }
            })
            .sum();
        let line = lines.last_mut().expect("a line");
        if line.width + ink > max && !line.frags.is_empty() {
            lines.push(Line::default());
        }
        if ink > max {
            // Longer than a line: as many characters as fit, then the next line.
            for frag in measured {
                let face = fonts.face(set.family, frag.style.bold, frag.style.italic);
                for ch in frag.text.chars() {
                    let w = fonts::width(&face, ch.encode_utf8(&mut [0; 4]), set.size);
                    let line = lines.last_mut().expect("a line");
                    if line.width + w > max && !line.frags.is_empty() && ch != ' ' {
                        lines.push(Line::default());
                    }
                    push_frag(
                        lines.last_mut().expect("a line"),
                        Frag {
                            text: ch.to_string(),
                            style: frag.style,
                            width: w,
                        },
                    );
                }
            }
            continue;
        }
        let line = lines.last_mut().expect("a line");
        for frag in measured {
            push_frag(line, frag);
        }
    }
    for line in &mut lines {
        // The space a line ends in takes no room: it would push a centred or
        // right-aligned line off its place.
        if let Some(last) = line.frags.last_mut() {
            let trimmed = last.text.trim_end_matches(' ').len();
            if trimmed < last.text.len() {
                let face = fonts.face(set.family, last.style.bold, last.style.italic);
                last.text.truncate(trimmed);
                let w = fonts::width(&face, &last.text, set.size);
                line.width -= last.width - w;
                last.width = w;
            }
        }
    }
    lines
}

/// Add `frag` to `line`, joined to the fragment before when the style is the same,
/// so a line is a few runs and not a run per word.
fn push_frag(line: &mut Line, frag: Frag) {
    line.width += frag.width;
    if let Some(last) = line.frags.last_mut()
        && last.style == frag.style
    {
        last.text.push_str(&frag.text);
        last.width += frag.width;
        return;
    }
    line.frags.push(frag);
}

/// A picture `share` of the text's width, as tall as its shape makes it, no taller
/// than a page's text.
fn picture(
    pen: &mut Pen,
    set: &Setting,
    base: &Path,
    src: &str,
    alt: &str,
    share: f32,
    picture_size: &dyn Fn(&Path) -> Option<(u32, u32)>,
) {
    let path = resolve(base, src);
    let avail = set.right - set.left;
    let mut w = avail * share;
    let (pw, ph) = picture_size(&path).unwrap_or((4, 3));
    let mut h = w * ph.max(1) as f32 / pw.max(1) as f32;
    let most = pen.bottom() - pen.margin;
    if h > most {
        w *= most / h;
        h = most;
    }
    pen.room_for(h);
    let x = set.left
        + match set.align {
            Align::Left => 0.0,
            Align::Center => (avail - w) / 2.0,
            Align::Right => avail - w,
        };
    let y = pen.y;
    pen.page().items.push(Item::Image {
        x,
        y,
        w,
        h,
        src: path,
        alt: alt.to_owned(),
    });
    pen.say(alt);
    pen.y = y + h + set.size * 0.3;
}

/// A picture's `src` as a path: as it is when absolute, else from the document's
/// folder.
pub fn resolve(base: &Path, src: &str) -> PathBuf {
    let path = Path::new(src);
    // `has_root` too: on Windows `/abs/a.png` has no drive, so it is not
    // absolute, but it is not in the document's folder either.
    if path.is_absolute() || path.has_root() || src.starts_with('/') {
        path.to_owned()
    } else {
        // A document keeps `/` between folders, as HTML does. Joined one folder
        // at a time, so the path has the computer's own separator (`\` on
        // Windows) all the way along.
        src.split(['/', '\\'])
            .filter(|part| !part.is_empty())
            .fold(base.to_owned(), |path, part| path.join(part))
    }
}

/// The size of the picture at `path`, read from its header.
pub fn picture_size(path: &Path) -> Option<(u32, u32)> {
    image::image_dimensions(path).ok()
}

/// The page a paragraph is on: the last page that starts at or before it.
pub fn page_of(layout: &Layout, path: &[usize]) -> usize {
    layout
        .pages
        .iter()
        .rposition(|p| p.first.as_deref().is_some_and(|f| f <= path))
        .unwrap_or(0)
}

/// The block of a node, for whoever lays one out alone.
pub fn block_of(node: &Node) -> Block {
    Block::parse(&node.content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sicompass_sdk::ff::Node;

    fn doc(paragraphs: &[&str]) -> Node {
        let mut children = vec![Settings::default().to_header()];
        children.extend(paragraphs.iter().map(|p| Node::new(*p)));
        Node::branch("", children)
    }

    fn texts(page: &Page) -> Vec<String> {
        page.items
            .iter()
            .filter_map(|i| match i {
                Item::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn no_pictures(_: &Path) -> Option<(u32, u32)> {
        None
    }

    fn lay(root: &Node) -> Layout {
        lay_out(
            root,
            Path::new("/docs"),
            &mut FontSet::app_only(),
            &no_pictures,
        )
    }

    #[test]
    fn an_a4_page_is_595_by_842_points() {
        let l = lay(&doc(&["<p>Hi</p>"]));
        assert!((l.width - 595.28).abs() < 0.1 && (l.height - 841.89).abs() < 0.1);
        assert_eq!(l.pages.len(), 1);
        assert_eq!(texts(&l.pages[0]), ["Hi"]);
        assert_eq!(l.pages[0].text, "Hi");
        assert_eq!(l.pages[0].first, Some(vec![1]));
    }

    #[test]
    fn a_long_paragraph_wraps_at_spaces_within_the_margins() {
        let words = "word ".repeat(100);
        let l = lay(&doc(&[&format!("<p>{words}</p>")]));
        let lines = texts(&l.pages[0]);
        assert!(lines.len() > 3, "{lines:?}");
        // 11pt mono: 0.602 em a character, so a 160mm line holds 68 of them.
        let per_line =
            (160.0 * PT_PER_MM / (11.0 * sicompass_sdk::fonts::APP_FONT_ADVANCE)) as usize;
        for line in &lines[..lines.len() - 1] {
            assert!(line.len() <= per_line, "{} > {per_line}", line.len());
            assert!(
                line.len() + 5 > per_line,
                "a line has room for another word"
            );
            assert!(line.ends_with("word"), "no trailing space: {line:?}");
        }
        for item in &l.pages[0].items {
            if let Item::Text { x, .. } = item {
                assert!((*x - 25.0 * PT_PER_MM).abs() < 0.01);
            }
        }
    }

    #[test]
    fn styles_change_the_runs_and_not_the_words() {
        let l = lay(&doc(&[
            "<p>a <b>bold</b> and <i>it</i> <u>u</u> <span class=\"red\">r</span></p>",
        ]));
        let runs: Vec<(String, bool, bool, bool, u32)> = l.pages[0]
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Text {
                    text,
                    bold,
                    italic,
                    underline,
                    color,
                    ..
                } => Some((text.clone(), *bold, *italic, *underline, *color)),
                _ => None,
            })
            .collect();
        assert_eq!(runs[0], ("a ".to_owned(), false, false, false, TEXT_COLOR));
        assert_eq!(runs[1], ("bold".to_owned(), true, false, false, TEXT_COLOR));
        assert!(runs.iter().any(|r| r.0 == "it" && r.2));
        assert!(runs.iter().any(|r| r.0 == "u" && r.3));
        assert!(runs.iter().any(|r| r.0 == "r" && r.4 == 0xC62828FF));
    }

    #[test]
    fn a_heading_is_bigger_and_bold() {
        let l = lay(&doc(&["<h1>Big</h1>", "<p>small</p>"]));
        let sizes: Vec<(f32, bool)> = l.pages[0]
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Text { size, bold, .. } => Some((*size, *bold)),
                _ => None,
            })
            .collect();
        assert!((sizes[0].0 - 11.0 * 1.7).abs() < 1e-3 && sizes[0].1);
        assert!((sizes[1].0 - 11.0).abs() < 1e-3 && !sizes[1].1);
    }

    #[test]
    fn centred_and_right_aligned_lines_end_where_they_should() {
        let l = lay(&doc(&[
            "<p class=\"right\">end</p>",
            "<p class=\"center\">mid</p>",
        ]));
        let xs: Vec<f32> = l.pages[0]
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Text { x, .. } => Some(*x),
                _ => None,
            })
            .collect();
        let w = 3.0 * 11.0 * sicompass_sdk::fonts::APP_FONT_ADVANCE;
        let right_edge = l.width - 25.0 * PT_PER_MM;
        assert!((xs[0] + w - right_edge).abs() < 0.01);
        assert!((xs[1] - (l.width - w) / 2.0).abs() < 0.01);
    }

    #[test]
    fn many_paragraphs_flow_onto_more_pages_and_each_page_knows_where_it_starts() {
        let paras: Vec<String> = (0..120).map(|i| format!("<p>paragraph {i}</p>")).collect();
        let refs: Vec<&str> = paras.iter().map(String::as_str).collect();
        let l = lay(&doc(&refs));
        assert!(l.pages.len() >= 3, "{}", l.pages.len());
        for page in &l.pages {
            for item in &page.items {
                if let Item::Text { y, .. } = item {
                    assert!(*y <= l.height - 25.0 * PT_PER_MM + 0.01);
                }
            }
        }
        let second = l.pages[1].first.clone().unwrap();
        assert!(
            l.pages[1]
                .text
                .starts_with(&format!("paragraph {}", second[0] - 1))
        );
        assert_eq!(page_of(&l, &second), 1);
        assert_eq!(page_of(&l, &[1]), 0);
    }

    #[test]
    fn a_page_break_starts_a_new_page() {
        let l = lay(&doc(&["<p>one</p>", "<p class=\"pagebreak\">two</p>"]));
        assert_eq!(l.pages.len(), 2);
        assert_eq!(texts(&l.pages[1]), ["two"]);
    }

    #[test]
    fn list_items_have_markers_left_of_their_text() {
        let root = Node::branch(
            "",
            vec![
                Settings::default().to_header(),
                Node::branch(
                    "<p class=\"numbers\">Steps</p>",
                    vec![Node::new("<p>first</p>"), Node::new("<p>second</p>")],
                ),
            ],
        );
        let l = lay(&root);
        let found: Vec<(String, f32)> = l.pages[0]
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Text { text, x, .. } => Some((text.clone(), *x)),
                _ => None,
            })
            .collect();
        let names: Vec<&str> = found.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(names, ["Steps", "1.", "first", "2.", "second"]);
        assert!(found[1].1 < found[2].1, "the marker is left of the item");
        assert!(found[2].1 > found[0].1, "the item is indented");
        assert_eq!(l.pages[0].text, "Steps 1. first 2. second");
    }

    #[test]
    fn a_picture_is_its_share_of_the_width_in_its_shape() {
        let root = doc(&[&Block::picture_of("cat.jpg", "a cat").to_content()]);
        let size = |p: &Path| (p == Path::new("/docs/cat.jpg")).then_some((400, 200));
        let l = lay_out(&root, Path::new("/docs"), &mut FontSet::app_only(), &size);
        let Some(Item::Image { w, h, src, alt, .. }) = l.pages[0].items.first() else {
            panic!("a picture: {:?}", l.pages[0].items);
        };
        let text_w = l.width - 2.0 * 25.0 * PT_PER_MM;
        assert!((w - text_w * 0.5).abs() < 0.01);
        assert!((h - w / 2.0).abs() < 0.01);
        assert_eq!(src, Path::new("/docs/cat.jpg"));
        assert_eq!(alt, "a cat");
        assert_eq!(l.pages[0].text, "a cat");
    }

    #[test]
    fn a_picture_taller_than_a_page_is_made_to_fit() {
        let root = doc(&[
            "<p>before</p>",
            &Block::picture_of("/abs/tall.png", "").to_content(),
        ]);
        let size = |_: &Path| Some((100, 10_000));
        let l = lay_out(&root, Path::new("/docs"), &mut FontSet::app_only(), &size);
        let (h, y) = l
            .pages
            .iter()
            .flat_map(|p| &p.items)
            .find_map(|i| match i {
                Item::Image { h, y, src, .. } => {
                    assert_eq!(src, Path::new("/abs/tall.png"));
                    Some((*h, *y))
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(l.pages.len(), 2, "it went to a page of its own");
        assert!(y + h <= l.height - 25.0 * PT_PER_MM + 0.01);
    }

    #[test]
    fn a_word_longer_than_a_line_is_broken() {
        let long = "x".repeat(300);
        let l = lay(&doc(&[&format!("<p>{long}</p>")]));
        let lines = texts(&l.pages[0]);
        assert!(lines.len() >= 4);
        assert_eq!(lines.concat(), long);
    }

    #[test]
    fn highlights_sit_behind_their_text() {
        let l = lay(&doc(&["<p>a <span class=\"highlight\">lit</span></p>"]));
        let rect = l.pages[0]
            .items
            .iter()
            .position(|i| matches!(i, Item::Rect { .. }));
        let lit = l.pages[0]
            .items
            .iter()
            .position(|i| matches!(i, Item::Text { text, .. } if text == "lit"));
        assert!(rect.unwrap() < lit.unwrap());
    }

    #[test]
    fn an_empty_document_is_one_empty_page() {
        let l = lay(&Node::branch("", vec![]));
        assert_eq!(l.pages.len(), 1);
        assert!(l.pages[0].items.is_empty());
    }
}
