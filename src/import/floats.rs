//! Text boxes and pictures that stand beside the text instead of in it, given a place
//! in it.
//!
//! The word processor has one column of blocks, so a box is read where it is on the
//! page, from the top down. Boxes next to each other are a row, as in a table, with
//! an empty cell where there is room between them. Word documents make room for
//! boxes with empty paragraphs, which are left out where a box takes their place.

use super::{Cell, Para, row_of};
use crate::doc::Block;
use crate::styles;

/// A box or picture on the page.
#[derive(Debug, Clone)]
pub(crate) struct Float {
    /// Its left side and width, as shares of the text's width.
    pub x: f32,
    pub w: f32,
    /// Its top, in points below where the page's text starts, and its height.
    pub y: f32,
    pub h: f32,
    /// How far down the paper it is put, in millimetres, when that is said.
    pub top_mm: Option<f32>,
    /// It has a line round it or a colour in it.
    pub lined: bool,
    pub fill: Option<u32>,
    /// Text goes round it rather than over it, so nothing makes room for it.
    pub wraps: bool,
    pub paras: Vec<Para>,
}

/// The document as it is read: its paragraphs, and what floats beside the last ones.
#[derive(Debug, Default)]
pub(crate) struct Body {
    pub paras: Vec<Para>,
    floats: Vec<Float>,
    /// Empty paragraphs since the first of the floats, with how far down each ends.
    held: Vec<(f32, Para)>,
    /// About how far down the page the text is, in points.
    pub y: f32,
    /// A page was started for a paragraph still to come, and nothing is on it yet.
    fresh: bool,
    /// The floats are the first thing on a new page.
    breaks: bool,
}

impl Body {
    /// A paragraph of text on lines `width` points wide, its height made out from how
    /// much text there is.
    pub fn push_text(&mut self, para: Para, width: f32) {
        let height = para.measured.as_ref().map_or(0.0, |m| {
            let size = m.size.unwrap_or(11.0);
            let per_line = (width / (size * 0.5)).max(1.0);
            let lines = (m.letters as f32 * 1.15 / per_line).ceil().max(1.0);
            let gaps = m.before.unwrap_or(0.0) + m.after.unwrap_or(0.0);
            gaps + lines * m.line.unwrap_or(1.2) * size
        });
        self.push(para, height);
    }

    /// Start a page for the paragraph about to be read, so that the boxes in it are on
    /// that page too.
    pub fn start_page(&mut self) {
        self.flush();
        self.y = 0.0;
        self.fresh = true;
    }

    /// A paragraph of the text, about `height` points high.
    pub fn push(&mut self, mut para: Para, height: f32) {
        let fresh = std::mem::take(&mut self.fresh);
        if para.block.has_class(styles::PAGE_BREAK) && !fresh {
            self.flush();
            self.y = 0.0;
        }
        if para.block.has_class(styles::BACKGROUND) {
            self.paras.push(para);
            return;
        }
        if para.block.has_class(styles::PAGE_BREAK) && !self.floats.is_empty() {
            para.block.remove_class(styles::PAGE_BREAK);
            self.breaks = true;
        }
        self.y += height;
        let empty = para.block.inline.is_empty() && para.children.is_empty();
        if empty && !self.floats.is_empty() {
            self.held.push((self.y, para));
            return;
        }
        self.flush();
        self.paras.push(para);
    }

    pub fn float(&mut self, float: Float) {
        self.floats.push(float);
    }

    /// Put the floats so far into the text.
    pub fn flush(&mut self) {
        let mut floats = std::mem::take(&mut self.floats);
        // Text goes on below a box it goes round, so what makes room for that is above
        // it, where the box has a place of its own on the page.
        let bottom = floats
            .iter()
            .filter_map(|f| match (f.wraps, f.top_mm) {
                (false, _) => Some(f.y + f.h),
                (true, Some(_)) => Some(f.y),
                (true, None) => None,
            })
            .fold(f32::MIN, f32::max);
        floats.sort_by(|a, b| a.y.total_cmp(&b.y));
        let mut rows: Vec<Vec<Float>> = Vec::new();
        for float in floats {
            let beside = rows.last().is_some_and(|row| {
                row.iter().any(|o| {
                    let shared = (o.y + o.h).min(float.y + float.h) - o.y.max(float.y);
                    shared > 0.4 * o.h.min(float.h)
                }) && row.iter().all(|o| apart(o, &float))
            });
            match rows.last_mut() {
                Some(row) if beside => row.push(float),
                _ => rows.push(vec![float]),
            }
        }
        let at = self.paras.len();
        for row in rows {
            self.paras.extend(settle_row(row));
        }
        if std::mem::take(&mut self.breaks)
            && let Some(first) = self.paras.get_mut(at)
        {
            first.block.add_class(styles::PAGE_BREAK);
        }
        for (end, para) in std::mem::take(&mut self.held) {
            if end > bottom {
                self.paras.push(para);
            }
        }
    }
}

/// Whether two boxes do not cover each other, a little apart.
fn apart(a: &Float, b: &Float) -> bool {
    let shared = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    shared < 0.15 * a.w.min(b.w)
}

/// Boxes side by side as blocks: one with no line round it as what is in it.
fn settle_row(mut row: Vec<Float>) -> Vec<Para> {
    let top = row.iter().filter_map(|f| f.top_mm).reduce(f32::min);
    let mark = |mut paras: Vec<Para>| {
        if let (Some(first), Some(mm)) = (paras.first_mut(), top) {
            first
                .block
                .add_class(&format!("{}{}", styles::TOP, mm.round()));
        }
        paras
    };
    if row.len() == 1 && !row[0].lined {
        return mark(row.remove(0).paras);
    }
    row.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut shares = Vec::new();
    let mut cells = Vec::new();
    let mut at = 0.0;
    for float in row {
        let x = float.x.clamp(at, 0.98);
        if x - at > 0.02 {
            shares.push(x - at);
            cells.push(Cell {
                plain: true,
                ..Cell::default()
            });
        } else {
            at = x;
        }
        let end = (x + float.w).min(1.0).max(x + 0.02);
        shares.push(end - at.max(x));
        cells.push(Cell {
            paras: float.paras,
            fill: float.fill,
            plain: !float.lined,
            ..Cell::default()
        });
        at = end;
    }
    mark(vec![row_of(cells, &shares, false, None)])
}

/// Whether a box is far enough down to be put there: the text starts at the top
/// anyway.
pub(crate) fn down_the_page(y: f32) -> bool {
    y > 20.0
}

/// The class of a picture on the right or in the middle.
pub(crate) fn align(block: &mut Block, float: &Float) {
    if float.w < 0.9 {
        match float.x + float.w / 2.0 {
            m if m > 0.62 => block.add_class("right"),
            m if m > 0.42 => block.add_class("center"),
            _ => {}
        }
    }
}

/// Put a picture of a page header or footer where it is on the paper, which is where the
/// text's left side and top are, in millimetres, with the text `width` wide.
pub(crate) fn pin(block: &mut Block, float: &Float, (left, top): (f32, f32), width: f32) {
    const MM_PER_PT: f32 = 25.4 / 72.0;
    block.add_class(&styles::at_class(
        left + float.x * width,
        top + float.y * MM_PER_PT,
        float.w * width,
    ));
}

/// Whether a block has anything to see in it.
pub(crate) fn shows(para: &Para) -> bool {
    !para.block.inline.trim().is_empty() || para.children.iter().any(shows)
}
