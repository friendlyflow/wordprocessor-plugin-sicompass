//! Every look a document can have, in one place: the paragraph styles, the
//! alignments, the inline colours and the picture sizes.
//!
//! Each entry says how the list shows it (CSS, sent as the `<style>` row at the top
//! of a document) and how the page lays it out ([`crate::layout`]). Adding a style
//! is adding an entry: the commands, the list and the page all read this table, and
//! the tests check every entry has its strings.

/// A paragraph style: a block's tag and class, and how it is laid out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockStyle {
    /// The command that gives a paragraph this style, and the stem of its strings:
    /// `wordprocessor-cmd-<id>` names the command, `wordprocessor-style-<id>` is
    /// what is said.
    pub id: &'static str,
    pub tag: &'static str,
    pub class: Option<&'static str>,
    /// Its size, as a share of the document's font size.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    /// Room above and below, in ems of its own size.
    pub before: f32,
    pub after: f32,
    /// How far it is indented on both sides, in ems of the document's font size.
    pub indent: f32,
    /// Set in the header's heading font rather than the body font.
    pub heading: bool,
}

pub const NORMAL: BlockStyle = BlockStyle {
    id: "normal",
    tag: "p",
    class: None,
    size: 1.0,
    bold: false,
    italic: false,
    before: 0.0,
    after: 0.6,
    indent: 0.0,
    heading: false,
};

/// Every paragraph style, [`NORMAL`] first.
pub const BLOCK_STYLES: &[BlockStyle] = &[
    NORMAL,
    BlockStyle {
        id: "title",
        tag: "p",
        class: Some("title"),
        size: 2.2,
        bold: true,
        before: 0.2,
        after: 0.5,
        heading: true,
        ..NORMAL
    },
    BlockStyle {
        id: "heading1",
        tag: "h1",
        class: None,
        size: 1.7,
        bold: true,
        before: 0.7,
        after: 0.3,
        heading: true,
        ..NORMAL
    },
    BlockStyle {
        id: "heading2",
        tag: "h2",
        class: None,
        size: 1.35,
        bold: true,
        before: 0.6,
        after: 0.3,
        heading: true,
        ..NORMAL
    },
    BlockStyle {
        id: "heading3",
        tag: "h3",
        class: None,
        size: 1.15,
        bold: true,
        before: 0.5,
        after: 0.25,
        heading: true,
        ..NORMAL
    },
    BlockStyle {
        id: "small",
        tag: "p",
        class: Some("small"),
        size: 0.85,
        ..NORMAL
    },
    BlockStyle {
        id: "quote",
        tag: "p",
        class: Some("quote"),
        italic: true,
        indent: 2.0,
        ..NORMAL
    },
];

/// The style of a block with `tag` and `classes`: the first entry whose tag and
/// class it has, [`NORMAL`] for anything else.
pub fn block_style(tag: &str, classes: &[String]) -> &'static BlockStyle {
    BLOCK_STYLES
        .iter()
        .find(|s| {
            s.tag == tag
                && match s.class {
                    Some(class) => classes.iter().any(|c| c == class),
                    None => !BLOCK_STYLES
                        .iter()
                        .filter_map(|o| o.class)
                        .any(|class| classes.iter().any(|c| c == class)),
                }
        })
        .unwrap_or(&NORMAL)
}

/// Where a paragraph's lines go across the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Each alignment's class (none for left, the default) and command.
pub const ALIGNMENTS: &[(Align, Option<&str>, &str)] = &[
    (Align::Left, None, "align-left"),
    (Align::Center, Some("center"), "align-center"),
    (Align::Right, Some("right"), "align-right"),
];

pub fn align_of(classes: &[String]) -> Align {
    ALIGNMENTS
        .iter()
        .find(|(_, class, _)| class.is_some_and(|c| classes.iter().any(|x| x == c)))
        .map_or(Align::Left, |(align, _, _)| *align)
}

/// A class a `<span>` can have, and what it does: a colour for the text, or one
/// behind it. `id` is its field action and the stem of its label
/// (`wordprocessor-action-<id>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpanClass {
    pub id: &'static str,
    /// On paper: the page, the PDF and the HTML.
    pub color: Option<u32>,
    pub background: Option<u32>,
    /// The colour in the list when the app is dark. The app draws a colour that
    /// does not stand out from its background (WCAG 4.5) in its own text colour,
    /// and the paper colours are too dark for that on a dark list.
    pub on_dark: Option<u32>,
}

pub const SPAN_CLASSES: &[SpanClass] = &[
    SpanClass {
        id: "highlight",
        color: None,
        background: Some(0xFFF176FF),
        on_dark: None,
    },
    SpanClass {
        id: "red",
        color: Some(0xC62828FF),
        background: None,
        on_dark: Some(0xEF5350FF),
    },
    SpanClass {
        id: "blue",
        color: Some(0x1565C0FF),
        background: None,
        on_dark: Some(0x64B5F6FF),
    },
    SpanClass {
        id: "green",
        color: Some(0x1B5E20FF),
        background: None,
        on_dark: Some(0x66BB6AFF),
    },
];

pub fn span_class(class: &str) -> Option<&'static SpanClass> {
    SPAN_CLASSES.iter().find(|s| s.id == class)
}

/// Whether a span class is a text colour, of which a character has one.
pub fn is_color(class: &str) -> bool {
    span_class(class).is_some_and(|s| s.color.is_some())
}

/// The colour of a link on the page.
pub const LINK_COLOR: u32 = 0x1565C0FF;

/// A picture's width as a share of the text's, by its class. `id` is its command
/// (`picture-<id>`).
pub const PICTURE_SIZES: &[(&str, f32)] = &[
    ("small", 0.25),
    ("medium", 0.5),
    ("large", 0.75),
    ("full", 1.0),
];

/// A picture's size class when it has none.
pub const DEFAULT_PICTURE_SIZE: &str = "medium";

pub fn picture_width(classes: &[String]) -> f32 {
    if let Some(percent) = number_of(classes, WIDTH) {
        return (percent as f32 / 100.0).clamp(0.01, 1.0);
    }
    PICTURE_SIZES
        .iter()
        .find(|(id, _)| classes.iter().any(|c| c == id))
        .or_else(|| {
            PICTURE_SIZES
                .iter()
                .find(|(id, _)| *id == DEFAULT_PICTURE_SIZE)
        })
        .map_or(0.5, |(_, share)| *share)
}

/// The class of a paragraph that starts a new page.
pub const PAGE_BREAK: &str = "pagebreak";

/// A table row: a `div` whose children are its cells. Rows one after another are a
/// table. Its `cols-30-70` class is the columns' widths, in hundredths of the text's.
pub const ROW: &str = "row";
/// What holds the blocks of a cell with more than one. A cell of one paragraph is
/// that paragraph.
pub const CELL: &str = "cell";
/// A row with no lines round its cells, and a cell with none round itself.
pub const PLAIN: &str = "plain";
/// A cell that goes on from the one above it.
pub const MERGED: &str = "merged";
/// What is at the top and at the bottom of every page, and [`FIRST`] of the first
/// page only.
pub const PAGE_HEADER: &str = "page-header";
pub const PAGE_FOOTER: &str = "page-footer";
pub const FIRST: &str = "first";
/// In a page header or footer: the page's number, and how many there are.
pub const PAGE_FIELD: &str = "{page}";
pub const PAGES_FIELD: &str = "{pages}";
/// A picture behind the whole page.
pub const BACKGROUND: &str = "background";
/// Classes with a value after them.
const COLS: &str = "cols-";
pub const SPAN: &str = "span-";
pub const FILL: &str = "fill-";
pub const START: &str = "start-";
/// A picture's exact width in hundredths of the text's, over its size class.
pub const WIDTH: &str = "w-";
/// A paragraph that starts no higher than this many millimetres down the page.
pub const TOP: &str = "top-";

/// A picture in a page header or footer that stands on the page itself and takes no
/// room: `at-120-10-45` is 120 mm from the left, 10 mm down, and 45 mm wide.
const AT: &str = "at-";

/// The class of a picture that stands there, in millimetres.
pub fn at_class(x: f32, y: f32, w: f32) -> String {
    let mm = |v: f32| v.round().max(0.0) as usize;
    format!("{AT}{}-{}-{}", mm(x), mm(y), mm(w).max(1))
}

/// Where such a picture is, and its width, in millimetres.
pub fn at(classes: &[String]) -> Option<(f32, f32, f32)> {
    let mut mm = value_of(classes, AT)?
        .split('-')
        .map_while(|n| n.parse::<u16>().ok().map(f32::from));
    Some((mm.next()?, mm.next()?, mm.next()?))
}

/// The value of the first class that starts with `prefix`.
pub fn value_of<'a>(classes: &'a [String], prefix: &str) -> Option<&'a str> {
    classes.iter().find_map(|c| c.strip_prefix(prefix))
}

fn number_of(classes: &[String], prefix: &str) -> Option<usize> {
    value_of(classes, prefix)?.parse().ok()
}

pub fn has(classes: &[String], class: &str) -> bool {
    classes.iter().any(|c| c == class)
}

/// How many columns a cell is wide.
pub fn span(classes: &[String]) -> usize {
    number_of(classes, SPAN).unwrap_or(1).clamp(1, 64)
}

/// The number the first item of a list has, from the class of its owner.
pub fn start(classes: &[String]) -> usize {
    number_of(classes, START).unwrap_or(1).clamp(1, 1_000_000)
}

/// Where a paragraph starts at the highest, in millimetres down the page.
pub fn top_mm(classes: &[String]) -> Option<f32> {
    number_of(classes, TOP).map(|mm| mm as f32)
}

/// The colour behind a cell.
pub fn fill(classes: &[String]) -> Option<u32> {
    value_of(classes, FILL).and_then(hex_color)
}

/// `rrggbb` as a colour.
pub fn hex_color(hex: &str) -> Option<u32> {
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(|c| (c << 8) | 0xFF)
}

/// The class of columns this wide, as shares of the text.
pub fn columns_class(shares: &[f32]) -> String {
    let widths: Vec<String> = shares
        .iter()
        .map(|s| ((s * 100.0).round().max(1.0) as usize).to_string())
        .collect();
    format!("{COLS}{}", widths.join("-"))
}

/// A row's columns as shares of the text, `count` of them: what its class says, the
/// ones it does not say as wide as the rest on average, all of it no wider than the
/// text.
pub fn columns(classes: &[String], count: usize) -> Vec<f32> {
    let mut shares: Vec<f32> = value_of(classes, COLS)
        .map(|v| {
            v.split('-')
                .filter_map(|n| n.parse::<u16>().ok())
                .map(|n| f32::from(n.max(1)) / 100.0)
                .collect()
        })
        .unwrap_or_default();
    let count = count.max(1);
    if shares.is_empty() {
        return vec![1.0 / count as f32; count];
    }
    let average = shares.iter().sum::<f32>() / shares.len() as f32;
    while shares.len() < count {
        shares.push(average);
    }
    let total: f32 = shares.iter().sum();
    if total > 1.0 {
        for share in &mut shares {
            *share /= total;
        }
    }
    shares
}

/// WCAG contrast of two colours, as the app reckons it.
pub fn contrast(a: u32, b: u32) -> f32 {
    let lum = |c: u32| {
        let ch = |v: u32| {
            let v = (v & 0xFF) as f32 / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c >> 24) + 0.7152 * ch(c >> 16) + 0.0722 * ch(c >> 8)
    };
    let (la, lb) = (lum(a), lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The least contrast text may have with what is behind it.
pub const READABLE: f32 = 4.5;
const BLACK: u32 = 0x000000FF;
const WHITE: u32 = 0xFFFFFFFF;

/// Black or white, whichever reads best on `back`.
pub fn ink_on(back: u32) -> u32 {
    if contrast(BLACK, back) >= contrast(WHITE, back) {
        BLACK
    } else {
        WHITE
    }
}

/// `color`, moved toward black or white until it reads on `back`.
pub fn readable(color: u32, back: u32) -> u32 {
    let to = ink_on(back);
    let mix = |t: f32| {
        let ch = |shift: u32| {
            let (a, b) = ((color >> shift) & 0xFF, (to >> shift) & 0xFF);
            (((a as f32) * (1.0 - t) + (b as f32) * t).round() as u32) << shift
        };
        ch(24) | ch(16) | ch(8) | 0xFF
    };
    (0..=10)
        .map(|i| mix(i as f32 / 10.0))
        .find(|c| contrast(*c, back) >= READABLE)
        .unwrap_or(to)
}

/// The setting that says how list items look, beside the ones named after a
/// paragraph style's id.
pub const LIST_LOOK: &str = "list";

/// How one document sets a paragraph style, over what [`BLOCK_STYLES`] says: the
/// header's `heading1: 14pt bold #1c6c73 before 18pt after 12pt`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Look {
    pub size_pt: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub color: Option<u32>,
    pub before_pt: Option<f32>,
    pub after_pt: Option<f32>,
}

impl Look {
    /// What `text` says, a word it does not know left out.
    pub fn parse(text: &str) -> Look {
        let points = |word: &str| {
            let n: f32 = word.strip_suffix("pt").unwrap_or(word).parse().ok()?;
            (0.0..=200.0).contains(&n).then_some(n)
        };
        let mut look = Look::default();
        let lower = text.to_lowercase();
        let mut words = lower
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|w| !w.is_empty());
        while let Some(word) = words.next() {
            match word {
                "bold" => look.bold = Some(true),
                "regular" => look.bold = Some(false),
                "italic" => look.italic = Some(true),
                "upright" => look.italic = Some(false),
                "before" => look.before_pt = words.next().and_then(points),
                "after" => look.after_pt = words.next().and_then(points),
                _ => match word.strip_prefix('#') {
                    Some(hex) => look.color = hex_color(hex).or(look.color),
                    None => {
                        look.size_pt = points(word).filter(|n| *n >= 1.0).or(look.size_pt);
                    }
                },
            }
        }
        look
    }

    /// The setting's value that reads as this.
    pub fn to_value(self) -> String {
        let mut words = Vec::new();
        if let Some(size) = self.size_pt {
            words.push(format!("{size}pt"));
        }
        if let Some(bold) = self.bold {
            words.push(if bold { "bold" } else { "regular" }.to_owned());
        }
        if let Some(italic) = self.italic {
            words.push(if italic { "italic" } else { "upright" }.to_owned());
        }
        if let Some(color) = self.color {
            words.push(css_color(color));
        }
        if let Some(before) = self.before_pt {
            words.push(format!("before {before}pt"));
        }
        if let Some(after) = self.after_pt {
            words.push(format!("after {after}pt"));
        }
        words.join(" ")
    }
}

/// A paragraph style as one document has it, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Resolved {
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: Option<u32>,
    pub before: f32,
    pub after: f32,
    pub indent: f32,
}

impl BlockStyle {
    /// The style with `look` over it, in a document whose text is `base` points.
    pub fn with(&self, look: Look, base: f32) -> Resolved {
        let size = look.size_pt.unwrap_or(base * self.size);
        Resolved {
            size,
            bold: look.bold.unwrap_or(self.bold),
            italic: look.italic.unwrap_or(self.italic),
            color: look.color,
            before: look.before_pt.unwrap_or(self.before * size),
            after: look.after_pt.unwrap_or(self.after * size),
            indent: self.indent * base,
        }
    }
}

/// A list's marker, from the class of the paragraph the items belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Bullets,
    Numbers,
}

pub const BULLETS: &str = "bullets";
pub const NUMBERS: &str = "numbers";

pub fn list_kind(classes: &[String]) -> ListKind {
    if classes.iter().any(|c| c == NUMBERS) {
        ListKind::Numbers
    } else {
        ListKind::Bullets
    }
}

/// The marker before item `n` (counted from 0) of a list `depth` deep (0 for a
/// paragraph's own items).
pub fn marker(kind: ListKind, depth: usize, n: usize) -> String {
    match kind {
        ListKind::Bullets => ["•", "◦", "▪"][depth % 3].to_owned(),
        ListKind::Numbers => match depth % 3 {
            0 => format!("{}.", n + 1),
            1 => format!("{}.", letters(n)),
            _ => format!("{}.", roman(n + 1)),
        },
    }
}

/// a, b, … z, aa, ab, …
pub fn letters(mut n: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'a' + (n % 26) as u8);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

pub fn roman(mut n: usize) -> String {
    const NUMERALS: [(usize, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for (value, numeral) in NUMERALS {
        while n >= value {
            out.push_str(numeral);
            n -= value;
        }
    }
    out
}

pub fn css_color(rgba: u32) -> String {
    format!("#{:06x}", rgba >> 8)
}

/// The style sheet the list is shown with: every entry above, as CSS, so the list
/// looks like the page as far as the list can.
pub fn style_sheet() -> String {
    let mut css = String::new();
    for style in BLOCK_STYLES {
        let selector = match style.class {
            Some(class) => format!("{}.{class}", style.tag),
            None if style.tag == "p" => continue,
            None => style.tag.to_owned(),
        };
        css.push_str(&format!(
            "{selector} {{ font-size: {}em; font-weight: {} }} ",
            style.size,
            if style.bold { "bold" } else { "normal" }
        ));
    }
    css.push_str(".quote { padding: 0 2em } ");
    for (_, class, _) in ALIGNMENTS {
        if let Some(class) = class {
            css.push_str(&format!(".{class} {{ text-align: {class} }} "));
        }
    }
    for span in SPAN_CLASSES {
        let mut rules = String::new();
        if let Some(color) = span.color {
            rules.push_str(&format!("color: {}; ", css_color(color)));
        }
        if let Some(back) = span.background {
            rules.push_str(&format!(
                "background: {}; color: #000000; ",
                css_color(back)
            ));
        }
        css.push_str(&format!("span.{} {{ {rules}}} ", span.id));
    }
    // On a highlight the text is dark whatever the scheme, so only text with no
    // highlight takes the light shades.
    let mut dark = String::new();
    for span in SPAN_CLASSES {
        if let Some(color) = span.on_dark {
            dark.push_str(&format!(
                "span.{} {{ color: {} }} span.{}.highlight {{ color: {} }} ",
                span.id,
                css_color(color),
                span.id,
                css_color(span.color.unwrap_or(color)),
            ));
        }
    }
    css.push_str(&format!(
        "@media (prefers-color-scheme: dark) {{ {}}} ",
        dark
    ));
    css.push_str(".picture { display: flex } ");
    for (id, share) in PICTURE_SIZES {
        css.push_str(&format!(
            ".picture.{id} img {{ width: {}% }} ",
            (share * 100.0).round()
        ));
    }
    css.trim_end().to_owned()
}

/// What a level needs over [`style_sheet`]: how this document sets its styles, the
/// lines and columns of its tables, and the classes with a value that `rows` have.
/// `looks` is each style that the header sets, with its size as a share of the
/// text's.
pub fn level_sheet(looks: &[(&BlockStyle, Look, f32)], rows: &[String]) -> String {
    let mut css = String::new();
    let mut dark = String::new();
    for (style, look, share) in looks {
        let selector = match style.class {
            Some(class) => format!("{}.{class}", style.tag),
            None if style.tag == "p" => continue,
            None => style.tag.to_owned(),
        };
        let mut rules = String::new();
        if look.size_pt.is_some() {
            rules.push_str(&format!("font-size: {share:.2}em; "));
        }
        if let Some(bold) = look.bold {
            let weight = if bold { "bold" } else { "normal" };
            rules.push_str(&format!("font-weight: {weight}; "));
        }
        if let Some(color) = look.color {
            rules.push_str(&format!("color: {}; ", css_color(readable(color, WHITE))));
            dark.push_str(&format!(
                "{selector} {{ color: {} }} ",
                css_color(readable(color, BLACK))
            ));
        }
        if !rules.is_empty() {
            css.push_str(&format!("{selector} {{ {rules}}} "));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for row in rows {
        for tag in row.split("class=\"").skip(1) {
            let classes = tag.split('"').next().unwrap_or_default();
            seen.extend(classes.split_whitespace());
        }
    }
    if seen.contains(ROW) {
        css.push_str(
            ".row { display: grid } .cell { border: 1px solid #808080; border-radius: 0; \
             padding: 0.1em 0.6ch } .plain, .plain .cell { border: 0px solid } ",
        );
    }
    for class in seen {
        let one = [class.to_owned()];
        if let Some(widths) = class.strip_prefix(COLS) {
            let tracks: Vec<String> = widths.split('-').map(|w| format!("{w}fr")).collect();
            css.push_str(&format!(
                ".{class} {{ grid-template-columns: {} }} ",
                tracks.join(" ")
            ));
        } else if class.starts_with(SPAN) {
            css.push_str(&format!(".{class} {{ grid-column: span {} }} ", span(&one)));
        } else if let Some(back) = fill(&one) {
            css.push_str(&format!(
                ".{class} {{ background: {}; color: {} }} ",
                css_color(back),
                css_color(ink_on(back))
            ));
        } else if class.starts_with(WIDTH) {
            css.push_str(&format!(
                ".picture.{class} img {{ width: {}% }} ",
                (picture_width(&one) * 100.0).round()
            ));
        }
    }
    // A picture of the whole page would fill the list for a screen or more.
    if rows.iter().any(|r| r.contains(BACKGROUND)) {
        css.push_str(&format!(".picture.{BACKGROUND} img {{ width: 25% }} "));
    }
    if !dark.is_empty() {
        css.push_str(&format!("@media (prefers-color-scheme: dark) {{ {dark}}} "));
    }
    css.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast of two colours, as the app reckons it.
    fn contrast(a: u32, b: u32) -> f64 {
        let lum = |c: u32| {
            let ch = |v: u32| {
                let v = f64::from(v & 0xFF) / 255.0;
                if v <= 0.03928 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(c >> 24) + 0.7152 * ch(c >> 16) + 0.0722 * ch(c >> 8)
        };
        let (la, lb) = (lum(a), lum(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// The app draws a colour that would not stand out (under 4.5) in its own
    /// text colour, so every colour must stand out where it is shown: on paper
    /// and on the light list, on the highlight, and its light shade on the dark
    /// list.
    #[test]
    fn every_colour_can_be_read_where_it_is_shown() {
        const WHITE: u32 = 0xFFFFFFFF;
        const BLACK: u32 = 0x000000FF;
        let highlight = span_class("highlight").and_then(|s| s.background).unwrap();
        for span in SPAN_CLASSES {
            if let Some(color) = span.color {
                assert!(contrast(color, WHITE) >= 4.5, "{} on white", span.id);
                assert!(contrast(color, highlight) >= 4.5, "{} highlighted", span.id);
            }
            if let Some(light) = span.on_dark {
                assert!(
                    contrast(light, BLACK) >= 4.5,
                    "{} on the dark list",
                    span.id
                );
            }
        }
        assert!(contrast(BLACK, highlight) >= 4.5);
        assert!(style_sheet().contains("@media (prefers-color-scheme: dark)"));
    }

    fn classes(list: &[&str]) -> Vec<String> {
        list.iter().map(|c| (*c).to_owned()).collect()
    }

    #[test]
    fn a_block_finds_its_style_by_tag_and_class() {
        assert_eq!(block_style("p", &[]).id, "normal");
        assert_eq!(block_style("p", &classes(&["title"])).id, "title");
        assert_eq!(block_style("p", &classes(&["center", "title"])).id, "title");
        assert_eq!(block_style("h2", &[]).id, "heading2");
        assert_eq!(block_style("p", &classes(&["center"])).id, "normal");
        assert_eq!(block_style("blink", &[]).id, "normal");
    }

    #[test]
    fn every_style_has_its_own_id() {
        let mut ids: Vec<&str> = BLOCK_STYLES.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), BLOCK_STYLES.len());
    }

    #[test]
    fn markers_count_in_numbers_letters_and_roman_numerals() {
        assert_eq!(marker(ListKind::Numbers, 0, 0), "1.");
        assert_eq!(marker(ListKind::Numbers, 0, 11), "12.");
        assert_eq!(marker(ListKind::Numbers, 1, 0), "a.");
        assert_eq!(marker(ListKind::Numbers, 1, 26), "aa.");
        assert_eq!(marker(ListKind::Numbers, 2, 3), "iv.");
        assert_eq!(marker(ListKind::Bullets, 0, 5), "•");
        assert_eq!(marker(ListKind::Bullets, 1, 0), "◦");
    }

    #[test]
    fn alignment_and_picture_size_come_from_classes() {
        assert_eq!(align_of(&classes(&["center"])), Align::Center);
        assert_eq!(align_of(&[]), Align::Left);
        assert_eq!(picture_width(&classes(&["picture", "small"])), 0.25);
        assert_eq!(picture_width(&classes(&["picture"])), 0.5);
        assert_eq!(list_kind(&classes(&["numbers"])), ListKind::Numbers);
        assert_eq!(list_kind(&[]), ListKind::Bullets);
    }

    #[test]
    fn the_style_sheet_names_every_class() {
        let css = style_sheet();
        for class in [
            "p.title",
            "h1",
            "p.small",
            ".center",
            ".right",
            "span.red",
            ".picture.full img",
        ] {
            assert!(css.contains(class), "{class} in {css}");
        }
        assert!(css.contains("span.highlight { background: #fff176"));
        assert!(!css.contains(';') || css.matches('{').count() == css.matches('}').count());
    }
}
