//! A document: a `.ff` tree whose first node is its header, and whose other nodes
//! are paragraphs.
//!
//! ```text
//! (root)
//! ├── header                    the document's settings, `key: value` each
//! │   ├── size: A4
//! │   └── font: Liberation Serif
//! ├── <p class="title">Notes</p>
//! ├── <p class="numbers">Steps</p>
//! │   ├── <p>Open it</p>        a list item: a paragraph's child
//! │   └── <p>Read it</p>
//! └── <div class="picture medium"><img src="cat.jpg" alt="cat"></div>
//! ```
//!
//! A paragraph's content is one HTML block: its tag and classes say its style
//! ([`crate::styles`]), and what is inside is the text with its inline markup, which
//! is what the user edits. A node written by anything else (the text editor) reads as
//! a plain paragraph of that text. A tree with no header reads as having the default
//! settings, and gets a header the first time a setting changes.

use sicompass_sdk::ff::Node;
use sicompass_sdk::markup;

use crate::styles;

/// The content of the header node.
pub const HEADER: &str = "header";

/// The page sizes a document can have, in millimetres, portrait.
pub const PAGE_SIZES: &[(&str, f32, f32)] = &[
    ("A4", 210.0, 297.0),
    ("A5", 148.0, 210.0),
    ("Letter", 215.9, 279.4),
    ("Legal", 215.9, 355.6),
];

pub const ORIENTATIONS: &[&str] = &["portrait", "landscape"];

/// The setting keys, in the order the header shows them.
pub const KEY_SIZE: &str = "size";
pub const KEY_ORIENTATION: &str = "orientation";
pub const KEY_MARGIN: &str = "margin";
pub const KEY_FONT: &str = "font";
pub const KEY_HEADING_FONT: &str = "heading-font";
pub const KEY_FONT_SIZE: &str = "font-size";
pub const KEY_LINE_HEIGHT: &str = "line-height";

/// Settings that a header has only when a document needs them, like the look of a
/// style ([`styles::Look`], under the style's id).
pub const KEY_MARGIN_TOP: &str = "margin-top";
pub const KEY_MARGIN_BOTTOM: &str = "margin-bottom";
/// Where the page's number is, when it is on its own: `bottom center`, and
/// `not-first` for a first page without one.
pub const KEY_PAGE_NUMBER: &str = "page-number";

/// The text settings, which the header shows as inputs, in order.
pub const TEXT_KEYS: &[&str] = &[
    KEY_MARGIN,
    KEY_FONT,
    KEY_HEADING_FONT,
    KEY_FONT_SIZE,
    KEY_LINE_HEIGHT,
];

/// The body font of a new document. Where it is not installed a font made to its
/// widths stands in (Times New Roman, Tinos), and the app's own where none is.
pub const DEFAULT_FONT: &str = "Liberation Serif";

/// A document's settings, from its header.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub size: String,
    pub landscape: bool,
    pub margin_mm: f32,
    /// The body's font family, empty for the app's own.
    pub font: String,
    /// The headings' font family, empty for the body's.
    pub heading_font: String,
    pub font_size_pt: f32,
    pub line_height: f32,
    /// Settings this version does not know, kept as they were.
    pub other: Vec<(String, String)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            size: "A4".to_owned(),
            landscape: false,
            margin_mm: 25.0,
            font: DEFAULT_FONT.to_owned(),
            heading_font: String::new(),
            font_size_pt: 11.0,
            line_height: 1.3,
            other: Vec::new(),
        }
    }
}

/// A number at the start of `value`, before any unit (`25mm`, `11 pt`).
fn number(value: &str) -> Option<f32> {
    let value = value.trim();
    let end = value
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(value.len());
    let n: f32 = value[..end].replace(',', ".").parse().ok()?;
    n.is_finite().then_some(n)
}

impl Settings {
    /// The settings a header node holds. What does not read is the default.
    pub fn from_header(header: Option<&Node>) -> Settings {
        let mut s = Settings::default();
        let Some(header) = header else {
            return s;
        };
        for child in &header.children {
            let Some((key, value)) = child.content.split_once(':') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            if !s.set(key, value) {
                s.other.push((key.to_owned(), value.to_owned()));
            }
        }
        s
    }

    /// Set `key` from what the user wrote. `false` for a key this version does
    /// not know or a value that does not read, which leaves the setting as it was.
    pub fn set(&mut self, key: &str, value: &str) -> bool {
        let value = value.trim();
        match key {
            KEY_SIZE => match PAGE_SIZES
                .iter()
                .find(|(name, _, _)| name.eq_ignore_ascii_case(value))
            {
                Some((name, _, _)) => self.size = (*name).to_owned(),
                None => return false,
            },
            KEY_ORIENTATION => match value.to_ascii_lowercase().as_str() {
                "portrait" => self.landscape = false,
                "landscape" => self.landscape = true,
                _ => return false,
            },
            KEY_MARGIN => match number(value).filter(|m| (0.0..=100.0).contains(m)) {
                Some(m) => self.margin_mm = m,
                None => return false,
            },
            KEY_FONT => self.font = value.to_owned(),
            KEY_HEADING_FONT => self.heading_font = value.to_owned(),
            KEY_FONT_SIZE => match number(value).filter(|n| (4.0..=96.0).contains(n)) {
                Some(n) => self.font_size_pt = n,
                None => return false,
            },
            KEY_LINE_HEIGHT => match number(value).filter(|n| (0.8..=4.0).contains(n)) {
                Some(n) => self.line_height = n,
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// The value of `key` as the header shows and stores it.
    pub fn get(&self, key: &str) -> String {
        match key {
            KEY_SIZE => self.size.clone(),
            KEY_ORIENTATION => ORIENTATIONS[usize::from(self.landscape)].to_owned(),
            KEY_MARGIN => format!("{}mm", trim_number(self.margin_mm)),
            KEY_FONT => self.font.clone(),
            KEY_HEADING_FONT => self.heading_font.clone(),
            KEY_FONT_SIZE => format!("{}pt", trim_number(self.font_size_pt)),
            KEY_LINE_HEIGHT => trim_number(self.line_height),
            other => self
                .other
                .iter()
                .find(|(k, _)| k == other)
                .map(|(_, v)| v.clone())
                .unwrap_or_default(),
        }
    }

    /// The header node that holds these settings.
    pub fn to_header(&self) -> Node {
        let mut children: Vec<Node> = [KEY_SIZE, KEY_ORIENTATION]
            .iter()
            .chain(TEXT_KEYS)
            .map(|key| Node::new(format!("{key}: {}", self.get(key))))
            .collect();
        children.extend(
            self.other
                .iter()
                .map(|(k, v)| Node::new(format!("{k}: {v}"))),
        );
        Node::branch(HEADER, children)
    }

    /// The page, in millimetres, turned for landscape.
    pub fn page_mm(&self) -> (f32, f32) {
        let (w, h) = PAGE_SIZES
            .iter()
            .find(|(name, _, _)| *name == self.size)
            .map_or((210.0, 297.0), |(_, w, h)| (*w, *h));
        if self.landscape { (h, w) } else { (w, h) }
    }

    /// How this document sets the paragraph style `id` (or [`styles::LIST_LOOK`]).
    pub fn look(&self, id: &str) -> styles::Look {
        styles::Look::parse(&self.get(id))
    }

    /// `style` as this document has it.
    pub fn resolve(&self, style: &styles::BlockStyle) -> styles::Resolved {
        style.with(self.look(style.id), self.font_size_pt)
    }

    /// The margins above and below the text, in millimetres: their own, or the one
    /// for every side.
    pub fn margins_mm(&self) -> (f32, f32) {
        let of = |key: &str| {
            number(&self.get(key))
                .filter(|m| (0.0..=150.0).contains(m))
                .unwrap_or(self.margin_mm)
        };
        (of(KEY_MARGIN_TOP), of(KEY_MARGIN_BOTTOM))
    }

    /// Set `key`, one that a header has only when a document needs it.
    pub fn set_other(&mut self, key: &str, value: String) {
        match self.other.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value,
            None => self.other.push((key.to_owned(), value)),
        }
    }

    /// The headings' family: their own, or the body's.
    pub fn heading_family(&self) -> &str {
        if self.heading_font.trim().is_empty() {
            &self.font
        } else {
            &self.heading_font
        }
    }
}

fn trim_number(n: f32) -> String {
    let s = format!("{n:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Whether the root's first node is a header.
pub fn has_header(root: &Node) -> bool {
    root.children.first().is_some_and(|n| n.content == HEADER)
}

/// The header node, if the document has one.
pub fn header(root: &Node) -> Option<&Node> {
    root.children.first().filter(|n| n.content == HEADER)
}

/// The settings of the document at `root`.
pub fn settings(root: &Node) -> Settings {
    Settings::from_header(header(root))
}

/// The tree of a new document: a header with the default settings and one empty
/// paragraph to type into.
pub fn new_tree() -> Node {
    Node::branch(
        "",
        vec![
            Settings::default().to_header(),
            Node::new(Block::default().to_content()),
        ],
    )
}

/// The block tags a paragraph can be.
pub const BLOCK_TAGS: &[&str] = &["p", "h1", "h2", "h3", "div"];

/// One paragraph: its block's tag and classes, and the text inside with its
/// inline markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub tag: String,
    pub classes: Vec<String>,
    pub inline: String,
}

impl Default for Block {
    fn default() -> Self {
        Block {
            tag: "p".to_owned(),
            classes: Vec::new(),
            inline: String::new(),
        }
    }
}

impl Block {
    /// A node's content as a block. Anything that is not one block (text another
    /// program wrote) is a plain paragraph of that text.
    pub fn parse(content: &str) -> Block {
        Self::parse_block(content).unwrap_or_else(|| Block {
            inline: content.to_owned(),
            ..Block::default()
        })
    }

    fn parse_block(content: &str) -> Option<Block> {
        let rest = content.strip_prefix('<')?;
        let name_end = rest.find(|c: char| c == '>' || c.is_whitespace())?;
        let tag = rest[..name_end].to_ascii_lowercase();
        if !BLOCK_TAGS.contains(&tag.as_str()) {
            return None;
        }
        let open_end = rest.find('>')?;
        let attrs = &rest[name_end..open_end];
        let close = format!("</{tag}>");
        let body = rest[open_end + 1..].strip_suffix(close.as_str())?;
        // A block holds no other block of its kind: `<p>a</p><p>b</p>` is two,
        // which is text another program wrote.
        if body.contains(&format!("<{tag}>")) || body.contains(&format!("<{tag} ")) {
            return None;
        }
        Some(Block {
            tag,
            classes: class_attribute(attrs),
            inline: body.to_owned(),
        })
    }

    /// The node content for this block.
    pub fn to_content(&self) -> String {
        format!("{}{}</{}>", self.open_tag(), self.inline, self.tag)
    }

    /// `<p class="a b">`.
    pub fn open_tag(&self) -> String {
        if self.classes.is_empty() {
            format!("<{}>", self.tag)
        } else {
            format!("<{} class=\"{}\">", self.tag, self.classes.join(" "))
        }
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.classes.iter().any(|c| c == class)
    }

    pub fn add_class(&mut self, class: &str) {
        if !self.has_class(class) {
            self.classes.push(class.to_owned());
        }
    }

    pub fn remove_class(&mut self, class: &str) {
        self.classes.retain(|c| c != class);
    }

    pub fn style(&self) -> &'static styles::BlockStyle {
        styles::block_style(&self.tag, &self.classes)
    }

    /// Give the block paragraph style `style`, keeping its other classes.
    pub fn set_style(&mut self, style: &styles::BlockStyle) {
        for other in styles::BLOCK_STYLES.iter().filter_map(|s| s.class) {
            self.remove_class(other);
        }
        if !self.is_picture() && !self.is_container() {
            self.tag = style.tag.to_owned();
        }
        if let Some(class) = style.class {
            self.add_class(class);
        }
    }

    pub fn set_align(&mut self, align: styles::Align) {
        for (_, class, _) in styles::ALIGNMENTS {
            if let Some(class) = class {
                self.remove_class(class);
            }
        }
        if let Some((_, Some(class), _)) = styles::ALIGNMENTS.iter().find(|(a, _, _)| *a == align) {
            self.add_class(class);
        }
    }

    /// A picture paragraph: a `div` with class `picture`.
    pub fn is_picture(&self) -> bool {
        self.tag == "div" && self.has_class("picture")
    }

    fn is_div(&self, class: &str) -> bool {
        self.tag == "div" && self.has_class(class)
    }

    /// A row of a table: its children are cells.
    pub fn is_row(&self) -> bool {
        self.is_div(styles::ROW)
    }

    /// A cell that holds blocks of its own.
    pub fn is_cell(&self) -> bool {
        self.is_div(styles::CELL)
    }

    /// What is at the top or the bottom of the pages.
    pub fn is_running(&self) -> bool {
        self.is_div(styles::PAGE_HEADER) || self.is_div(styles::PAGE_FOOTER)
    }

    /// A block that has no text of its own, only blocks in it: its children are not
    /// a list.
    pub fn is_container(&self) -> bool {
        self.is_row() || self.is_cell() || self.is_running()
    }

    /// A container with these classes.
    pub fn container(classes: Vec<String>) -> Block {
        Block {
            tag: "div".to_owned(),
            classes,
            inline: String::new(),
        }
    }

    /// The first picture in the block, as `(src, alt)`.
    pub fn picture(&self) -> Option<(String, String)> {
        first_image(&markup::parse(&self.inline))
    }

    /// A picture paragraph of the picture at `src`, described by `alt`.
    pub fn picture_of(src: &str, alt: &str) -> Block {
        Block {
            tag: "div".to_owned(),
            classes: vec![
                "picture".to_owned(),
                styles::DEFAULT_PICTURE_SIZE.to_owned(),
            ],
            inline: image_tag(src, alt),
        }
    }

    /// The text of the block, its markup taken out, as the screen reader says it.
    pub fn plain(&self) -> String {
        markup::plain(&self.inline)
    }
}

/// `<img src="…" alt="…">`.
pub fn image_tag(src: &str, alt: &str) -> String {
    format!(
        "<img src=\"{}\" alt=\"{}\">",
        markup::escape_attribute(src),
        markup::escape_attribute(alt)
    )
}

fn first_image(nodes: &[markup::Node]) -> Option<(String, String)> {
    nodes.iter().find_map(|node| match node {
        markup::Node::Element(e) if e.tag == "img" => {
            Some((e.src.clone()?, e.alt.clone().unwrap_or_default()))
        }
        markup::Node::Element(e) => first_image(&e.children),
        markup::Node::Text(_) => None,
    })
}

/// The classes in a tag's attributes (` class="a b"`).
fn class_attribute(attrs: &str) -> Vec<String> {
    let Some(at) = attrs.find("class=") else {
        return Vec::new();
    };
    let rest = &attrs[at + 6..];
    let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
        return Vec::new();
    };
    let rest = &rest[1..];
    let end = rest.find(quote).unwrap_or(rest.len());
    rest[..end].split_whitespace().map(str::to_owned).collect()
}

/// Where a paragraph is: the child positions from the root, and its preorder
/// number (`<src=N>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub path: Vec<usize>,
    pub n: usize,
}

/// Every paragraph of the document in reading order, with how deep in a list it is
/// and its list marker: what the page and the exports lay out.
#[derive(Debug, Clone, PartialEq)]
pub struct Flow {
    pub path: Vec<usize>,
    pub block: Block,
    /// 0 for a paragraph, 1 for an item of one, and so on.
    pub depth: usize,
    /// The marker before an item, `None` for a paragraph.
    pub marker: Option<String>,
}

/// The document's paragraphs, header left out, items after the paragraph they
/// belong to. A table row is one entry, its cells not in it, and what is at the top
/// and bottom of the pages is left out.
pub fn flow(root: &Node) -> Vec<Flow> {
    flow_of(
        root,
        &[],
        usize::from(has_header(root))..root.children.len(),
    )
}

/// [`flow`] of some of the children of `node`, the container at path `at`.
pub fn flow_of(node: &Node, at: &[usize], which: std::ops::Range<usize>) -> Vec<Flow> {
    let mut out = Vec::new();
    for i in which {
        let mut path = at.to_vec();
        path.push(i);
        walk(&node.children[i], path, 0, None, &mut out);
    }
    out
}

/// The node at `path`.
pub fn node_at<'a>(root: &'a Node, path: &[usize]) -> Option<&'a Node> {
    path.iter().try_fold(root, |n, &i| n.children.get(i))
}

fn walk(node: &Node, path: Vec<usize>, depth: usize, marker: Option<String>, out: &mut Vec<Flow>) {
    let block = Block::parse(&node.content);
    if block.is_running() {
        return;
    }
    let (row, container) = (block.is_row(), block.is_container());
    let kind = styles::list_kind(&block.classes);
    let start = styles::start(&block.classes) - 1;
    if row || !container {
        out.push(Flow {
            path: path.clone(),
            block,
            depth,
            marker,
        });
    }
    if row {
        return;
    }
    for (n, child) in node.children.iter().enumerate() {
        let mut child_path = path.clone();
        child_path.push(n);
        let (depth, marker) = if container {
            (depth, None)
        } else {
            (depth + 1, Some(styles::marker(kind, depth, start + n)))
        };
        walk(child, child_path, depth, marker, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_reads_its_tag_classes_and_text() {
        let b = Block::parse(r#"<p class="title center">Hi <b>there</b></p>"#);
        assert_eq!(b.tag, "p");
        assert_eq!(b.classes, ["title", "center"]);
        assert_eq!(b.inline, "Hi <b>there</b>");
        assert_eq!(
            b.to_content(),
            r#"<p class="title center">Hi <b>there</b></p>"#
        );
        assert_eq!(b.style().id, "title");
        assert_eq!(b.plain(), "Hi there");
    }

    #[test]
    fn text_from_elsewhere_is_a_plain_paragraph() {
        for text in [
            "just words",
            "<p>a</p><p>b</p>",
            "<span>x</span>",
            "<p>open",
            "",
        ] {
            let b = Block::parse(text);
            assert_eq!(b.tag, "p", "{text}");
            assert_eq!(b.inline, text);
        }
    }

    #[test]
    fn styles_and_alignment_replace_each_other_and_keep_the_rest() {
        let mut b = Block::parse(r#"<p class="numbers center">x</p>"#);
        b.set_style(&styles::BLOCK_STYLES[2]);
        assert_eq!(b.to_content(), r#"<h1 class="numbers center">x</h1>"#);
        b.set_style(&styles::BLOCK_STYLES[1]);
        assert_eq!(b.to_content(), r#"<p class="numbers center title">x</p>"#);
        b.set_align(styles::Align::Right);
        assert_eq!(b.classes, ["numbers", "title", "right"]);
        b.set_align(styles::Align::Left);
        assert_eq!(b.classes, ["numbers", "title"]);
    }

    #[test]
    fn a_picture_paragraph_keeps_its_tag_when_styled() {
        let mut b = Block::picture_of("pics/cat \"1\".jpg", "a cat");
        assert!(b.is_picture());
        assert_eq!(
            b.picture(),
            Some(("pics/cat \"1\".jpg".to_owned(), "a cat".to_owned()))
        );
        b.set_style(&styles::BLOCK_STYLES[2]);
        assert_eq!(b.tag, "div");
        let again = Block::parse(&b.to_content());
        assert_eq!(again, b);
    }

    #[test]
    fn settings_read_write_and_keep_what_they_do_not_know() {
        let header = Node::branch(
            HEADER,
            vec![
                Node::new("size: letter"),
                Node::new("orientation: landscape"),
                Node::new("margin: 20 mm"),
                Node::new("font: Liberation Serif"),
                Node::new("font-size: 12,5pt"),
                Node::new("columns: 2"),
                Node::new("nonsense"),
            ],
        );
        let s = Settings::from_header(Some(&header));
        assert_eq!(s.size, "Letter");
        assert!(s.landscape);
        assert_eq!(s.margin_mm, 20.0);
        assert_eq!(s.font, "Liberation Serif");
        assert_eq!(s.heading_family(), "Liberation Serif");
        assert_eq!(s.font_size_pt, 12.5);
        assert_eq!(s.other, [("columns".to_owned(), "2".to_owned())]);
        assert_eq!(s.page_mm(), (279.4, 215.9));
        let again = Settings::from_header(Some(&s.to_header()));
        assert_eq!(again, s);
        assert_eq!(s.get(KEY_MARGIN), "20mm");
        assert_eq!(s.get(KEY_FONT_SIZE), "12.5pt");
    }

    #[test]
    fn a_setting_that_does_not_read_changes_nothing() {
        let mut s = Settings::default();
        assert!(!s.set(KEY_SIZE, "A0"));
        assert!(!s.set(KEY_MARGIN, "lots"));
        assert!(!s.set(KEY_FONT_SIZE, "1000"));
        assert!(!s.set("colour", "red"));
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn the_flow_is_the_paragraphs_in_reading_order_with_their_markers() {
        let root = Node::branch(
            "",
            vec![
                Settings::default().to_header(),
                Node::new("<p>intro</p>"),
                Node::branch(
                    r#"<p class="numbers">steps</p>"#,
                    vec![
                        Node::new("<p>one</p>"),
                        Node::branch("<p>two</p>", vec![Node::new("<p>two a</p>")]),
                    ],
                ),
            ],
        );
        let f = flow(&root);
        let seen: Vec<(String, usize, Option<String>)> = f
            .iter()
            .map(|p| (p.block.plain(), p.depth, p.marker.clone()))
            .collect();
        assert_eq!(
            seen,
            [
                ("intro".to_owned(), 0, None),
                ("steps".to_owned(), 0, None),
                ("one".to_owned(), 1, Some("1.".to_owned())),
                ("two".to_owned(), 1, Some("2.".to_owned())),
                ("two a".to_owned(), 2, Some("◦".to_owned())),
            ]
        );
        assert_eq!(f[4].path, [2, 1, 0]);
    }

    #[test]
    fn a_tree_without_a_header_has_the_default_settings_and_all_its_nodes() {
        let root = Node::branch("", vec![Node::new("plain text"), Node::new("more")]);
        assert!(!has_header(&root));
        assert_eq!(settings(&root), Settings::default());
        assert_eq!(flow(&root).len(), 2);
        assert!(has_header(&new_tree()));
    }
}
