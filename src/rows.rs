//! The list's rows for what has no text of its own: a table's row, a cell with several
//! paragraphs, and what is at the top or bottom of the pages.
//!
//! Such a row shows what is in it, laid out as on the page, and Right goes in, where
//! each cell and paragraph is a row of its own. It has no field, so the app tells the
//! plugin which one it goes into by the `<id>` in it, and its `<src=N>` is what the
//! commands and Ctrl+D name it by.

use std::path::Path;

use sicompass_sdk::ff::Node;
use sicompass_sdk::{markup, tags};

use crate::doc::{self, Block};
use crate::styles;

/// The row of container `node`, number `n` in the document. `label` goes before what is
/// in it.
pub fn container_row(node: &Node, n: usize, label: Option<&str>, base: &Path) -> String {
    let block = Block::parse(&node.content);
    let mut show = Preview {
        base,
        // Right opens a row with two pictures or links picture by picture, and the
        // level under it could not be reached. One picture is no trouble.
        pictures: pictures_in(node) == 1,
    };
    let mut inside = String::new();
    show.children(node, &block, 0, &mut inside);
    let label = label
        .map(|l| {
            let colon = if inside.trim().is_empty() { "" } else { ": " };
            format!("{}{colon}", tags::escape(l))
        })
        .unwrap_or_default();
    format!(
        "{}{}{}{label}{}</{}>",
        block.open_tag(),
        tags::format_id(&n.to_string()),
        tags::format_src(n),
        inside.trim_end(),
        block.tag
    )
}

/// The node number in a row, wherever in it that is.
pub fn number_of(row: &str) -> Option<usize> {
    let at = row.find("<src=")?;
    tags::extract_src(&row[at..]).map(|(n, _)| n)
}

fn pictures_in(node: &Node) -> usize {
    node.content.matches("<img").count() + node.children.iter().map(pictures_in).sum::<usize>()
}

struct Preview<'a> {
    base: &'a Path,
    pictures: bool,
}

impl Preview<'_> {
    /// What is in a container. Between two blocks is a space, which is not drawn but
    /// keeps their words apart when the row is read out.
    fn children(&mut self, node: &Node, block: &Block, depth: usize, out: &mut String) {
        for child in &node.children {
            if block.is_row() {
                self.cell(child, depth, out);
            } else {
                self.block(child, depth, None, out);
            }
            out.push(' ');
        }
    }

    /// A cell in a row: a box with its colour and its width, and its paragraphs in it.
    fn cell(&mut self, node: &Node, depth: usize, out: &mut String) {
        let mut block = Block::parse(&node.content);
        if block.is_cell() {
            out.push_str(&block.open_tag());
            self.children(node, &block, depth, out);
            out.push_str("</div>");
            return;
        }
        let of_cell = |c: &String| {
            c == styles::PLAIN
                || c == styles::MERGED
                || c.starts_with(styles::SPAN)
                || c.starts_with(styles::FILL)
        };
        let mut classes = vec![styles::CELL.to_owned()];
        classes.extend(block.classes.iter().filter(|c| of_cell(c)).cloned());
        block.classes.retain(|c| !of_cell(c));
        out.push_str(&Block::container(classes).open_tag());
        self.shown(&block, None, out);
        self.items(node, &block, depth, out);
        out.push_str("</div>");
    }

    fn block(&mut self, node: &Node, depth: usize, marker: Option<&str>, out: &mut String) {
        let block = Block::parse(&node.content);
        if block.is_container() {
            out.push_str(&block.open_tag());
            self.children(node, &block, depth, out);
            out.push_str("</div>");
            return;
        }
        self.shown(&block, marker, out);
        self.items(node, &block, depth, out);
    }

    /// The items of a list in it.
    fn items(&mut self, node: &Node, block: &Block, depth: usize, out: &mut String) {
        let kind = styles::list_kind(&block.classes);
        let start = styles::start(&block.classes) - 1;
        for (i, child) in node.children.iter().enumerate() {
            out.push(' ');
            let marker = styles::marker(kind, depth, start + i);
            self.block(child, depth + 1, Some(&marker), out);
        }
    }

    fn shown(&mut self, block: &Block, marker: Option<&str>, out: &mut String) {
        let picture = block.is_picture() && !self.pictures;
        let mut inside = String::new();
        self.inline(&markup::parse(&block.inline), &mut inside);
        if picture {
            out.push_str(&format!("<p>{inside}</p>"));
            return;
        }
        out.push_str(&block.open_tag());
        if let Some(marker) = marker {
            out.push_str(&format!("{} ", tags::escape(marker)));
        }
        out.push_str(&inside);
        out.push_str(&format!("</{}>", block.tag));
    }

    /// A paragraph's text with its bold and its colours. A link is its text here, and a
    /// picture its description where it cannot be shown.
    fn inline(&mut self, nodes: &[markup::Node], out: &mut String) {
        for node in nodes {
            let e = match node {
                markup::Node::Text(text) => {
                    out.push_str(text);
                    continue;
                }
                markup::Node::Element(e) => e,
            };
            match e.tag {
                "img" => {
                    let alt = e.alt.as_deref().unwrap_or_default();
                    if self.pictures {
                        let src = e.src.as_deref().unwrap_or_default();
                        out.push_str(&doc::image_tag(&crate::absolute(self.base, src), alt));
                    } else {
                        out.push_str(&tags::escape(alt.trim()));
                    }
                }
                "b" | "i" | "u" => {
                    out.push_str(&format!("<{}>", e.tag));
                    self.inline(&e.children, out);
                    out.push_str(&format!("</{}>", e.tag));
                }
                "span" if !e.classes.is_empty() => {
                    out.push_str(&format!("<span class=\"{}\">", e.classes.join(" ")));
                    self.inline(&e.children, out);
                    out.push_str("</span>");
                }
                _ => self.inline(&e.children, out),
            }
        }
    }
}
