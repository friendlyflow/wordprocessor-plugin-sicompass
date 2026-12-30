//! The pages of a PDF as they look, for the page on `d`.
//!
//! The app takes a canvas's pictures as it opens, all at once, so not every page of
//! a long PDF can be one. The page it opens on and those round it are drawn
//! ([`PICTURE_BYTES`]). Any other shows its text where it stands.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hayro::hayro_syntax::Pdf;

use super::{Pages, Placed, Text, at_once, render};
use crate::fonts::{self, FontSet};
use crate::layout::{Item, Layout, Page, TEXT_COLOR};
use crate::page::{PICTURE_BYTES, PICTURE_SIDE, Pixels};
use crate::t;

/// How many pages to draw at least, and the longest side, in pixels, that they are
/// drawn with when that many do not fit sharper ([`PICTURE_SIDE`]).
const WANTED: usize = 12;
const SMALLER_SIDE: u32 = 1280;
/// The family of the text of a page that is not drawn.
const FAMILY: &str = "Liberation Sans";

/// A layout, the page to open on, and its pictures by their `src`.
pub(crate) type Shown = (Layout, usize, HashMap<PathBuf, Pixels>);

/// Every page of a PDF.
pub(crate) struct PdfPages {
    pages: Vec<PdfPage>,
}

pub(super) struct PdfPage {
    number: u32,
    /// What stands where.
    placed: Vec<Placed>,
    /// What it says, in reading order.
    text: String,
    /// The first paragraph that starts on it, counted through the document, and
    /// then its node path.
    paragraph: Option<usize>,
    first: Option<Vec<usize>>,
}

impl PdfPages {
    /// The pages, their first paragraphs from `texts`.
    pub(super) fn new(
        pages: &Pages,
        mut placed: HashMap<u32, Vec<Placed>>,
        texts: &[Text],
    ) -> PdfPages {
        let mut starts: HashMap<u32, usize> = HashMap::new();
        for (i, text) in texts.iter().enumerate() {
            starts.entry(text.page).or_insert(i);
        }
        let pages = pages
            .iter()
            .map(|(number, lines, _)| {
                let paragraph = starts.get(number).copied();
                let text = if lines.is_empty() {
                    // Only a picture of it, which its paragraph says.
                    paragraph.map_or_else(String::new, |i| texts[i].text.clone())
                } else {
                    let lines: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
                    lines.join(" ")
                };
                PdfPage {
                    number: *number,
                    placed: placed.remove(number).unwrap_or_default(),
                    text,
                    paragraph,
                    first: None,
                }
            })
            .collect();
        PdfPages { pages }
    }

    /// The same, knowing the node path of every paragraph.
    pub(crate) fn starting_with(mut self, paths: &[Vec<usize>]) -> PdfPages {
        for page in &mut self.pages {
            page.first = page.paragraph.and_then(|i| paths.get(i).cloned());
        }
        self
    }

    /// The pages of the PDF at `path`, open on the one that has the paragraph `at`.
    /// `None` when they cannot be drawn.
    pub(crate) fn show(&self, path: &Path, at: &[usize], fonts: &mut FontSet) -> Option<Shown> {
        let bytes = Arc::new(std::fs::read(path).ok()?);
        let pdf = catch_unwind(|| Pdf::new(bytes)).ok()?.ok()?;
        let on = self
            .pages
            .iter()
            .rposition(|p| p.first.as_deref().is_some_and(|f| f <= at))
            .unwrap_or(0);
        let sizes: Vec<(f32, f32)> = pdf
            .pages()
            .iter()
            .map(|p| p.render_dimensions())
            .map(|(w, h)| (w.max(1.0), h.max(1.0)))
            .collect();
        let (width, height) = *sizes.get(on)?;

        let sharp = self.near(on, &sizes, PICTURE_SIDE);
        let (near, side) = if sharp.len() < self.pages.len().min(WANTED) {
            (self.near(on, &sizes, SMALLER_SIDE), SMALLER_SIDE)
        } else {
            (sharp, PICTURE_SIDE)
        };
        let drawn: HashMap<u32, Option<Pixels>> = at_once(&near, |number| {
            catch_unwind(AssertUnwindSafe(|| render(&pdf, number, side as f32))).unwrap_or_default()
        })
        .into_iter()
        .collect();

        let mut before: Option<&Vec<usize>> = None;
        let mut pages = Vec::with_capacity(self.pages.len());
        for (page, &(w, h)) in self.pages.iter().zip(&sizes) {
            // A page of another size is made to fit, in the middle.
            let scale = (width / w).min(height / h);
            let (x, y) = ((width - w * scale) / 2.0, (height - h * scale) / 2.0);
            let picture = Item::Image {
                x,
                y,
                w: w * scale,
                h: h * scale,
                src: src(page.number),
                alt: t(
                    "wordprocessor-page-not-drawn",
                    &[("page", page.number.to_string())],
                ),
            };
            before = page.first.as_ref().or(before);
            let items = match drawn.get(&page.number) {
                Some(Some(_)) => vec![picture],
                // Nothing on it.
                Some(None) if page.placed.is_empty() => Vec::new(),
                None if page.placed.is_empty() => vec![picture],
                _ => page
                    .placed
                    .iter()
                    .map(|p| text_item(p, (x, y), scale, fonts))
                    .collect(),
            };
            pages.push(Page {
                items,
                first: before.cloned(),
                text: page.text.clone(),
            });
        }
        let pictures = drawn
            .into_iter()
            .filter_map(|(number, pixels)| Some((src(number), pixels?)))
            .collect();
        let layout = Layout {
            width,
            height,
            pages,
        };
        Some((layout, on, pictures))
    }

    /// The pages to draw, their longest side `side` pixels: the one at `on`, then
    /// those round it, as many as fit.
    fn near(&self, on: usize, sizes: &[(f32, f32)], side: u32) -> Vec<u32> {
        let mut left = PICTURE_BYTES;
        let mut out = Vec::new();
        let round = (0..self.pages.len()).flat_map(|by| {
            let back = (by > 0).then(|| on.checked_sub(by)).flatten();
            [Some(on + by), back]
        });
        for i in round.flatten() {
            let (Some(page), Some((w, h))) = (self.pages.get(i), sizes.get(i)) else {
                continue;
            };
            // Rounded up to whole pixels, as the drawing may be.
            let short = (side as f32 * w.min(*h) / w.max(*h)).ceil() as usize + 1;
            let bytes = (side as usize + 1) * short * 4;
            let Some(after) = left.checked_sub(bytes) else {
                break;
            };
            left = after;
            out.push(page.number);
        }
        out
    }
}

/// What names the picture of a page.
fn src(number: u32) -> PathBuf {
    PathBuf::from(format!("page {number}"))
}

/// A piece of text where it stands, no wider than it was in its own font.
fn text_item(placed: &Placed, at: (f32, f32), scale: f32, fonts: &mut FontSet) -> Item {
    let face = fonts.face(FAMILY, false, false);
    let width = fonts::width(&face, &placed.text, placed.size);
    let fit = if width > placed.width && placed.width > 0.0 {
        placed.width / width
    } else {
        1.0
    };
    Item::Text {
        x: at.0 + placed.x * scale,
        y: at.1 + placed.y * scale,
        size: placed.size * scale * fit,
        family: FAMILY.to_owned(),
        bold: false,
        italic: false,
        underline: false,
        color: TEXT_COLOR,
        text: placed.text.clone(),
    }
}
