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
fn letters(mut n: usize) -> String {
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

fn roman(mut n: usize) -> String {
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

fn css_color(rgba: u32) -> String {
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
