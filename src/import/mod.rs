//! Reading Word (`.docx`), OpenOffice (`.odt`) and PDF documents into a document
//! tree ([`crate::doc`]). Only read: they are never written. See `read`.
//!
//! The office formats are a zip of XML files, a PDF is letters at places on pages.
//! Each reader ([`docx`], [`odt`], [`pdf`]) turns its
//! document into [`Imported`]: the page settings and a flat run of paragraphs, a
//! list item knowing its level. [`assemble`] then makes the tree, lists as children
//! of the paragraph before them, the way the word processor keeps them.

mod docx;
mod floats;
mod looks;
mod odt;
mod pdf;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Component, Path, PathBuf};

use quick_xml::XmlVersion;
use quick_xml::events::Event;
use sicompass_sdk::ff::Node;
use sicompass_sdk::tags;
use zip::ZipArchive;

use crate::doc::{self, Block, Settings};
use crate::styles::{self, Look};

use floats::{Body, Float, align, down_the_page, pin, shows};
use looks::Measured;
pub(crate) use pdf::PdfPages;

/// Read the office document or PDF at `path` into a document tree: a header with its
/// page settings, then its paragraphs, lists as children. Its pictures are written
/// into the folder `pictures_to` (made when there is one), and named in the tree
/// relative to the document's folder when `pictures_to` is inside it, else by their
/// absolute path.
pub fn read(path: &Path, pictures_to: &Path) -> Result<Node, String> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
    {
        return read_pdf(path, pictures_to).map(|(root, _)| root);
    }
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut zip = ZipArchive::new(BufReader::new(file)).map_err(|e| {
        format!(
            "{}: not a Word or OpenOffice document ({e})",
            path.display()
        )
    })?;
    let mut pictures = Pictures::new(path, pictures_to);
    let imported =
        if zip.by_name("word/document.xml").is_ok() || docx::main_part(&mut zip).is_some() {
            docx::read(&mut zip, &mut pictures)?
        } else if zip.by_name("content.xml").is_ok() {
            odt::read(&mut zip, &mut pictures)?
        } else {
            return Err(format!(
                "{}: not a Word or OpenOffice document",
                path.display()
            ));
        };
    Ok(assemble(imported))
}

/// [`read`] for a PDF, with its pages as they look.
pub(crate) fn read_pdf(path: &Path, pictures_to: &Path) -> Result<(Node, PdfPages), String> {
    let (imported, pages) = pdf::read(path, &mut Pictures::new(path, pictures_to))?;
    let root = assemble(imported);
    let pages = pages.starting_with(&paragraph_paths(&root));
    Ok((root, pages))
}

/// The node path of every paragraph that was read, in order: all but the header and
/// the empty ones that [`assemble`] put in to hold a list.
fn paragraph_paths(root: &Node) -> Vec<Vec<usize>> {
    fn walk(node: &Node, path: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        for (i, child) in node.children.iter().enumerate() {
            path.push(i);
            if !doc::Block::parse(&child.content).inline.is_empty() {
                out.push(path.clone());
            }
            walk(child, path, out);
            path.pop();
        }
    }
    let mut out = Vec::new();
    for (i, child) in root.children.iter().enumerate().skip(1) {
        if !doc::Block::parse(&child.content).inline.is_empty() {
            out.push(vec![i]);
        }
        walk(child, &mut vec![i], &mut out);
    }
    out
}

/// A document as a reader found it: its settings and its paragraphs in order.
#[derive(Debug, Default)]
pub(crate) struct Imported {
    pub settings: Settings,
    pub paras: Vec<Para>,
}

/// One block of a document: a paragraph, and where it is in a list when it is an item
/// of one, or a container ([`Block::is_container`]) and the blocks in it.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Para {
    pub block: Block,
    pub list: Option<ListItem>,
    pub children: Vec<Para>,
    /// What its text looks like, for [`looks::settle`].
    pub measured: Option<Measured>,
}

impl Para {
    pub fn new(block: Block, list: Option<ListItem>) -> Para {
        Para {
            block,
            list,
            ..Para::default()
        }
    }

    pub fn holding(classes: Vec<String>, children: Vec<Para>) -> Para {
        Para {
            block: Block::container(classes),
            children,
            ..Para::default()
        }
    }
}

/// An item of a list: its level (0 for the outermost), whether that level is
/// numbered (else bulleted), and its number when the document says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListItem {
    pub level: usize,
    pub numbered: bool,
    pub number: Option<usize>,
}

/// A cell of a table as a reader found it.
#[derive(Debug, Default)]
pub(crate) struct Cell {
    pub paras: Vec<Para>,
    pub span: usize,
    pub fill: Option<u32>,
    /// It goes on from the cell above.
    pub merged: bool,
    pub plain: bool,
}

/// A row of `cells` in columns as wide as `shares` of the text, `align` its class when
/// the table is not on the left.
pub(crate) fn row_of(cells: Vec<Cell>, shares: &[f32], plain: bool, align: Option<&str>) -> Para {
    let mut classes = vec![styles::ROW.to_owned(), styles::columns_class(shares)];
    if plain {
        classes.push(styles::PLAIN.to_owned());
    }
    classes.extend(align.map(str::to_owned));
    let cells = cells.into_iter().map(Cell::into_para).collect();
    Para::holding(classes, cells)
}

impl Cell {
    /// One plain paragraph is the cell itself, anything else is held in one.
    fn into_para(self) -> Para {
        let mut paras = self.paras;
        for para in &mut paras {
            para.block.remove_class(styles::PAGE_BREAK);
        }
        let alone = paras.is_empty()
            || (paras.len() == 1 && paras[0].list.is_none() && paras[0].children.is_empty());
        let mut para = if alone {
            paras.pop().unwrap_or_default()
        } else {
            Para::holding(vec![styles::CELL.to_owned()], paras)
        };
        if self.span > 1 {
            para.block
                .add_class(&format!("{}{}", styles::SPAN, self.span));
        }
        if let Some(fill) = self.fill {
            para.block
                .add_class(&format!("{}{:06x}", styles::FILL, fill >> 8));
        }
        if self.merged {
            para.block.add_class(styles::MERGED);
        }
        if self.plain {
            para.block.add_class(styles::PLAIN);
        }
        para
    }
}

/// One line of a page header or footer with something on its left, in its middle and
/// on its right, as a row: the sides as wide as each other and as they need.
pub(crate) fn line_of(texts: Vec<Para>) -> Para {
    let count = texts.len();
    let long = |p: Option<&Para>| p.map_or(0, |p| p.block.plain().chars().count()) as f32 + 1.0;
    let mut shares = vec![1.0 / count.max(1) as f32; count];
    if count == 3 {
        let side = long(texts.first()).max(long(texts.last()));
        let side = (side / (2.0 * side + long(texts.get(1)))).clamp(0.2, 0.4);
        shares = vec![side, 1.0 - 2.0 * side, side];
    } else if count == 2 {
        let (a, b) = (long(texts.first()), long(texts.last()));
        let first = (a / (a + b)).clamp(0.2, 0.8);
        shares = vec![first, 1.0 - first];
    }
    let cells = texts
        .into_iter()
        .map(|p| Cell {
            paras: vec![p],
            ..Cell::default()
        })
        .collect();
    row_of(cells, &shares, true, None)
}

/// The class of a header's paragraph in a frame of its own, taken out by [`framed`].
pub(crate) const FRAMED: &str = "framed";

/// Put what was in a frame on the right of the line after it.
pub(crate) fn framed(paras: Vec<Para>) -> Vec<Para> {
    let mut out: Vec<Para> = Vec::new();
    let mut waiting: Option<Para> = None;
    for mut para in paras {
        if para.block.has_class(FRAMED) {
            para.block.remove_class(FRAMED);
            para.block.remove_class("center");
            para.block.add_class("right");
            out.extend(waiting.replace(para));
            continue;
        }
        let Some(number) = waiting.take() else {
            out.push(para);
            continue;
        };
        let mut texts = if para.block.is_row() {
            para.children
        } else {
            vec![para]
        };
        texts.retain(shows);
        texts.push(number);
        out.push(line_of(texts));
    }
    out.extend(waiting);
    out
}

/// A line of a header or footer with tabs in it, as a row: what is on the left, in
/// the middle and on the right.
pub(crate) fn tabbed(paras: &mut Vec<Para>, cells: Vec<String>) {
    let Some(last) = paras.pop() else {
        return;
    };
    let mut texts = cells;
    texts.push(last.block.inline.clone());
    let count = texts.len().max(3);
    let texts = (0..count)
        .map(|i| {
            let mut para = last.clone();
            para.block.inline = texts.get(i).cloned().unwrap_or_default();
            for class in ["center", "right"] {
                para.block.remove_class(class);
            }
            if i > 0 && i + 1 == count {
                para.block.add_class("right");
            } else if i > 0 {
                para.block.add_class("center");
            }
            para
        })
        .collect();
    paras.push(line_of(texts));
}

/// The rows of a table read cell by cell. One cell with no line round it is no table:
/// what is in it is.
pub(crate) fn table_of(rows: Vec<Vec<Cell>>, shares: &[f32], align: Option<&str>) -> Vec<Para> {
    let bare = |c: &Cell| c.plain && c.fill.is_none();
    if rows.iter().all(|r| r.len() == 1 && bare(&r[0])) {
        return rows.into_iter().flatten().flat_map(|c| c.paras).collect();
    }
    // A table that does not say how wide its columns are is as wide as the text.
    let count = |r: &Vec<Cell>| r.iter().map(|c| c.span.max(1)).sum::<usize>();
    let most = rows.iter().map(count).max().unwrap_or(1).max(1);
    let even = vec![1.0 / most as f32; most];
    let shares = if shares.is_empty() { &even } else { shares };
    rows.into_iter()
        .filter(|r| !r.is_empty())
        .map(|mut row| {
            // Said once, for the row, when it is so for all of it.
            let plain = row.iter().all(|c| c.plain);
            for cell in &mut row {
                cell.plain &= !plain;
            }
            row_of(row, shares, plain, align)
        })
        .collect()
}

/// Put the pictures `behind` the page before the paragraphs on it, the first of which
/// may start it.
pub(crate) fn covers(paras: &mut [Para], behind: Vec<Para>, out: &mut Body) {
    for (i, mut cover) in behind.into_iter().enumerate() {
        let starts = paras
            .first_mut()
            .filter(|p| i == 0 && p.block.has_class(styles::PAGE_BREAK));
        if let Some(first) = starts {
            first.block.remove_class(styles::PAGE_BREAK);
            cover.block.add_class(styles::PAGE_BREAK);
        }
        out.push(cover, 0.0);
    }
}

/// Put note `n`'s number before its text, and set it small.
pub(crate) fn number_note(paras: &mut [Para], n: usize) {
    for (i, para) in paras.iter_mut().enumerate() {
        if i == 0 {
            let text = para.block.inline.trim_start().to_owned();
            para.block.inline = format!("[{n}] {text}");
        }
        if *para.block.style() == styles::NORMAL {
            para.block.add_class("small");
        }
        para.measured = None;
    }
}

/// The tree of `imported`: the root, its header, then the paragraphs. A list's
/// items are children of the paragraph before the list (an empty one when there is
/// none, or it is a picture), a deeper level children of the item before it. The
/// parent of numbered items has the class `numbers`, and `start-4` when the first of
/// them is not 1.
pub(crate) fn assemble(mut imported: Imported) -> Node {
    looks::settle(&mut imported);
    let mut children = vec![imported.settings.to_header()];
    children.extend(assemble_blocks(imported.paras));
    Node::branch("", children)
}

fn assemble_blocks(paras: Vec<Para>) -> Vec<Node> {
    let mut body: Vec<Node> = Vec::new();
    // owners[k]: the path (child positions in `body`) of the node the items of
    // level k go into. Empty outside a list.
    let mut owners: Vec<Vec<usize>> = Vec::new();
    for para in paras {
        let content = para.block.to_content();
        let Some(item) = para.list else {
            body.push(Node::branch(content, assemble_blocks(para.children)));
            owners.clear();
            continue;
        };
        let mut level = item.level;
        if owners.is_empty() {
            let usable = body.last().is_some_and(|last| {
                let block = Block::parse(&last.content);
                !block.is_picture() && !block.is_container()
            });
            if !usable {
                body.push(Node::new(Block::default().to_content()));
            }
            owners.push(vec![body.len() - 1]);
            level = 0;
        } else if level == 0 {
            // A list of the other kind straight after, or one that counts anew: a
            // paragraph of its own.
            let owner = node_at(&mut body, &owners[0]);
            let block = Block::parse(&owner.content);
            let numbered = block.has_class(styles::NUMBERS);
            let next = styles::start(&block.classes) + owner.children.len();
            let anew = numbered && item.number.is_some_and(|n| n != next);
            if (numbered != item.numbered || anew) && !owner.children.is_empty() {
                body.push(Node::new(Block::default().to_content()));
                owners = vec![vec![body.len() - 1]];
            }
        }
        let level = level.min(owners.len() - 1);
        owners.truncate(level + 1);
        let owner_path = owners[level].clone();
        let owner = node_at(&mut body, &owner_path);
        if item.numbered && owner.children.is_empty() {
            let mut block = Block::parse(&owner.content);
            block.add_class(styles::NUMBERS);
            if let Some(n) = item.number.filter(|n| *n > 1) {
                block.add_class(&format!("{}{n}", styles::START));
            }
            owner.content = block.to_content();
        }
        owner.children.push(Node::new(content));
        let mut path = owner_path;
        path.push(owner.children.len() - 1);
        owners.push(path);
    }
    body
}

fn node_at<'a>(body: &'a mut [Node], path: &[usize]) -> &'a mut Node {
    let (first, rest) = path.split_first().expect("a path is never empty");
    let mut node = &mut body[*first];
    for &i in rest {
        node = &mut node.children[i];
    }
    node
}

/// The named page size nearest to `width_mm` by `height_mm`, and whether it is
/// landscape (wider than high).
pub(crate) fn page_size(width_mm: f32, height_mm: f32) -> (String, bool) {
    let landscape = width_mm > height_mm;
    let (short, long) = if landscape {
        (height_mm, width_mm)
    } else {
        (width_mm, height_mm)
    };
    let name = doc::PAGE_SIZES
        .iter()
        .min_by(|a, b| {
            let da = (a.1 - short).powi(2) + (a.2 - long).powi(2);
            let db = (b.1 - short).powi(2) + (b.2 - long).powi(2);
            da.total_cmp(&db)
        })
        .map_or("A4", |(name, _, _)| name);
    (name.to_owned(), landscape)
}

/// Put the page's size, orientation and left margin, all in millimetres, into
/// `settings`.
pub(crate) fn set_page(settings: &mut Settings, width_mm: f32, height_mm: f32, margin_mm: f32) {
    if width_mm > 0.0 && height_mm > 0.0 {
        let (size, landscape) = page_size(width_mm, height_mm);
        settings.size = size;
        settings.landscape = landscape;
    }
    if margin_mm.is_finite() {
        settings.set(
            doc::KEY_MARGIN,
            &format!("{}mm", (margin_mm * 10.0).round() / 10.0),
        );
    }
}

/// A length as ODF and CSS write it (`2cm`, `0.79in`, `12pt`) in millimetres.
pub(crate) fn length_mm(value: &str) -> Option<f32> {
    let value = value.trim();
    let end = value
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
        .unwrap_or(value.len());
    let n: f32 = value[..end].parse().ok()?;
    let mm = match value[end..].trim() {
        "mm" => n,
        "cm" => n * 10.0,
        "in" | "inch" => n * 25.4,
        "pt" => n * 25.4 / 72.0,
        "pc" => n * 25.4 / 6.0,
        "px" => n * 25.4 / 96.0,
        _ => return None,
    };
    mm.is_finite().then_some(mm)
}

/// A picture's size class from its width as a share of the text's.
pub(crate) fn size_class(share: f32) -> &'static str {
    match share {
        s if s <= 0.30 => "small",
        s if s <= 0.60 => "medium",
        s if s <= 0.85 => "large",
        _ => "full",
    }
}

/// The span class of a text colour (`RRGGBB`), when it is clearly one of the
/// colours the word processor has. Black, greys and colours in between are none.
pub(crate) fn hue_class(hex: &str) -> Option<&'static str> {
    let hex = hex.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    let (r, g, b) = (
        ((n >> 16) & 0xFF) as f32 / 255.0,
        ((n >> 8) & 0xFF) as f32 / 255.0,
        (n & 0xFF) as f32 / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max < 0.2 || max - min < 0.25 * max {
        return None;
    }
    let d = max - min;
    let hue = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    match hue {
        h if !(30.0..330.0).contains(&h) => Some("red"),
        h if (75.0..165.0).contains(&h) => Some("green"),
        h if (180.0..270.0).contains(&h) => Some("blue"),
        _ => None,
    }
}

/// How a run of text looks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Format {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub highlight: bool,
    /// A span class for its colour (`red`, `blue`, `green`).
    pub color: Option<&'static str>,
    /// Where it links to.
    pub link: Option<String>,
}

/// Text properties as a style or a run sets them: `None` for what it leaves as
/// it was.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TextProps {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub highlight: Option<bool>,
    pub color: Option<Option<&'static str>>,
    /// The same colour as it is, `None` for one the reader leaves to the page.
    pub rgb: Option<Option<u32>>,
    pub font: Option<String>,
    pub size_pt: Option<f32>,
}

impl TextProps {
    /// `other` over these: what it sets wins.
    pub fn over(&mut self, other: &TextProps) {
        fn take<T: Clone>(to: &mut Option<T>, from: &Option<T>) {
            if from.is_some() {
                to.clone_from(from);
            }
        }
        take(&mut self.bold, &other.bold);
        take(&mut self.italic, &other.italic);
        take(&mut self.underline, &other.underline);
        take(&mut self.highlight, &other.highlight);
        take(&mut self.color, &other.color);
        take(&mut self.rgb, &other.rgb);
        take(&mut self.font, &other.font);
        take(&mut self.size_pt, &other.size_pt);
    }

    /// How a style that the word processor has too is set.
    pub fn look(&self) -> Look {
        Look {
            size_pt: self.size_pt,
            bold: Some(self.bold.unwrap_or(false)),
            italic: self.italic.filter(|i| *i),
            color: self.rgb.flatten(),
            before_pt: None,
            after_pt: None,
        }
    }

    /// `format` with these over it.
    pub fn apply(&self, format: &Format) -> Format {
        let mut format = format.clone();
        if let Some(on) = self.bold {
            format.bold = on;
        }
        if let Some(on) = self.italic {
            format.italic = on;
        }
        if let Some(on) = self.underline {
            format.underline = on;
        }
        if let Some(on) = self.highlight {
            format.highlight = on;
        }
        if let Some(color) = self.color {
            format.color = color;
        }
        format
    }
}

/// The inline markup of one paragraph, built run by run.
#[derive(Debug, Default)]
pub(crate) struct Inline {
    runs: Vec<(Format, String)>,
}

impl Inline {
    pub fn push(&mut self, format: &Format, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.runs.last_mut() {
            Some((last, run)) if last == format => run.push_str(text),
            _ => self.runs.push((format.clone(), text.to_owned())),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// The markup, every text escaped so that nothing in it reads as a tag.
    pub fn take(&mut self) -> String {
        let mut out = String::new();
        let runs = std::mem::take(&mut self.runs);
        let mut i = 0;
        while i < runs.len() {
            let link = runs[i].0.link.clone();
            let mut j = i;
            while j < runs.len() && runs[j].0.link == link {
                j += 1;
            }
            if let Some(href) = &link {
                out.push_str(&format!(
                    "<a href=\"{}\">",
                    sicompass_sdk::markup::escape_attribute(href)
                ));
            }
            for (format, text) in &runs[i..j] {
                // A link shows as one already: no underline or colour of its own.
                let in_link = link.is_some();
                let mut classes = Vec::new();
                if format.highlight {
                    classes.push("highlight");
                }
                if let Some(color) = format.color.filter(|_| !in_link) {
                    classes.push(color);
                }
                let mut close = Vec::new();
                if !classes.is_empty() {
                    out.push_str(&format!("<span class=\"{}\">", classes.join(" ")));
                    close.push("</span>");
                }
                for (on, tag) in [
                    (format.bold, "b"),
                    (format.italic, "i"),
                    (format.underline && !in_link, "u"),
                ] {
                    if on {
                        out.push_str(&format!("<{tag}>"));
                        close.push(match tag {
                            "b" => "</b>",
                            "i" => "</i>",
                            _ => "</u>",
                        });
                    }
                }
                out.push_str(&tags::escape(text));
                for tag in close.iter().rev() {
                    out.push_str(tag);
                }
            }
            if link.is_some() {
                out.push_str("</a>");
            }
            i = j;
        }
        out
    }
}

/// What a reader has made of one paragraph of the document so far: the
/// paragraphs it became (a picture in it splits it), and the text after the last.
pub(crate) struct ParaBuilder {
    /// Its block, without text.
    pub block: Block,
    pub list: Option<ListItem>,
    pub inline: Inline,
    pub out: Vec<Para>,
    /// A page break came, so the next paragraph starts a new page.
    pub page_break: bool,
    /// What its text looks like, the letters counted for each size and font.
    pub measured: Measured,
    text: Vec<(Option<f32>, Option<String>, usize)>,
    bold: usize,
    /// In a page header or footer, what comes before each tab: the left, the middle
    /// and the right of the line.
    pub cells: Option<Vec<String>>,
    /// Pictures behind the page the paragraph is on.
    pub behind: Vec<Para>,
}

impl ParaBuilder {
    pub fn new(block: Block, list: Option<ListItem>, page_break: bool) -> Self {
        ParaBuilder {
            block,
            list,
            inline: Inline::default(),
            out: Vec::new(),
            page_break,
            measured: Measured::default(),
            text: Vec::new(),
            bold: 0,
            cells: None,
            behind: Vec::new(),
        }
    }

    /// `text` in `format`, which `props` say all of.
    pub fn push(&mut self, format: &Format, props: &TextProps, text: &str) {
        self.inline.push(format, text);
        let letters = text.chars().filter(|c| !c.is_whitespace()).count();
        if format.bold {
            self.bold += letters;
        }
        self.text.push((props.size_pt, props.font.clone(), letters));
    }

    /// A tab, which a page header or footer uses to get to the middle and the right.
    pub fn tab(&mut self, format: &Format) {
        match &mut self.cells {
            Some(cells) => {
                let text = self.inline.take();
                cells.push(text);
            }
            None => self.inline.push(format, "    "),
        }
    }

    /// The look of the text so far, for a paragraph of it.
    fn measure(&mut self) -> Option<Measured> {
        let text = std::mem::take(&mut self.text);
        let most = |i: usize| {
            text.iter()
                .filter(|t| t.2 > 0)
                .map(|t| {
                    let same = |o: &&(Option<f32>, Option<String>, usize)| match i {
                        0 => o.0 == t.0,
                        _ => o.1 == t.1,
                    };
                    (text.iter().filter(same).map(|o| o.2).sum::<usize>(), t)
                })
                .max_by_key(|(n, _)| *n)
                .map(|(_, t)| t)
        };
        let mut measured = self.measured.clone();
        measured.letters = text.iter().map(|t| t.2).sum();
        measured.bold = std::mem::take(&mut self.bold) * 2 > measured.letters;
        if let Some(t) = most(0) {
            measured.size = t.0;
        }
        if let Some(t) = most(1) {
            measured.font = t.1.clone();
        }
        Some(measured)
    }

    fn para(&mut self, block: Block, list: Option<ListItem>) -> Para {
        Para {
            measured: self.measure(),
            ..Para::new(block, list)
        }
    }

    fn next_block(&mut self) -> Block {
        let mut block = self.block.clone();
        if std::mem::take(&mut self.page_break) {
            block.add_class(styles::PAGE_BREAK);
        }
        block
    }

    /// End the paragraph so far when it has text.
    fn flush(&mut self) {
        if self.inline.is_empty() {
            return;
        }
        let mut block = self.next_block();
        block.inline = self.inline.take();
        // Only its first part is the list item.
        let list = if self.out.is_empty() { self.list } else { None };
        let para = self.para(block, list);
        self.out.push(para);
    }

    /// A page break inside the paragraph: what follows starts a new page.
    pub fn page_break(&mut self) {
        self.flush();
        self.page_break = true;
    }

    /// A picture inside the paragraph: a paragraph of its own.
    pub fn picture(&mut self, src: &str, alt: &str, share: Option<f32>) {
        self.flush();
        let mut block = Block::picture_of(src, alt);
        if let Some(share) = share.filter(|s| s.is_finite() && *s > 0.0) {
            for (id, _) in styles::PICTURE_SIZES {
                block.remove_class(id);
            }
            let class = size_class(share);
            block.add_class(class);
            // A logo or a banner is not nearly the size of its class.
            if (share - styles::picture_width(&[class.to_owned()])).abs() > 0.13
                && (0.02..0.96).contains(&share)
            {
                block.add_class(&format!(
                    "{}{}",
                    styles::WIDTH,
                    (share * 100.0).round().max(1.0)
                ));
            }
        }
        for class in &self.block.classes {
            if matches!(class.as_str(), "center" | "right") {
                block.add_class(class);
            }
        }
        if std::mem::take(&mut self.page_break) {
            block.add_class(styles::PAGE_BREAK);
        }
        self.out.push(Para::new(block, None));
    }

    /// The paragraphs, and whether a page break is still to come at the next.
    pub fn finish(mut self) -> (Vec<Para>, bool) {
        if !self.inline.is_empty() || self.out.is_empty() {
            let mut block = self.next_block();
            block.inline = self.inline.take();
            let list = if self.out.is_empty() { self.list } else { None };
            let para = self.para(block, list);
            self.out.push(para);
        }
        (self.out, self.page_break)
    }
}

/// Where the pictures of a document go, and how the tree names them.
pub(crate) struct Pictures {
    dir: PathBuf,
    doc_dir: PathBuf,
    /// Pictures already written, by their place in the zip: their `src`.
    written: HashMap<String, String>,
}

impl Pictures {
    pub fn new(doc: &Path, dir: &Path) -> Self {
        let doc_dir = match doc.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        Pictures {
            dir: dir.to_path_buf(),
            doc_dir,
            written: HashMap::new(),
        }
    }

    /// Write the picture at `name` in the zip into the folder and give its `src`.
    /// `None` when the zip has no such file.
    pub fn save<R: Read + Seek>(
        &mut self,
        zip: &mut ZipArchive<R>,
        name: &str,
    ) -> Result<Option<String>, String> {
        if let Some(src) = self.written.get(name) {
            return Ok(Some(src.clone()));
        }
        let Some(bytes) = read_bytes(zip, name) else {
            return Ok(None);
        };
        self.keep(name, &bytes).map(Some)
    }

    /// Write `bytes`, the picture called `name` in the document, into the folder
    /// and give its `src`.
    pub fn keep(&mut self, name: &str, bytes: &[u8]) -> Result<String, String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let file = self.free_name(&safe_file_name(name), bytes);
        let target = self.dir.join(&file);
        if !target.exists() {
            std::fs::write(&target, bytes).map_err(|e| format!("{}: {e}", target.display()))?;
        }
        let src = self.src_of(&target);
        self.written.insert(name.to_owned(), src.clone());
        Ok(src)
    }

    /// A name in the folder for `wanted`: itself, or with `-2`, `-3`… before its
    /// extension when a different file has it. The same picture keeps its name.
    fn free_name(&self, wanted: &str, bytes: &[u8]) -> String {
        let (stem, ext) = match wanted.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => (stem.to_owned(), format!(".{ext}")),
            _ => (wanted.to_owned(), String::new()),
        };
        let taken_by_other = |name: &str| {
            let path = self.dir.join(name);
            path.exists() && std::fs::read(&path).map_or(true, |old| old != bytes)
        };
        let mut name = wanted.to_owned();
        let mut n = 2;
        while taken_by_other(&name) {
            name = format!("{stem}-{n}{ext}");
            n += 1;
        }
        name
    }

    fn src_of(&self, target: &Path) -> String {
        let target_abs = absolute(target);
        let doc_abs = absolute(&self.doc_dir);
        match target_abs.strip_prefix(&doc_abs) {
            Ok(rel) => rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/"),
            Err(_) => target_abs.to_string_lossy().into_owned(),
        }
    }
}

/// `path` made absolute, through its links when it exists.
fn absolute(path: &Path) -> PathBuf {
    if let Ok(path) = path.canonicalize() {
        return path;
    }
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The last part of a name in a zip, as a file name that is safe anywhere.
fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_start_matches('.');
    if clean.is_empty() || clean.chars().all(|c| c == '.') {
        "picture".to_owned()
    } else {
        clean.to_owned()
    }
}

/// A part of the zip, by name, as text.
pub(crate) fn read_text<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> Option<String> {
    let bytes = read_bytes(zip, name)?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub(crate) fn read_bytes<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let mut file = zip.by_name(name).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// `base/relative` inside a zip, with `..` and `.` worked out. A target starting
/// with `/` is from the zip's root.
pub(crate) fn zip_join(base: &str, relative: &str) -> String {
    let mut parts: Vec<&str> = if relative.starts_with('/') {
        Vec::new()
    } else {
        base.split('/').filter(|p| !p.is_empty()).collect()
    };
    for part in Path::new(relative.trim_start_matches('/')).components() {
        match part {
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(p) => parts.push(p.to_str().unwrap_or_default()),
            _ => {}
        }
    }
    parts.join("/")
}

/// An XML element, as much of it as the readers need.
#[derive(Debug, Default, Clone)]
pub(crate) struct El {
    /// Its qualified name (`w:p`).
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<Kid>,
}

#[derive(Debug, Clone)]
pub(crate) enum Kid {
    El(El),
    Text(String),
}

impl El {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Its child elements.
    pub fn elements(&self) -> impl Iterator<Item = &El> {
        self.kids.iter().filter_map(|k| match k {
            Kid::El(e) => Some(e),
            Kid::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&El> {
        self.elements().find(|e| e.name == name)
    }

    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a El> {
        self.elements().filter(move |e| e.name == name)
    }

    /// The first element called `name` at any depth below this one.
    pub fn find(&self, name: &str) -> Option<&El> {
        self.elements().find_map(|e| {
            if e.name == name {
                Some(e)
            } else {
                e.find(name)
            }
        })
    }

    /// `path` of child names, one level each.
    pub fn at(&self, path: &[&str]) -> Option<&El> {
        path.iter().try_fold(self, |el, name| el.child(name))
    }
}

/// Parse XML into its root element.
pub(crate) fn parse_xml(text: &str) -> Result<El, String> {
    let mut reader = quick_xml::Reader::from_str(text);
    reader.config_mut().expand_empty_elements = true;
    let mut stack: Vec<El> = vec![El::default()];
    let mut version = XmlVersion::Implicit1_0;
    loop {
        let event = reader
            .read_event()
            .map_err(|e| format!("broken XML at byte {}: {e}", reader.buffer_position()))?;
        match event {
            Event::Decl(decl) => {
                if decl.version().is_ok_and(|v| v.as_ref() == "1.1") {
                    version = XmlVersion::Explicit1_1;
                }
            }
            Event::Start(start) => {
                let mut el = El {
                    name: start.name().as_ref().to_owned(),
                    ..El::default()
                };
                for attr in start.attributes().with_checks(false).flatten() {
                    let value = attr
                        .normalized_value(version)
                        .map_or_else(|_| attr.value.to_string(), |v| v.into_owned());
                    el.attrs.push((attr.key.as_ref().to_owned(), value));
                }
                stack.push(el);
            }
            Event::End(_) => {
                let el = stack.pop().ok_or("broken XML: an end with no start")?;
                stack
                    .last_mut()
                    .ok_or("broken XML: an end with no start")?
                    .kids
                    .push(Kid::El(el));
            }
            Event::Text(text) => push_text(&mut stack, &text.xml_content(version)),
            Event::CData(data) => push_text(&mut stack, &data.xml_content(version)),
            Event::GeneralRef(r) => {
                let ch = match r.resolve_char_ref() {
                    Ok(Some(c)) => Some(c),
                    _ => match r.as_ref() {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        _ => None,
                    },
                };
                if let Some(c) = ch {
                    push_text(&mut stack, c.encode_utf8(&mut [0; 4]));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 {
        return Err("broken XML: an element is not closed".to_owned());
    }
    stack
        .pop()
        .and_then(|top| {
            top.kids.into_iter().find_map(|k| match k {
                Kid::El(e) => Some(e),
                Kid::Text(_) => None,
            })
        })
        .ok_or_else(|| "no XML in it".to_owned())
}

fn push_text(stack: &mut [El], text: &str) {
    let Some(el) = stack.last_mut() else {
        return;
    };
    if let Some(Kid::Text(last)) = el.kids.last_mut() {
        last.push_str(text);
    } else {
        el.kids.push(Kid::Text(text.to_owned()));
    }
}
