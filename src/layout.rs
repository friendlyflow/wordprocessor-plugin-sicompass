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
//!
//! A table row is laid out cell by cell, each on a strip of its own as if it had no
//! end, and the strips are then put side by side. A row too tall for what is left of
//! a page goes on over the page, cut between two lines ([`row`]). What is at the top
//! and bottom of every page is laid out last, when the number of pages is known
//! ([`Running`]).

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
    /// A tab: room up to the next stop.
    tab: bool,
}

/// One line, its fragments in order.
#[derive(Debug, Default)]
struct Line {
    frags: Vec<Frag>,
    width: f32,
}

/// How far apart tab stops are, a word processor's half inch.
const TAB_STOP: f32 = 36.0;
/// What a tab is in the text of a document read from an office file.
const TAB: &str = "    ";
/// The room between a cell's lines and its text, across and down.
const CELL_PAD: (f32, f32) = (5.0, 2.0);
/// A table's lines.
const LINE_WIDTH: f32 = 0.6;
const LINE_COLOR: u32 = 0x808080FF;
const PAPER: u32 = 0xFFFFFFFF;
/// How far from the paper's edge a page header or footer is at the most.
const EDGE: f32 = 12.5 * PT_PER_MM;

/// The layout's state as it goes down the pages.
struct Pen<'a> {
    root: &'a Node,
    settings: &'a Settings,
    fonts: &'a mut FontSet,
    base: &'a Path,
    picture_size: &'a dyn Fn(&Path) -> Option<(u32, u32)>,
    width: f32,
    height: f32,
    /// Where text goes between, across the page.
    left: f32,
    right: f32,
    /// How wide the document's text is, also inside a cell.
    text_width: f32,
    /// Where text starts on the first page and on the others, and ends.
    tops: [f32; 2],
    bottom: f32,
    y: f32,
    /// The room left after the last paragraph.
    trail: f32,
    pages: Vec<Page>,
    /// The paragraph being laid out, for each page's `first`.
    current: Vec<usize>,
    /// On a strip of its own: a cell, or the top or bottom of a page.
    strip: bool,
    /// The bottom of every line on a strip, where it can be cut.
    cuts: Vec<f32>,
    /// What is behind the text.
    paper: u32,
    /// The page's number and how many there are, for what is on every page.
    numbers: Option<(usize, usize)>,
}

impl<'a> Pen<'a> {
    /// A pen for a strip between `left` and `right`.
    fn strip(&mut self, left: f32, right: f32, paper: u32) -> Pen<'_> {
        Pen {
            root: self.root,
            settings: self.settings,
            fonts: self.fonts,
            base: self.base,
            picture_size: self.picture_size,
            width: self.width,
            height: self.height,
            left,
            right: right.max(left + 1.0),
            text_width: self.text_width,
            tops: [0.0; 2],
            bottom: f32::INFINITY,
            y: 0.0,
            trail: 0.0,
            pages: vec![Page::default()],
            current: self.current.clone(),
            strip: true,
            cuts: Vec::new(),
            paper,
            numbers: self.numbers,
        }
    }

    fn page(&mut self) -> &mut Page {
        if self.pages.is_empty() {
            self.new_page();
        }
        self.pages.last_mut().expect("a page")
    }

    fn new_page(&mut self) {
        if self.strip {
            return;
        }
        self.pages.push(Page {
            first: Some(self.current.clone()),
            ..Page::default()
        });
        self.y = self.top();
        self.trail = 0.0;
    }

    /// Where text starts on the page the pen is on.
    fn top(&self) -> f32 {
        self.tops[usize::from(self.pages.len() > 1)]
    }

    fn bottom(&self) -> f32 {
        self.bottom
    }

    /// Whether nothing is on the page yet.
    fn fresh(&self) -> bool {
        self.pages.last().is_none_or(|p| p.items.is_empty())
    }

    /// The colour `color` is drawn in: itself where it can be read on what is
    /// behind it.
    fn ink(&self, color: Option<u32>) -> u32 {
        match color {
            Some(c) if self.paper == PAPER || styles::contrast(c, self.paper) >= 3.0 => c,
            _ => styles::ink_on(self.paper),
        }
    }

    /// The height of a strip, without the room after its last paragraph.
    fn used(&self) -> f32 {
        (self.y - self.trail).max(0.0)
    }

    /// Room for `h` more on this page, or the next one. A page with nothing on it
    /// takes anything, so a line taller than a page is not pushed on for ever.
    fn room_for(&mut self, h: f32) {
        if self.pages.is_empty() || (self.y + h > self.bottom() && !self.fresh()) {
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
    let (above, below) = settings.margins_mm();
    let (above, below) = (
        (above * PT_PER_MM).min(height / 3.0),
        (below * PT_PER_MM).min(height / 3.0),
    );
    let mut pen = Pen {
        root,
        settings: &settings,
        fonts,
        base,
        picture_size,
        width,
        height,
        left: margin,
        right: width - margin,
        text_width: width - 2.0 * margin,
        tops: [above; 2],
        bottom: height - below,
        y: above,
        trail: 0.0,
        pages: Vec::new(),
        current: Vec::new(),
        strip: false,
        cuts: Vec::new(),
        paper: PAPER,
        numbers: None,
    };
    let running = Running::find(root);
    // A header that needs more room than the margin pushes the text down, a footer
    // up, but the text keeps the most of the page.
    let gap = settings.font_size_pt * 0.6;
    for (i, top) in pen.tops.into_iter().enumerate() {
        let h = running
            .lay(&mut pen, styles::PAGE_HEADER, i == 0, (88, 88))
            .1;
        let needs = if h > 0.0 {
            EDGE.min(above / 2.0) + h + gap
        } else {
            0.0
        };
        pen.tops[i] = top.max(needs).min(height * 0.4);
    }
    let h = running
        .lay(&mut pen, styles::PAGE_FOOTER, false, (88, 88))
        .1;
    if h > 0.0 {
        let needs = EDGE.min(below / 2.0) + h + gap;
        pen.bottom = (height - below.max(needs)).max(height * 0.6);
    }
    pen.y = pen.tops[0];
    for para in doc::flow(root) {
        block(&mut pen, &para);
    }
    if pen.pages.is_empty() {
        pen.new_page();
    }
    let count = pen.pages.len();
    for n in 0..count {
        // A cover is a picture of a whole page: nothing goes over its edges.
        if pen.pages[n].items.iter().any(|i| covers(i, width, height)) {
            continue;
        }
        let (mut items, _) = running.lay(&mut pen, styles::PAGE_HEADER, n == 0, (n + 1, count));
        let edge = EDGE.min(above / 2.0);
        items.iter_mut().for_each(|i| i.shift(edge));
        let (mut foot, h) = running.lay(&mut pen, styles::PAGE_FOOTER, n == 0, (n + 1, count));
        let edge = height - EDGE.min(below / 2.0) - h;
        foot.iter_mut().for_each(|i| i.shift(edge));
        items.append(&mut foot);
        items.append(&mut pen.pages[n].items);
        // What stands on the page is behind the text.
        let mut page = running.pinned(&pen, styles::PAGE_HEADER, n == 0);
        page.append(&mut running.pinned(&pen, styles::PAGE_FOOTER, n == 0));
        page.append(&mut items);
        pen.pages[n].items = page;
    }
    Layout {
        width,
        height,
        pages: pen.pages,
    }
}

fn covers(item: &Item, width: f32, height: f32) -> bool {
    matches!(item, Item::Image { w, h, .. } if *w >= width - 0.5 && *h >= height - 0.5)
}

impl Item {
    fn shift(&mut self, dy: f32) {
        match self {
            Item::Text { y, .. } | Item::Rect { y, .. } | Item::Image { y, .. } => *y += dy,
        }
    }

    /// Somewhere in the line it is on.
    fn within(&self) -> f32 {
        match self {
            Item::Text { y, .. } => *y - 0.1,
            Item::Rect { y, h, .. } | Item::Image { y, h, .. } => y + h / 2.0,
        }
    }
}

/// What a document has at the top and bottom of its pages: the place of each such
/// node, whether it is a header or a footer, and whether it is the first page's.
struct Running {
    found: Vec<(usize, &'static str, bool)>,
    /// The page's number by itself, from the header's setting: at the top or the
    /// bottom, where across, and whether the first page has it.
    number: Option<(&'static str, Align, bool)>,
}

impl Running {
    fn find(root: &Node) -> Running {
        let found = root
            .children
            .iter()
            .enumerate()
            .filter_map(|(i, n)| {
                let block = Block::parse(&n.content);
                let kind = if !block.is_running() {
                    return None;
                } else if block.has_class(styles::PAGE_HEADER) {
                    styles::PAGE_HEADER
                } else {
                    styles::PAGE_FOOTER
                };
                Some((i, kind, block.has_class(styles::FIRST)))
            })
            .collect();
        let value = doc::settings(root).get(doc::KEY_PAGE_NUMBER).to_lowercase();
        let said = |word: &str| value.split_whitespace().any(|w| w == word);
        let number = (!value.trim().is_empty()).then(|| {
            let kind = if said("top") {
                styles::PAGE_HEADER
            } else {
                styles::PAGE_FOOTER
            };
            let align = if said("left") {
                Align::Left
            } else if said("right") {
                Align::Right
            } else {
                Align::Center
            };
            (kind, align, !said("not-first"))
        });
        Running { found, number }
    }

    /// The `kind` of a page as items from 0 down, and its height. The first page has
    /// its own where there is one, even an empty one.
    fn lay(
        &self,
        pen: &mut Pen,
        kind: &str,
        first: bool,
        numbers: (usize, usize),
    ) -> (Vec<Item>, f32) {
        let of = |f: bool| self.found.iter().find(|r| r.1 == kind && r.2 == f);
        let node = of(true).filter(|_| first).or_else(|| of(false));
        let (left, right) = (pen.left, pen.right);
        let mut strip = pen.strip(left, right, PAPER);
        strip.numbers = Some(numbers);
        let Some(&(at, ..)) = node else {
            let Some((_, align, _)) = self.number.filter(|n| n.0 == kind && (n.2 || !first)) else {
                return (Vec::new(), 0.0);
            };
            let mut number = Block {
                inline: styles::PAGE_FIELD.to_owned(),
                ..Block::default()
            };
            number.set_align(align);
            let para = doc::Flow {
                path: Vec::new(),
                block: number,
                depth: 0,
                marker: None,
            };
            paragraph(&mut strip, &para);
            let height = strip.used();
            return (strip.pages.swap_remove(0).items, height);
        };
        let node = &strip.root.children[at];
        for para in doc::flow_of(node, &[at], 0..node.children.len()) {
            if styles::at(&para.block.classes).is_none() {
                block(&mut strip, &para);
            }
        }
        let height = strip.used();
        (strip.pages.swap_remove(0).items, height)
    }

    /// The pictures of a page's `kind` that stand on the page itself.
    fn pinned(&self, pen: &Pen, kind: &str, first: bool) -> Vec<Item> {
        let of = |f: bool| self.found.iter().find(|r| r.1 == kind && r.2 == f);
        let node = of(true).filter(|_| first).or_else(|| of(false));
        let blocks = node.map_or(&[][..], |r| &pen.root.children[r.0].children);
        blocks
            .iter()
            .filter_map(|n| {
                let block = Block::parse(&n.content);
                let (x, y, w) = styles::at(&block.classes)?;
                let (src, alt) = block.picture()?;
                let src = resolve(pen.base, &src);
                let (pw, ph) = (pen.picture_size)(&src).unwrap_or((4, 3));
                let w = w * PT_PER_MM;
                Some(Item::Image {
                    x: x * PT_PER_MM,
                    y: y * PT_PER_MM,
                    w,
                    h: w * ph.max(1) as f32 / pw.max(1) as f32,
                    src,
                    alt,
                })
            })
            .collect()
    }
}

/// One entry of the document's flow: a paragraph, or a table's row.
fn block(pen: &mut Pen, para: &doc::Flow) {
    pen.current = para.path.clone();
    if para.block.has_class(styles::PAGE_BREAK) && !pen.fresh() {
        pen.new_page();
    }
    if let Some(mm) = styles::top_mm(&para.block.classes).filter(|_| !pen.strip) {
        pen.room_for(0.0);
        let at = mm * PT_PER_MM;
        if at < pen.bottom() - pen.settings.font_size_pt * 2.0 {
            pen.y = pen.y.max(at);
        }
    }
    if para.block.is_row() {
        row(pen, para);
    } else {
        paragraph(pen, para);
    }
}

/// A cell laid out: its items from 0 down, and what the row needs to place it.
struct Strip {
    x: f32,
    w: f32,
    items: Vec<Item>,
    cuts: Vec<f32>,
    height: f32,
    fill: Option<u32>,
    plain: bool,
    merged: bool,
    /// The cell below goes on from this one.
    goes_on: bool,
    /// How much of it is on the pages before.
    done: f32,
}

/// The edges a row's cells start at, in columns, and which are merged into the row
/// above.
fn merged_columns(node: Option<&Node>) -> Vec<usize> {
    let mut at = 0;
    let mut out = Vec::new();
    for cell in node.map(|n| n.children.as_slice()).unwrap_or_default() {
        let block = Block::parse(&cell.content);
        if block.has_class(styles::MERGED) {
            out.push(at);
        }
        at += styles::span(&block.classes);
    }
    out
}

/// A table's row: its cells side by side, as high as the highest.
fn row(pen: &mut Pen, para: &doc::Flow) {
    let Some(node) = doc::node_at(pen.root, &para.path) else {
        return;
    };
    let (last, above) = para.path.split_last().expect("a path is never empty");
    let next = doc::node_at(pen.root, above)
        .and_then(|p| p.children.get(last + 1))
        .filter(|n| Block::parse(&n.content).is_row());
    let below = merged_columns(next);
    let classes = &para.block.classes;
    let cells: Vec<Block> = node
        .children
        .iter()
        .map(|c| Block::parse(&c.content))
        .collect();
    let count: usize = cells.iter().map(|c| styles::span(&c.classes)).sum();
    let widths = styles::columns(classes, count);
    let avail = pen.right - pen.left;
    let total: f32 = widths.iter().sum::<f32>() * avail;
    let mut x = pen.left
        + match styles::align_of(classes) {
            Align::Left => 0.0,
            Align::Center => (avail - total).max(0.0) / 2.0,
            Align::Right => (avail - total).max(0.0),
        };
    let mut column = 0;
    let mut strips = Vec::new();
    let mut said = String::new();
    for (i, cell) in cells.iter().enumerate() {
        let span = styles::span(&cell.classes);
        let w: f32 = widths.iter().skip(column).take(span).sum::<f32>() * avail;
        let fill = styles::fill(&cell.classes);
        let plain = para.block.has_class(styles::PLAIN) || cell.has_class(styles::PLAIN);
        // With no lines round them, the text of a first cell starts where the
        // paragraphs above it do.
        let pad = if plain && fill.is_none() {
            0.0
        } else {
            CELL_PAD.0
        };
        let mut strip = pen.strip(
            x + pad,
            x + w - CELL_PAD.0.min(w / 4.0),
            fill.unwrap_or(pen.paper),
        );
        for inner in doc::flow_of(node, &para.path, i..i + 1) {
            block(&mut strip, &inner);
        }
        let height = strip.used();
        let page = strip.pages.swap_remove(0);
        if !page.text.is_empty() {
            said.push_str(&page.text);
            said.push(' ');
        }
        strips.push(Strip {
            x,
            w,
            items: page.items,
            cuts: strip.cuts,
            height,
            fill,
            plain,
            merged: cell.has_class(styles::MERGED),
            goes_on: below.contains(&column),
            done: 0.0,
        });
        x += w;
        column += span;
    }
    pen.room_for(0.0);
    let line = pen.settings.font_size_pt * pen.settings.line_height;
    let mut first = true;
    loop {
        let rest = strips
            .iter()
            .map(|s| s.height - s.done)
            .fold(if first { line } else { 0.0 }, f32::max);
        let left = pen.bottom() - pen.y;
        let whole = rest + 2.0 * CELL_PAD.1;
        if whole <= left {
            for s in &mut strips {
                s.place(pen, s.height + 1.0, whole, first, true);
            }
            pen.y += whole;
            break;
        }
        // A short row is not worth cutting, and a page's last line or two is no
        // place to start a long one.
        let page = pen.bottom() - pen.top();
        if !pen.fresh() && (whole < page / 4.0 || left < 3.0 * line) {
            pen.new_page();
            continue;
        }
        let room = left - 2.0 * CELL_PAD.1;
        let to: Vec<f32> = strips
            .iter()
            .map(|s| {
                s.cuts
                    .iter()
                    .copied()
                    .filter(|c| *c > s.done && *c <= s.done + room)
                    .fold(s.done, f32::max)
            })
            .collect();
        let moves = strips.iter().zip(&to).any(|(s, to)| *to > s.done);
        if !moves && !pen.fresh() {
            pen.new_page();
            continue;
        }
        for (s, to) in strips.iter_mut().zip(to) {
            // Nothing on a page of its own can be cut: it goes over the edge.
            let to = if moves { to } else { s.height + 1.0 };
            s.place(pen, to, left, first, !moves);
        }
        pen.y += left;
        first = false;
        if !moves {
            break;
        }
        pen.new_page();
    }
    let end = pen.y;
    pen.cuts.push(end);
    pen.say(&said);
    pen.trail = 0.0;
    if next.is_none() {
        pen.trail = line * 0.4;
        pen.y += pen.trail;
    }
}

impl Strip {
    /// Put what is between `done` and `to` on the page, in a box `h` high.
    fn place(&mut self, pen: &mut Pen, to: f32, h: f32, first: bool, last: bool) {
        let y = pen.y;
        let mut rect = |x: f32, y: f32, w: f32, h: f32, color: u32| {
            pen.page().items.push(Item::Rect { x, y, w, h, color });
        };
        if let Some(fill) = self.fill {
            rect(self.x, y, self.w, h, fill);
        }
        if !self.plain {
            let (x, w) = (self.x, self.w);
            let half = LINE_WIDTH / 2.0;
            rect(x - half, y, LINE_WIDTH, h, LINE_COLOR);
            rect(x + w - half, y, LINE_WIDTH, h, LINE_COLOR);
            if !(first && self.merged) {
                rect(x - half, y - half, w + LINE_WIDTH, LINE_WIDTH, LINE_COLOR);
            }
            if !(last && self.goes_on) {
                rect(
                    x - half,
                    y + h - half,
                    w + LINE_WIDTH,
                    LINE_WIDTH,
                    LINE_COLOR,
                );
            }
        }
        let (from, dy) = (self.done, y + CELL_PAD.1 - self.done);
        let (now, later): (Vec<Item>, Vec<Item>) = std::mem::take(&mut self.items)
            .into_iter()
            .partition(|i| i.within() <= to);
        debug_assert!(from <= to);
        for mut item in now {
            item.shift(dy);
            pen.page().items.push(item);
        }
        self.items = later;
        self.done = to.min(self.height);
    }
}

fn paragraph(pen: &mut Pen, para: &doc::Flow) {
    let mut block = para.block.clone();
    if let Some((page, pages)) = pen.numbers {
        block.inline = block
            .inline
            .replace(styles::PAGE_FIELD, &page.to_string())
            .replace(styles::PAGES_FIELD, &pages.to_string());
    }
    let style = block.style();
    let base_size = pen.settings.font_size_pt;
    let mut look = pen.settings.resolve(style);
    if para.depth > 0 && *style == styles::NORMAL {
        let list = pen.settings.look(styles::LIST_LOOK);
        look.after = list.after_pt.unwrap_or(look.after);
        look.before = list.before_pt.unwrap_or(look.before);
    }
    if pen.strip {
        look.before = look.before.min(look.size * 0.25);
        look.after = look.after.min(look.size * 0.25);
    }
    let size = look.size;
    let family = if style.heading {
        pen.settings.heading_family().to_owned()
    } else {
        pen.settings.font.clone()
    };
    let family = pen.fonts.drawn_in(&family);
    let indent_step = base_size * 1.8;
    let left = pen.left + look.indent + para.depth as f32 * indent_step;
    let right = pen.right - look.indent;
    if pen.y > pen.top() {
        pen.y += look.before;
    }
    // A heading stays with the text it is above.
    if style.heading && !pen.strip && !block.inline.is_empty() {
        let line = base_size * pen.settings.line_height;
        pen.room_for(size * pen.settings.line_height + look.after + 2.0 * line);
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
        bold: look.bold,
        italic: look.italic,
        color: look.color,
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
                if block.has_class(styles::BACKGROUND) && !pen.strip {
                    background(pen, &src, &alt);
                    return;
                }
                picture(pen, &set, &src, &alt, share);
                marker = None;
            }
        }
    }
    pen.y += look.after;
    pen.trail = look.after;
}

/// A picture behind everything on the page, which takes no room on it.
fn background(pen: &mut Pen, src: &str, alt: &str) {
    pen.room_for(0.0);
    let item = Item::Image {
        x: 0.0,
        y: 0.0,
        w: pen.width,
        h: pen.height,
        src: resolve(pen.base, src),
        alt: alt.to_owned(),
    };
    pen.page().items.insert(0, item);
    pen.say(alt);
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
                color: pen.ink(None),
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
                // A highlight is light, whatever is behind the paragraph.
                let color = match frag.style.background {
                    Some(_) => frag.style.color.unwrap_or(TEXT_COLOR),
                    None => pen.ink(frag.style.color),
                };
                pen.page().items.push(Item::Text {
                    x,
                    y: baseline,
                    size: set.size,
                    family: set.family.to_owned(),
                    bold: frag.style.bold,
                    italic: frag.style.italic,
                    underline: frag.style.underline,
                    color,
                    text: frag.text,
                });
            }
            x += frag.width;
        }
        pen.say(&said);
        pen.y = top + set.line_h;
        if pen.strip {
            pen.cuts.push(top + set.line_h);
        }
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
                if let Some(after) = rest.strip_prefix(TAB) {
                    words.push(vec![(TAB.to_owned(), run.style)]);
                    words.push(Vec::new());
                    rest = after;
                    continue;
                }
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
        if word.len() == 1 && word[0].0 == TAB {
            let line = lines.last_mut().expect("a line");
            let next = ((line.width + set.size * 0.2) / TAB_STOP).floor() * TAB_STOP + TAB_STOP;
            let frag = Frag {
                width: (next.min(max) - line.width).max(0.0),
                text: TAB.to_owned(),
                style: RunStyle {
                    // Room is not underlined text.
                    underline: false,
                    ..word[0].1
                },
                tab: true,
            };
            push_frag(line, frag);
            continue;
        }
        let measured: Vec<Frag> = word
            .into_iter()
            .map(|(text, style)| {
                let face = fonts.face(set.family, style.bold, style.italic);
                let width = fonts::width(&face, &text, set.size);
                Frag {
                    text,
                    style,
                    width,
                    tab: false,
                }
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
                            tab: false,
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
        while line.frags.len() > 1 && line.frags.last().is_some_and(|f| f.text.trim().is_empty()) {
            line.width -= line.frags.pop().map_or(0.0, |f| f.width);
        }
        // The space a line ends in takes no room: it would push a centred or
        // right-aligned line off its place.
        if let Some(last) = line.frags.last_mut().filter(|f| !f.tab) {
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
        && !last.tab
        && !frag.tab
    {
        last.text.push_str(&frag.text);
        last.width += frag.width;
        return;
    }
    line.frags.push(frag);
}

/// A picture `share` of the text's width, as tall as its shape makes it, no taller
/// than a page's text.
fn picture(pen: &mut Pen, set: &Setting, src: &str, alt: &str, share: f32) {
    let path = resolve(pen.base, src);
    let avail = set.right - set.left;
    // In a cell too, a picture is as wide as it is elsewhere, or as the cell.
    let mut w = if pen.strip {
        (pen.text_width * share).min(avail)
    } else {
        avail * share
    };
    let (pw, ph) = (pen.picture_size)(&path).unwrap_or((4, 3));
    let mut h = w * ph.max(1) as f32 / pw.max(1) as f32;
    let most = if pen.strip {
        pen.height * 0.5
    } else {
        pen.bottom() - pen.top()
    };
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
    let end = pen.y;
    pen.cuts.push(end);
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

    /// A row of cells of one paragraph each.
    fn row_of(classes: &str, cells: &[&str]) -> Node {
        Node::branch(
            format!("<div class=\"row {classes}\"></div>"),
            cells.iter().map(|c| Node::new(*c)).collect(),
        )
    }

    /// Where `text` is, as its page, x and y.
    fn at(l: &Layout, text: &str) -> (usize, f32, f32) {
        l.pages
            .iter()
            .enumerate()
            .find_map(|(n, p)| {
                p.items.iter().find_map(|i| match i {
                    Item::Text { text: t, x, y, .. } if t.trim() == text => Some((n, *x, *y)),
                    _ => None,
                })
            })
            .unwrap_or_else(|| panic!("no {text:?}"))
    }

    #[test]
    fn a_table_row_has_its_cells_side_by_side_with_lines_round_them() {
        let mut root = doc(&["<p>above</p>"]);
        root.children
            .push(row_of("cols-25-75", &["<p>a</p>", "<p>b</p>"]));
        root.children.push(Node::new("<p>below</p>"));
        let l = lay(&root);
        let (above, a, b, below) = (at(&l, "above"), at(&l, "a"), at(&l, "b"), at(&l, "below"));
        assert_eq!(a.2, b.2);
        assert!(above.2 < a.2 && a.2 < below.2);
        let text = l.width - 2.0 * above.1;
        assert!((b.1 - a.1 - text * 0.25).abs() < 0.5, "{a:?} {b:?}");
        let lines = |l: &Layout| {
            let thin = |i: &&Item| matches!(i, Item::Rect { w, h, .. } if w.min(*h) < 2.0);
            l.pages[0].items.iter().filter(thin).count()
        };
        assert!(lines(&l) >= 6);
        // With `plain` there are none, and the text starts where the paragraphs do.
        root.children[2].content = r#"<div class="row cols-25-75 plain"></div>"#.to_owned();
        let l = lay(&root);
        assert_eq!(lines(&l), 0);
        assert_eq!(at(&l, "a").1, above.1);
    }

    #[test]
    fn a_long_row_goes_on_on_the_next_page_and_loses_nothing() {
        let words: Vec<String> = (0..4000).map(|i| format!("w{i}")).collect();
        let mut root = doc(&["<p>above</p>"]);
        let long = format!("<p>{}</p>", words.join(" "));
        root.children
            .push(row_of("cols-50-50", &[&long, "<p>short</p>"]));
        root.children.push(Node::new("<p>below</p>"));
        let l = lay(&root);
        assert!(l.pages.len() > 1);
        let all: Vec<String> = l.pages.iter().flat_map(texts).collect();
        let all = all.join(" ");
        let seen: std::collections::HashSet<&str> = all.split_whitespace().collect();
        assert!(words.iter().all(|w| seen.contains(w.as_str())));
        assert_eq!(at(&l, "below").0, l.pages.len() - 1);
        for page in &l.pages {
            for item in &page.items {
                if let Item::Text { y, .. } = item {
                    assert!(*y < l.height, "{y}");
                }
            }
        }
    }

    #[test]
    fn a_row_can_start_a_page() {
        let mut root = doc(&["<p>above</p>"]);
        root.children
            .push(row_of("cols-50-50 pagebreak", &["<p>a</p>", "<p>b</p>"]));
        let l = lay(&root);
        assert_eq!(l.pages.len(), 2);
        assert_eq!(at(&l, "a").0, 1);
    }

    #[test]
    fn every_page_has_its_header_and_footer_with_its_number() {
        let mut root = doc(&["<p>one</p>", r#"<p class="pagebreak">two</p>"#]);
        let running = |classes: &str, text: &str| {
            Node::branch(
                format!("<div class=\"{classes}\"></div>"),
                vec![Node::new(format!("<p>{text}</p>"))],
            )
        };
        root.children
            .insert(1, running("page-header first", "cover"));
        root.children.insert(2, running("page-header", "top"));
        root.children
            .insert(3, running("page-footer", "{page} of {pages}"));
        let l = lay(&root);
        assert_eq!(l.pages.len(), 2);
        assert!(at(&l, "cover").2 < at(&l, "one").2);
        assert_eq!(at(&l, "top").0, 1);
        let foot = |n: usize| texts(&l.pages[n]).join("").replace(' ', "");
        assert!(foot(0).contains("1of2"), "{}", foot(0));
        assert!(foot(1).contains("2of2"), "{}", foot(1));
        assert!(at(&l, "one").2 < l.height / 2.0);
    }

    #[test]
    fn a_picture_that_stands_on_the_page_takes_no_room() {
        let mut root = doc(&["<p>text</p>"]);
        let without = at(&lay(&root), "text");
        root.children.insert(
            1,
            Node::branch(
                r#"<div class="page-footer"></div>"#,
                vec![Node::new(
                    r#"<div class="picture full at-10-200-190"><img src="a.png" alt=""></div>"#,
                )],
            ),
        );
        let l = lay(&root);
        assert_eq!(at(&l, "text"), without);
        let Item::Image { x, y, w, .. } = &l.pages[0].items[0] else {
            panic!("the picture is first: {:?}", l.pages[0].items);
        };
        let mm = |pt: f32| (pt / PT_PER_MM).round();
        assert_eq!((mm(*x), mm(*y), mm(*w)), (10.0, 200.0, 190.0));
    }

    #[test]
    fn a_header_can_give_a_style_its_own_look() {
        let mut root = doc(&["<h1>Head</h1>", "<p>text</p>"]);
        let mut settings = Settings::default();
        settings.set_other("heading1", "14pt regular #1c6c73".to_owned());
        root.children[0] = settings.to_header();
        let l = lay(&root);
        let found = l.pages[0].items.iter().find_map(|i| match i {
            Item::Text {
                text,
                size,
                bold,
                color,
                ..
            } if text == "Head" => Some((*size, *bold, *color)),
            _ => None,
        });
        assert_eq!(found, Some((14.0, false, 0x1C6C73FF)));
    }
}
