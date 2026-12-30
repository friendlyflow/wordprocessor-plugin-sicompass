//! How a document sets its text, from what its paragraphs measure: the font and size
//! most of it is in, how each paragraph style looks, and which plain paragraphs are
//! made to look like headings or small print.
//!
//! A reader says of each paragraph what its text looks like ([`Measured`]) without
//! judging it. [`settle`] looks at them all together, when the size most of the text
//! has is known.

use std::collections::HashMap;

use super::{Imported, Para};
use crate::doc;
use crate::fonts::{self, Kind};
use crate::styles::{self, BLOCK_STYLES, Look, NORMAL};

/// What a paragraph's text looks like.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Measured {
    /// The size and the font of most of its letters.
    pub size: Option<f32>,
    pub font: Option<String>,
    pub letters: usize,
    /// Most of them are bold.
    pub bold: bool,
    /// How its style sets it, when it is a style the word processor has too.
    pub style: Option<Look>,
    /// Points above and below it.
    pub before: Option<f32>,
    pub after: Option<f32>,
    /// From one line to the next, as a share of the size.
    pub line: Option<f32>,
}

/// The value with the most letters behind it.
struct Vote<T>(HashMap<String, (usize, T)>);

impl<T: Clone + std::fmt::Debug> Vote<T> {
    fn new() -> Self {
        Vote(HashMap::new())
    }

    fn add(&mut self, value: Option<T>, weight: usize) {
        if let Some(value) = value {
            let slot = self
                .0
                .entry(format!("{value:?}"))
                .or_insert_with(|| (0, value));
            slot.0 += weight;
        }
    }

    /// Whether `value` has at least `share` of the letters.
    fn holds(&self, value: &T, share: f32) -> bool {
        let all: usize = self.0.values().map(|v| v.0).sum();
        let its = self.0.get(&format!("{value:?}")).map_or(0, |v| v.0);
        its > 0 && its as f32 >= all as f32 * share
    }

    fn most(&self) -> Option<T> {
        self.0
            .iter()
            .max_by(|a, b| (a.1.0, a.0).cmp(&(b.1.0, b.0)))
            .map(|(_, (_, value))| value.clone())
    }
}

/// To half a point, which is as fine as word processors set.
fn half(n: f32) -> f32 {
    (n * 2.0).round() / 2.0
}

fn each<'a>(paras: &'a [Para], cell: bool, f: &mut dyn FnMut(&'a Para, bool)) {
    for para in paras {
        f(para, cell);
        each(&para.children, cell || para.block.is_row(), f);
    }
}

fn each_mut(paras: &mut [Para], cell: bool, f: &mut dyn FnMut(&mut Para, bool)) {
    for para in paras {
        f(para, cell);
        let cell = cell || para.block.is_row();
        each_mut(&mut para.children, cell, f);
    }
}

/// The document's settings from its paragraphs, and their styles from its settings.
pub(crate) fn settle(imported: &mut Imported) {
    page_numbers(imported);
    // The font and size of the running text.
    let (mut font, mut size) = (Vote::new(), Vote::new());
    each(&imported.paras, false, &mut |p, _| {
        if let Some(m) = &p.measured
            && *p.block.style() == NORMAL
            && !p.block.is_running()
        {
            font.add(m.font.clone(), m.letters);
            size.add(m.size.map(half), m.letters);
        }
    });
    // What the document says its text is in, where a fair part of it is.
    let said = &imported.settings;
    let font = font.most().filter(|_| !font.holds(&said.font, 0.4));
    let size = size
        .most()
        .filter(|_| !size.holds(&half(said.font_size_pt), 0.1));
    if let Some(font) = font.filter(|f| !f.is_empty()) {
        imported.settings.set(doc::KEY_FONT, &font);
    }
    if let Some(size) = size {
        imported
            .settings
            .set(doc::KEY_FONT_SIZE, &format!("{size}pt"));
    }
    let base = imported.settings.font_size_pt;

    // The sizes the document's own headings have, for what only looks like one.
    let mut sizes: HashMap<&str, Vote<f32>> = HashMap::new();
    each(&imported.paras, false, &mut |p, _| {
        if let Some(m) = &p.measured
            && p.block.style().heading
            && m.letters > 0
        {
            sizes
                .entry(p.block.style().id)
                .or_insert_with(Vote::new)
                .add(m.size.map(half), 1);
        }
    });
    let headings: Vec<(&styles::BlockStyle, f32)> = BLOCK_STYLES
        .iter()
        .filter(|s| s.heading)
        .map(|s| {
            let own = sizes.get(s.id).and_then(Vote::most);
            (s, own.unwrap_or(base * s.size))
        })
        .collect();
    each_mut(&mut imported.paras, false, &mut |p, cell| {
        restyle(p, cell, base, &headings);
    });

    // How each style looks.
    let mut looks: HashMap<&str, [Vote<f32>; 3]> = HashMap::new();
    let mut set: HashMap<&str, Vote<Look>> = HashMap::new();
    let mut line = Vote::new();
    each(&imported.paras, false, &mut |p, cell| {
        let Some(m) = p.measured.as_ref().filter(|m| m.letters > 0) else {
            return;
        };
        let style = p.block.style();
        // What has the style, before what only looks like it.
        let sure = if m.style.is_some() { 1000 } else { 1 };
        let id = if p.list.is_some() && *style == NORMAL {
            styles::LIST_LOOK
        } else {
            style.id
        };
        if !cell || style.heading {
            let [size, before, after] = looks
                .entry(id)
                .or_insert_with(|| [Vote::new(), Vote::new(), Vote::new()]);
            size.add(m.size.map(half), m.letters * sure);
            before.add(m.before.map(half), sure);
            after.add(m.after.map(half), sure);
            if *style == NORMAL {
                line.add(m.line.map(|l| (l * 20.0).round() / 20.0), m.letters);
            }
        }
        let own = m.style.unwrap_or(Look {
            bold: style.heading.then_some(m.bold),
            ..Look::default()
        });
        set.entry(id).or_insert_with(Vote::new).add(
            Some(Look {
                size_pt: None,
                before_pt: None,
                after_pt: None,
                ..own
            }),
            m.letters * sure,
        );
    });
    if let Some(line) = line.most() {
        let line = line.clamp(1.0, 3.0);
        imported
            .settings
            .set(doc::KEY_LINE_HEIGHT, &format!("{line:.2}"));
    }
    for id in BLOCK_STYLES.iter().map(|s| s.id).chain([styles::LIST_LOOK]) {
        let Some([size, before, after]) = looks.get(id) else {
            continue;
        };
        let mut look = set.get(id).and_then(Vote::most).unwrap_or_default();
        if id != NORMAL.id && id != styles::LIST_LOOK {
            look.size_pt = size.most();
        } else {
            look = Look::default();
        }
        look.before_pt = before.most().filter(|b| *b > 0.0 || id != NORMAL.id);
        look.after_pt = after.most();
        // Nothing to say of black, and nothing good of white on paper.
        look.color = look.color.filter(|c| {
            styles::contrast(*c, 0x000000FF) > 1.35 && styles::contrast(*c, 0xFFFFFFFF) > 1.5
        });
        let value = look.to_value();
        if !value.is_empty() {
            imported.settings.set_other(id, value);
        }
    }
}

/// A page header or footer with nothing but the page's number is a setting, not a
/// row of the list.
fn page_numbers(imported: &mut Imported) {
    for (class, side) in [
        (styles::PAGE_HEADER, "top"),
        (styles::PAGE_FOOTER, "bottom"),
    ] {
        let of = |p: &Para, first: bool| {
            p.block.has_class(class) && p.block.has_class(styles::FIRST) == first
        };
        let Some(every) = imported.paras.iter().find(|p| of(p, false)) else {
            continue;
        };
        let [only] = every.children.as_slice() else {
            continue;
        };
        if only.block.plain().trim() != styles::PAGE_FIELD {
            continue;
        }
        let first = imported.paras.iter().find(|p| of(p, true));
        if first.is_some_and(|p| !p.children.is_empty()) {
            continue;
        }
        let across = match styles::align_of(&only.block.classes) {
            styles::Align::Left => "left",
            styles::Align::Center => "center",
            styles::Align::Right => "right",
        };
        let but = if first.is_some() { " not-first" } else { "" };
        imported
            .settings
            .set_other(doc::KEY_PAGE_NUMBER, format!("{side} {across}{but}"));
        imported.paras.retain(|p| !p.block.has_class(class));
    }
}

/// Give a paragraph the style it looks like.
fn restyle(para: &mut Para, cell: bool, base: f32, headings: &[(&styles::BlockStyle, f32)]) {
    let Some(m) = &mut para.measured else {
        return;
    };
    let Some(size) = m.size else {
        return;
    };
    let share = size / base;
    let style = para.block.style();
    // A heading's style, set smaller by hand: another heading, or text when it is as
    // small as that and too long for one.
    if let Some((_, usual)) = headings.iter().find(|(s, _)| *s == style)
        && size < usual * 0.8
        && (share >= 1.15 || m.letters > 100)
    {
        para.block.set_style(&NORMAL);
        m.style = None;
    }
    if *para.block.style() != NORMAL || para.block.is_picture() || para.block.is_container() {
        return;
    }
    if share <= 0.9 {
        para.block.add_class("small");
    } else if share >= 1.15
        && (1..=120).contains(&m.letters)
        && !cell
        && para.list.is_none()
        && !para.block.plain().trim_end().ends_with('.')
    {
        let title = headings.iter().find(|(s, _)| s.id == "title");
        let nearest = headings
            .iter()
            .filter(|(s, _)| s.id != "title")
            .min_by(|a, b| (a.1 - size).abs().total_cmp(&(b.1 - size).abs()));
        let like = match title {
            Some(t) if share >= 1.9 => Some(t),
            _ => nearest,
        };
        if let Some((style, _)) = like {
            para.block.set_style(style);
        }
    }
}

/// The height of a line of `family` with nothing added, as a share of its size: what
/// a line spacing of one is.
pub(crate) fn natural_line(family: Option<&str>) -> f32 {
    match family.map(fonts::kind_of) {
        Some(Kind::Mono) => 1.13,
        _ => 1.17,
    }
}
