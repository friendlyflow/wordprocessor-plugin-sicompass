//! OpenOffice and LibreOffice documents (`.odt`, OpenDocument text):
//! `content.xml` with `styles.xml`.

use std::collections::HashMap;
use std::io::{Read, Seek};

use zip::ZipArchive;

use super::{
    Body, Cell, El, FRAMED, Float, Format, Imported, Kid, ListItem, Para, ParaBuilder, Pictures,
    TextProps, align, down_the_page, framed, hue_class, length_mm, looks, parse_xml, pin,
    read_text, set_page, shows, tabbed,
};
use crate::doc::{self, Block};
use crate::styles;

const PT_PER_MM: f32 = 72.0 / 25.4;

pub(super) fn read<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    pictures: &mut Pictures,
) -> Result<Imported, String> {
    let content = read_text(zip, "content.xml").ok_or("no content.xml in it")?;
    let content = parse_xml(&content).map_err(|e| format!("content.xml: {e}"))?;
    let styles_xml = match read_text(zip, "styles.xml") {
        Some(text) => Some(parse_xml(&text).map_err(|e| format!("styles.xml: {e}"))?),
        None => None,
    };

    let mut styles = Styles::default();
    if let Some(s) = &styles_xml {
        styles.read_fonts(s);
        if let Some(named) = s.child("office:styles") {
            styles.read(named, false);
        }
        if let Some(auto) = s.child("office:automatic-styles") {
            styles.read(auto, true);
        }
    }
    styles.read_fonts(&content);
    if let Some(auto) = content.child("office:automatic-styles") {
        styles.read(auto, true);
    }

    let mut settings = doc::Settings::default();
    let mut text_width_mm = None;
    let text = content
        .at(&["office:body", "office:text"])
        .ok_or("content.xml: no text")?;
    let masters = styles_xml.as_ref().map(|s| Masters::find(s, text, &styles));
    let mut page = Paper::default();
    let layout = styles_xml.as_ref().zip(masters.as_ref());
    if let Some((layout, extra)) = layout.and_then(|(s, m)| page_layout(s, m.every)) {
        let get = |name: &str| layout.attr(name).and_then(length_mm);
        let (mut w, mut h) = (
            get("fo:page-width").unwrap_or(210.0),
            get("fo:page-height").unwrap_or(297.0),
        );
        if layout.attr("style:print-orientation") == Some("landscape") && w < h {
            std::mem::swap(&mut w, &mut h);
        }
        let left = get("fo:margin-left")
            .or_else(|| get("fo:margin"))
            .unwrap_or(20.0);
        let right = get("fo:margin-right")
            .or_else(|| get("fo:margin"))
            .unwrap_or(20.0);
        set_page(&mut settings, w, h, left);
        text_width_mm = Some(w - left - right).filter(|w| *w > 0.0);
        let side = |name: &str| get(name).or_else(|| get("fo:margin"));
        page = Paper {
            w,
            h,
            left,
            top: side("fo:margin-top").unwrap_or(20.0) + extra.0,
            head: extra.0,
            foot: side("fo:margin-bottom").unwrap_or(20.0) + extra.1,
        };
        // What is at the top and bottom of the page is inside its margins here, and
        // the text's margins are up to the text.
        for (key, margin) in [
            (
                doc::KEY_MARGIN_TOP,
                side("fo:margin-top").map(|m| m + extra.0),
            ),
            (
                doc::KEY_MARGIN_BOTTOM,
                side("fo:margin-bottom").map(|m| m + extra.1),
            ),
        ] {
            if let Some(margin) = margin.filter(|m| (m - left).abs() > 1.0) {
                settings.set_other(key, format!("{}mm", margin.round()));
            }
        }
    }
    let body = styles.body_props();
    if let Some(font) = body.font.as_deref().filter(|f| !f.is_empty()) {
        settings.set(doc::KEY_FONT, font);
    }
    if let Some(size) = body.size_pt {
        settings.set(doc::KEY_FONT_SIZE, &format!("{size}pt"));
    }
    if let Some(font) = styles.heading_font()
        && Some(&font) != body.font.as_ref()
    {
        settings.set(doc::KEY_HEADING_FONT, &font);
    }

    let mut reader = Reader {
        zip,
        pictures,
        styles,
        text_width_mm,
        page,
        out: Body::default(),
        page_break: false,
        running: false,
        grouped: false,
        counts: HashMap::new(),
        notes: Vec::new(),
        begun: false,
        base_size: body.size_pt.unwrap_or(12.0),
    };
    let mut paras = match &masters {
        Some(masters) => reader.running(masters)?,
        None => Vec::new(),
    };
    reader.begun = false;
    reader.blocks(text)?;
    reader.out.flush();
    for (n, note) in std::mem::take(&mut reader.notes).into_iter().enumerate() {
        let mut note = reader.apart(|r| r.blocks(&note))?;
        super::number_note(&mut note, n + 1);
        reader.out.paras.extend(note);
    }
    paras.append(&mut reader.out.paras);
    Ok(Imported { settings, paras })
}

/// The paper and where the text on it starts, in millimetres.
#[derive(Debug, Clone, Copy)]
struct Paper {
    w: f32,
    h: f32,
    left: f32,
    top: f32,
    /// How far above the text the header starts, and how far above the paper's bottom
    /// the footer does.
    head: f32,
    foot: f32,
}

impl Default for Paper {
    fn default() -> Self {
        Paper {
            w: 210.0,
            h: 297.0,
            left: 20.0,
            top: 20.0,
            head: 0.0,
            foot: 20.0,
        }
    }
}

/// The master pages the document is on: the one its first page has, when that is
/// followed by another, and the one the rest have.
struct Masters<'a> {
    first: Option<&'a El>,
    every: Option<&'a El>,
}

impl<'a> Masters<'a> {
    fn find(styles_xml: &'a El, text: &El, styles: &Styles) -> Masters<'a> {
        let Some(all) = styles_xml.child("office:master-styles") else {
            return Masters {
                first: None,
                every: None,
            };
        };
        let named = |name: &str| {
            all.children("style:master-page")
                .find(|m| m.attr("style:name") == Some(name))
        };
        // The first paragraph can name the page it starts on.
        fn first_block(el: &El) -> Option<&El> {
            el.elements().find_map(|e| match e.name.as_str() {
                "text:p" | "text:h" | "table:table" => Some(e),
                name if skipped(name) => None,
                _ => first_block(e),
            })
        }
        let start = first_block(text).and_then(|b| {
            let name = match b.attr("text:style-name") {
                Some(name) => styles
                    .chain(Some(name))
                    .iter()
                    .find_map(|s| s.master.clone())?,
                None => styles
                    .named("table", b.attr("table:style-name"))?
                    .attr("style:master-page-name")?
                    .to_owned(),
            };
            named(&name)
        });
        let standard = named("Standard").or_else(|| all.child("style:master-page"));
        let first = start.or(standard);
        let next = first
            .and_then(|m| m.attr("style:next-style-name"))
            .and_then(named)
            .filter(|n| n.attr("style:name") != first.and_then(|f| f.attr("style:name")));
        match next {
            Some(next) => Masters {
                first,
                every: Some(next),
            },
            None => Masters {
                first: None,
                every: first,
            },
        }
    }
}

/// The page layout of `master`, and how much its header and footer add to the
/// margins, in millimetres.
fn page_layout<'a>(styles: &'a El, master: Option<&El>) -> Option<(&'a El, (f32, f32))> {
    let master = master?;
    let name = master.attr("style:page-layout-name")?;
    let layout = styles
        .child("office:automatic-styles")?
        .children("style:page-layout")
        .find(|l| l.attr("style:name") == Some(name))?;
    let extra = |part: &str, style: &str| {
        let shown = master
            .child(part)
            .filter(|p| p.attr("style:display") != Some("false"));
        shown
            .and_then(|_| layout.at(&[style, "style:header-footer-properties"]))
            .and_then(|p| p.attr("svg:height").or_else(|| p.attr("fo:min-height")))
            .and_then(length_mm)
            .unwrap_or(0.0)
    };
    Some((
        layout.child("style:page-layout-properties")?,
        (
            extra("style:header", "style:header-style"),
            extra("style:footer", "style:footer-style"),
        ),
    ))
}

/// A paragraph or text style.
#[derive(Debug, Default, Clone)]
struct Style {
    name: String,
    display: Option<String>,
    parent: Option<String>,
    /// An automatic style: direct formatting rather than a named style.
    automatic: bool,
    align: Option<String>,
    break_before: Option<bool>,
    break_after: Option<bool>,
    list_style: Option<String>,
    /// The master page it starts on, a new page.
    master: Option<String>,
    text: TextProps,
    /// Its size as a share of its parent's.
    scale: Option<f32>,
    /// Points above and below it, and from one line to the next: a share of the
    /// natural height, or points.
    before: Option<f32>,
    after: Option<f32>,
    line: Option<Result<f32, f32>>,
}

/// A level of a list or of the headings.
#[derive(Debug, Default, Clone)]
struct Level {
    numbered: bool,
    format: String,
    prefix: String,
    suffix: String,
    /// How many levels its marker shows.
    shown: usize,
    start: usize,
}

#[derive(Debug, Default)]
struct Styles {
    by_name: HashMap<String, Style>,
    /// The paragraph family's default style.
    default: TextProps,
    /// List style → its levels, from 1. The headings' own is under an empty name.
    lists: HashMap<String, HashMap<usize, Level>>,
    /// Styles of tables, their parts and of boxes, by family and name.
    others: HashMap<(String, String), El>,
    /// Font face name → its family.
    fonts: HashMap<String, String>,
}

impl Styles {
    fn read_fonts(&mut self, doc: &El) {
        let Some(decls) = doc.child("office:font-face-decls") else {
            return;
        };
        for face in decls.children("style:font-face") {
            if let (Some(name), Some(family)) =
                (face.attr("style:name"), face.attr("svg:font-family"))
            {
                let family = family.trim().trim_matches(['\'', '"']).to_owned();
                self.fonts.insert(name.to_owned(), family);
            }
        }
    }

    fn text_props(&self, el: Option<&El>) -> TextProps {
        let Some(p) = el else {
            return TextProps::default();
        };
        let mut props = TextProps::default();
        if let Some(weight) = p.attr("fo:font-weight") {
            props.bold = Some(weight == "bold" || weight.parse::<u32>().is_ok_and(|w| w >= 600));
        }
        if let Some(style) = p.attr("fo:font-style") {
            props.italic = Some(matches!(style, "italic" | "oblique"));
        }
        if let Some(style) = p.attr("style:text-underline-style") {
            props.underline = Some(style != "none");
        }
        if let Some(color) = p.attr("fo:color") {
            props.color = Some(hue_class(color));
            props.rgb = Some(styles::hex_color(color.trim_start_matches('#')));
        }
        if let Some(bg) = p.attr("fo:background-color") {
            props.highlight = Some(!matches!(
                bg.to_ascii_lowercase().as_str(),
                "transparent" | "#ffffff" | "white"
            ));
        }
        props.font = p
            .attr("style:font-name")
            .map(|n| self.fonts.get(n).cloned().unwrap_or_else(|| n.to_owned()))
            .or_else(|| {
                p.attr("fo:font-family")
                    .map(|f| f.trim().trim_matches(['\'', '"']).to_owned())
            });
        props.size_pt = p
            .attr("fo:font-size")
            .and_then(length_mm)
            .map(|mm| (mm * 72.0 / 25.4 * 10.0).round() / 10.0);
        props
    }

    fn read(&mut self, styles: &El, automatic: bool) {
        for s in styles.elements() {
            match s.name.as_str() {
                "style:style" => {
                    let Some(name) = s.attr("style:name") else {
                        continue;
                    };
                    let family = s.attr("style:family").unwrap_or("paragraph");
                    if !matches!(family, "paragraph" | "text") {
                        let key = (family.to_owned(), name.to_owned());
                        self.others.insert(key, s.clone());
                        continue;
                    }
                    let points = |attr: &str| {
                        s.child("style:paragraph-properties")
                            .and_then(|p| p.attr(attr))
                            .and_then(length_mm)
                            .map(|mm| mm * PT_PER_MM)
                    };
                    let percent = |v: &str| {
                        let n: f32 = v.trim().strip_suffix('%')?.trim().parse().ok()?;
                        Some(n / 100.0)
                    };
                    let para = s.child("style:paragraph-properties");
                    let break_of =
                        |attr: &str| para.and_then(|p| p.attr(attr)).map(|b| b == "page");
                    let style = Style {
                        name: name.to_owned(),
                        display: s.attr("style:display-name").map(str::to_owned),
                        parent: s.attr("style:parent-style-name").map(str::to_owned),
                        automatic,
                        align: para
                            .and_then(|p| p.attr("fo:text-align"))
                            .map(str::to_owned),
                        break_before: break_of("fo:break-before"),
                        break_after: break_of("fo:break-after"),
                        list_style: s.attr("style:list-style-name").map(str::to_owned),
                        master: s
                            .attr("style:master-page-name")
                            .filter(|m| !m.is_empty())
                            .map(str::to_owned),
                        text: self.text_props(s.child("style:text-properties")),
                        scale: s
                            .child("style:text-properties")
                            .and_then(|t| t.attr("fo:font-size"))
                            .and_then(percent),
                        before: points("fo:margin-top"),
                        after: points("fo:margin-bottom"),
                        line: para.and_then(|p| p.attr("fo:line-height")).and_then(|l| {
                            percent(l)
                                .map(Ok)
                                .or_else(|| length_mm(l).map(|mm| Err(mm * PT_PER_MM)))
                        }),
                    };
                    self.by_name.insert(name.to_owned(), style);
                }
                "style:default-style" if s.attr("style:family") == Some("paragraph") => {
                    self.default = self.text_props(s.child("style:text-properties"));
                }
                "text:list-style" | "text:outline-style" => {
                    let name = match s.attr("style:name") {
                        _ if s.name == "text:outline-style" => "",
                        Some(name) => name,
                        None => continue,
                    };
                    let levels = s
                        .elements()
                        .filter_map(|l| {
                            let level = l.attr("text:level")?.parse().ok()?;
                            let text = |name: &str| l.attr(name).unwrap_or_default().to_owned();
                            let number = |name: &str| l.attr(name).and_then(|v| v.parse().ok());
                            let counts = matches!(
                                l.name.as_str(),
                                "text:list-level-style-number" | "text:outline-level-style"
                            );
                            // A list says nothing of its numbers when they are plain
                            // ones. The headings have none then.
                            let silent = l.name == "text:list-level-style-number";
                            let numbered = counts
                                && l.attr("style:num-format").map_or(silent, |f| !f.is_empty());
                            Some((
                                level,
                                Level {
                                    numbered,
                                    format: text("style:num-format"),
                                    prefix: text("style:num-prefix"),
                                    suffix: text("style:num-suffix"),
                                    shown: number("text:display-levels").unwrap_or(1),
                                    start: number("text:start-value").unwrap_or(1),
                                },
                            ))
                        })
                        .collect();
                    self.lists.insert(name.to_owned(), levels);
                }
                _ => {}
            }
        }
    }

    /// The style `name` and its parents, nearest first.
    fn chain(&self, name: Option<&str>) -> Vec<&Style> {
        let mut out: Vec<&Style> = Vec::new();
        let mut next = name.and_then(|n| self.by_name.get(n));
        while let Some(style) = next {
            if out.len() > 16 || out.iter().any(|s| s.name == style.name) {
                break;
            }
            out.push(style);
            next = style.parent.as_deref().and_then(|p| self.by_name.get(p));
        }
        out
    }

    fn props_of(chain: &[&Style]) -> TextProps {
        let mut props = TextProps::default();
        for style in chain.iter().rev() {
            props.over(&style.text);
        }
        props
    }

    /// The body text's font and size: the default style under `Standard`.
    fn body_props(&self) -> TextProps {
        let mut props = self.default.clone();
        props.over(&Self::props_of(&self.chain(Some("Standard"))));
        props
    }

    fn heading_font(&self) -> Option<String> {
        let heading = self
            .by_name
            .values()
            .filter(|s| !s.automatic)
            .find(|s| block_of_style(s) == Some(("h1", None)))?;
        let mut props = self.default.clone();
        props.over(&Self::props_of(&self.chain(Some(&heading.name))));
        props.font
    }

    fn numbered(&self, list_style: Option<&str>, level: usize) -> bool {
        list_style
            .and_then(|s| self.lists.get(s))
            .and_then(|levels| levels.get(&(level + 1)))
            .is_some_and(|l| l.numbered)
    }

    /// The style `name` of a table, a cell, a box… with its properties.
    fn named(&self, family: &str, name: Option<&str>) -> Option<&El> {
        self.others.get(&(family.to_owned(), name?.to_owned()))
    }

    /// `attr` of the properties `part` of a box's style, or of one it is based on.
    fn graphic(&self, name: Option<&str>, attr: &str) -> Option<&str> {
        let mut next = self.named("graphic", name);
        for _ in 0..8 {
            let style = next?;
            let found = style
                .child("style:graphic-properties")
                .and_then(|p| p.attr(attr));
            if found.is_some() {
                return found;
            }
            next = self.named("graphic", style.attr("style:parent-style-name"));
        }
        None
    }

    /// The size a chain of styles gives, from `base` when none says.
    fn size_of(chain: &[&Style], base: f32) -> f32 {
        let mut size = base;
        for style in chain.iter().rev() {
            if let Some(own) = style.text.size_pt {
                size = own;
            } else if let Some(scale) = style.scale {
                size *= scale;
            }
        }
        size
    }

    /// The marker of `level` (from 0) of a list, when it has counted to `counts`.
    fn marker(&self, list: &str, level: usize, counts: &[usize]) -> Option<String> {
        let levels = self.lists.get(list)?;
        let own = levels.get(&(level + 1)).filter(|l| l.numbered)?;
        let from = (level + 1).saturating_sub(own.shown.max(1));
        let numbers: Vec<String> = (from..=level)
            .map(|l| {
                let n = counts.get(l).copied().unwrap_or(1).max(1);
                match levels.get(&(l + 1)).map_or("1", |l| l.format.as_str()) {
                    "a" => styles::letters(n - 1),
                    "A" => styles::letters(n - 1).to_uppercase(),
                    "i" => styles::roman(n),
                    "I" => styles::roman(n).to_uppercase(),
                    _ => n.to_string(),
                }
            })
            .collect();
        Some(
            format!("{}{}{}", own.prefix, numbers.join("."), own.suffix)
                .trim()
                .to_owned(),
        )
    }
}

/// The block a style is by its name: a title, a heading or a quote.
fn block_of_style(style: &Style) -> Option<(&'static str, Option<&'static str>)> {
    for name in [style.display.as_deref(), Some(style.name.as_str())]
        .into_iter()
        .flatten()
    {
        let key: String = name
            .replace("_20_", " ")
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase();
        if key == "title" {
            return Some(("p", Some("title")));
        }
        if matches!(key.as_str(), "quotations" | "quote" | "blockquote") {
            return Some(("p", Some("quote")));
        }
        if matches!(
            key.as_str(),
            "caption" | "imagecaption" | "figurecaption" | "tablecaption"
        ) {
            return Some(("p", Some("small")));
        }
        if let Some(n) = key
            .strip_prefix("heading")
            .and_then(|n| n.parse::<usize>().ok())
        {
            return Some((heading_tag(n), None));
        }
    }
    None
}

fn heading_tag(level: usize) -> &'static str {
    match level {
        0 | 1 => "h1",
        2 => "h2",
        _ => "h3",
    }
}

struct Reader<'a, R> {
    zip: &'a mut ZipArchive<R>,
    pictures: &'a mut Pictures,
    styles: Styles,
    text_width_mm: Option<f32>,
    page: Paper,
    out: Body,
    page_break: bool,
    /// In what is at the top or bottom of the pages.
    running: bool,
    /// In a drawing of several shapes: each says itself where it is.
    grouped: bool,
    /// How far each list style has counted, by level. The headings are the empty one.
    counts: HashMap<String, Vec<usize>>,
    /// The bodies of the footnotes met so far.
    notes: Vec<El>,
    /// A paragraph was read.
    begun: bool,
    base_size: f32,
}

/// Elements with nothing of the text in them.
fn skipped(name: &str) -> bool {
    name.ends_with("-source")
        || matches!(
            name,
            "office:forms"
                | "text:sequence-decls"
                | "text:variable-decls"
                | "text:user-field-decls"
                | "text:tracked-changes"
                | "text:soft-page-break"
                | "office:annotation"
                | "office:annotation-end"
                | "draw:enhanced-geometry"
                | "svg:title"
                | "svg:desc"
        )
}

/// Drawings that can hold text and have a place on the page.
fn shape(name: &str) -> bool {
    matches!(
        name,
        "draw:frame" | "draw:custom-shape" | "draw:rect" | "draw:ellipse" | "draw:circle"
    )
}

/// The rows of a table, in its header and groups too, and not those of a table in it.
fn rows_of<'a>(el: &'a El, out: &mut Vec<&'a El>) {
    for e in el.elements() {
        match e.name.as_str() {
            "table:table-row" => out.push(e),
            "table:table-header-rows" | "table:table-rows" | "table:table-row-group" => {
                rows_of(e, out)
            }
            _ => {}
        }
    }
}

fn columns_of<'a>(el: &'a El, out: &mut Vec<&'a El>) {
    for e in el.elements() {
        match e.name.as_str() {
            "table:table-column" => {
                for _ in 0..count(e, "table:number-columns-repeated") {
                    out.push(e);
                }
            }
            "table:table-header-columns" | "table:table-columns" | "table:table-column-group" => {
                columns_of(e, out)
            }
            _ => {}
        }
    }
}

/// A number of columns or rows, no more than a page could have.
fn count(el: &El, attr: &str) -> usize {
    el.attr(attr)
        .and_then(|n| n.parse().ok())
        .unwrap_or(1)
        .clamp(1, 64)
}

/// A colour that is there, and is not the paper's.
fn filled(color: Option<&str>) -> Option<u32> {
    color
        .and_then(|c| styles::hex_color(c.trim().trim_start_matches('#')))
        .filter(|c| *c != 0xFFFFFFFF)
}

impl<R: Read + Seek> Reader<'_, R> {
    fn blocks(&mut self, el: &El) -> Result<(), String> {
        for e in el.elements() {
            match e.name.as_str() {
                "text:p" | "text:h" => self.paragraph(e, None, None)?,
                "text:list" => self.list(e, 0, None)?,
                "table:table" => self.table(e)?,
                name if shape(name) => {
                    // On a page rather than in a paragraph.
                    let mut b = ParaBuilder::new(Block::default(), None, false);
                    self.shape(e, &mut b)?;
                    let covers = std::mem::take(&mut b.behind);
                    let pictures = std::mem::take(&mut b.out);
                    for para in covers.into_iter().chain(pictures) {
                        self.out.push(para, 0.0);
                    }
                }
                name if skipped(name) => {}
                _ => self.blocks(e)?,
            }
        }
        Ok(())
    }

    /// What `read` finds in blocks of their own: a cell, a box, a header.
    fn apart(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<Vec<Para>, String> {
        let out = std::mem::take(&mut self.out);
        let page_break = std::mem::take(&mut self.page_break);
        let done = read(self);
        self.out.flush();
        let found = std::mem::replace(&mut self.out, out).paras;
        self.page_break = page_break;
        done.map(|()| found)
    }

    /// What is at the top and bottom of the pages, and of the first page where that
    /// has its own.
    fn running(&mut self, masters: &Masters) -> Result<Vec<Para>, String> {
        let mut out = Vec::new();
        for (part, class) in [
            ("style:header", styles::PAGE_HEADER),
            ("style:footer", styles::PAGE_FOOTER),
        ] {
            let own = format!("{part}-first");
            let on = |master: Option<&El>, name: &str| {
                master
                    .and_then(|m| m.child(name))
                    .filter(|p| p.attr("style:display") != Some("false"))
                    .cloned()
            };
            let every = on(masters.every, part);
            let first = on(masters.first, part).or_else(|| on(masters.every, &own));
            let apart =
                masters.first.is_some() || masters.every.is_some_and(|m| m.child(&own).is_some());
            let mut read = |part: Option<El>| -> Result<Vec<Para>, String> {
                let Some(part) = part else {
                    return Ok(Vec::new());
                };
                self.running = true;
                let start = if class == styles::PAGE_HEADER {
                    -self.page.head
                } else {
                    self.page.h - self.page.foot - self.page.top
                };
                let paras = self.apart(|r| {
                    r.out.y = start * PT_PER_MM;
                    r.blocks(&part)
                });
                self.running = false;
                let mut paras = paras?;
                paras.retain(shows);
                Ok(framed(paras))
            };
            let (every, first) = (read(every)?, read(first)?);
            if apart && (!first.is_empty() || !every.is_empty()) {
                let classes = vec![class.to_owned(), styles::FIRST.to_owned()];
                out.push(Para::holding(classes, first));
            }
            if !every.is_empty() {
                out.push(Para::holding(vec![class.to_owned()], every));
            }
        }
        Ok(out)
    }

    /// Count one more item of `level` in list style `list`.
    fn count(&mut self, list: &str, level: usize, start: Option<usize>) -> usize {
        let first = |l: usize| {
            self.styles
                .lists
                .get(list)
                .and_then(|levels| levels.get(&(l + 1)))
                .map_or(1, |l| l.start)
        };
        let firsts: Vec<usize> = (0..=level).map(first).collect();
        let counts = self.counts.entry(list.to_owned()).or_default();
        let known = counts.len() > level;
        counts.truncate(level + 1);
        while counts.len() <= level {
            counts.push(firsts[counts.len()]);
        }
        if let Some(start) = start {
            counts[level] = start;
        } else if known {
            counts[level] += 1;
        }
        counts[level]
    }

    /// A list `level` deep (0 outermost), in list style `style` unless it names
    /// its own.
    fn list(&mut self, list: &El, level: usize, style: Option<&str>) -> Result<(), String> {
        let style = list.attr("text:style-name").or(style).map(str::to_owned);
        let goes_on = list.attr("text:continue-numbering") == Some("true")
            || list.attr("text:continue-list").is_some();
        if level == 0
            && !goes_on
            && let Some(style) = &style
        {
            self.counts.remove(style);
        }
        for item in list.elements() {
            if !matches!(item.name.as_str(), "text:list-item" | "text:list-header") {
                continue;
            }
            let start = item.attr("text:start-value").and_then(|v| v.parse().ok());
            // Only what an item starts with is numbered. The rest is under it.
            let mut counted = item.name == "text:list-header";
            for e in item.elements() {
                match e.name.as_str() {
                    "text:p" | "text:h" => {
                        let para_list = self
                            .styles
                            .chain(e.attr("text:style-name"))
                            .iter()
                            .find_map(|s| s.list_style.clone());
                        let style = style.clone().or(para_list);
                        let numbered = self.styles.numbered(style.as_deref(), level);
                        let mut number = None;
                        let mut marker = None;
                        if numbered
                            && !counted
                            && let Some(style) = &style
                        {
                            number = Some(self.count(style, level, start));
                            let counts = self.counts.get(style).map_or(&[][..], |c| c);
                            marker = self.styles.marker(style, level, counts);
                        }
                        let item = ListItem {
                            level,
                            numbered,
                            number,
                        };
                        self.paragraph(e, (!counted).then_some(item), marker)?;
                        counted = true;
                    }
                    "text:list" => self.list(e, level + 1, style.as_deref())?,
                    name if skipped(name) => {}
                    "table:table" => self.table(e)?,
                    _ => self.blocks(e)?,
                }
            }
        }
        Ok(())
    }

    /// A paragraph or heading. `marker` is what its list puts before it.
    fn paragraph(
        &mut self,
        p: &El,
        list: Option<ListItem>,
        marker: Option<String>,
    ) -> Result<(), String> {
        let chain = self.styles.chain(p.attr("text:style-name"));
        let mut block = Block::default();
        let mut kind = chain.iter().find_map(|s| block_of_style(s));
        let mut outline = None;
        if p.name == "text:h" && kind != Some(("p", Some("title"))) {
            let level = p
                .attr("text:outline-level")
                .and_then(|l| l.parse::<usize>().ok())
                .unwrap_or(1);
            block.tag = heading_tag(level).to_owned();
            kind = Some((heading_tag(level), None));
            // A list the heading's style names, or names as none, is over the
            // headings' own.
            let own = chain.iter().any(|s| s.list_style.is_some());
            let counts = p.attr("text:is-list-header") != Some("true");
            outline = (!own && counts && marker.is_none()).then_some(level.clamp(1, 10) - 1);
        } else if let Some((tag, class)) = kind {
            block.tag = tag.to_owned();
            if let Some(class) = class {
                block.add_class(class);
            }
        }
        match chain.iter().find_map(|s| s.align.as_deref()) {
            Some("center") => block.add_class("center"),
            Some("end" | "right") => block.add_class("right"),
            _ => {}
        }
        let new_master = chain.first().is_some_and(|s| s.master.is_some()) && self.begun;
        let break_before = new_master || chain.iter().find_map(|s| s.break_before).unwrap_or(false);
        let break_after = chain.iter().find_map(|s| s.break_after).unwrap_or(false);
        let heading = block.tag != "p" || block.has_class("title");
        let list = list.filter(|_| !heading);
        // Direct formatting of the whole paragraph is its own automatic style's. A
        // style the word processor has too says how that looks, any other is in the
        // text.
        let own: Vec<&Style> = chain
            .iter()
            .copied()
            .filter(|s| s.automatic || (kind.is_none() && s.name != "Standard"))
            .collect();
        let format = Styles::props_of(&own).apply(&Format::default());
        let named: Vec<&Style> = chain.iter().copied().filter(|s| !s.automatic).collect();
        let sized = |chain: &[&Style]| Styles::size_of(chain, self.base_size);
        let mut look = self.styles.default.clone();
        look.over(&Styles::props_of(&named));
        look.size_pt = Some(sized(&named));
        let mut props = self.styles.default.clone();
        props.over(&Styles::props_of(&chain));
        let size = sized(&chain);
        props.size_pt = Some(size);
        let natural = looks::natural_line(props.font.as_deref());
        let line = match chain.iter().find_map(|s| s.line) {
            Some(Ok(share)) => share * natural,
            Some(Err(points)) => points / size.max(1.0),
            None => natural,
        };
        let measured = looks::Measured {
            size: Some(size),
            font: props.font.clone(),
            letters: 0,
            bold: false,
            style: kind.is_some().then(|| look.look()),
            before: Some(chain.iter().find_map(|s| s.before).unwrap_or(0.0)),
            after: Some(chain.iter().find_map(|s| s.after).unwrap_or(0.0)),
            line: Some(line),
        };
        let mut marker = marker.filter(|_| heading);
        if let Some(level) = outline.filter(|l| self.styles.numbered(Some(""), *l)) {
            let start = p.attr("text:start-value").and_then(|v| v.parse().ok());
            self.count("", level, start);
            let counts = self.counts.get("").map_or(&[][..], |c| c);
            marker = self.styles.marker("", level, counts);
        }
        self.begun = true;
        if self.page_break || break_before {
            self.out.start_page();
        }
        let mut builder = ParaBuilder::new(block, list, self.page_break || break_before);
        builder.measured = measured;
        if self.running {
            builder.cells = Some(Vec::new());
        }
        if let Some(marker) = marker {
            builder.inline.push(&format, &format!("{marker} "));
        }
        self.inline(p, &Text { props, format }, &mut builder)?;
        let cells = builder.cells.take().filter(|c| !c.is_empty());
        let behind = std::mem::take(&mut builder.behind);
        let (mut paras, pending) = builder.finish();
        if let Some(cells) = cells {
            tabbed(&mut paras, cells);
        }
        super::covers(&mut paras, behind, &mut self.out);
        let text = self.text_width_mm.unwrap_or(160.0) * PT_PER_MM;
        for para in paras {
            self.out.push_text(para, text);
        }
        self.page_break = pending || break_after;
        Ok(())
    }

    fn table(&mut self, table: &El) -> Result<(), String> {
        let style = self
            .styles
            .named("table", table.attr("table:style-name"))
            .and_then(|s| s.child("style:table-properties"));
        let get = |name: &str| style.and_then(|s| s.attr(name));
        let align = match get("table:align") {
            Some("center") => Some("center"),
            Some("right") => Some("right"),
            _ => None,
        };
        if get("fo:break-before") == Some("page") {
            self.page_break = true;
        }
        let text = self.text_width_mm.unwrap_or(160.0);
        let mut columns = Vec::new();
        columns_of(table, &mut columns);
        let shares: Vec<f32> = columns
            .iter()
            .filter_map(|c| {
                self.styles
                    .named("table-column", c.attr("table:style-name"))?
                    .child("style:table-column-properties")?
                    .attr("style:column-width")
                    .and_then(length_mm)
            })
            .map(|w| (w / text).max(0.01))
            .collect();
        let shares = if shares.len() == columns.len() {
            shares
        } else {
            Vec::new()
        };
        let mut rows = Vec::new();
        rows_of(table, &mut rows);
        let mut read = Vec::new();
        // The cells that go on into the rows below, by their first column: how many
        // rows more, and how wide they are.
        let mut down: HashMap<usize, (usize, usize)> = HashMap::new();
        for row in rows {
            let mut cells = Vec::new();
            let mut column = 0;
            for e in row.elements() {
                let covered = e.name == "table:covered-table-cell";
                if !covered && e.name != "table:table-cell" {
                    continue;
                }
                for _ in 0..count(e, "table:number-columns-repeated") {
                    let mut look = self.cell_look(e);
                    if covered {
                        if let Some((left, span)) = down.get_mut(&column).filter(|d| d.0 > 0) {
                            *left -= 1;
                            look.merged = true;
                            look.span = *span;
                            look.paras.clear();
                            cells.push(look);
                        }
                        column += 1;
                        continue;
                    }
                    look.span = count(e, "table:number-columns-spanned");
                    let more = count(e, "table:number-rows-spanned") - 1;
                    down.insert(column, (more, look.span));
                    look.paras = self.apart(|r| r.blocks(e))?;
                    cells.push(look);
                    column += 1;
                }
            }
            read.push(cells);
        }
        let starts = std::mem::take(&mut self.page_break);
        self.out.flush();
        for (i, mut para) in super::table_of(read, &shares, align)
            .into_iter()
            .enumerate()
        {
            if i == 0 && starts {
                para.block.add_class(styles::PAGE_BREAK);
            }
            self.out.push(para, self.base_size * 1.5);
        }
        Ok(())
    }

    /// A cell with its colour and lines, and nothing in it.
    fn cell_look(&self, cell: &El) -> Cell {
        let style = self
            .styles
            .named("table-cell", cell.attr("table:style-name"))
            .and_then(|s| s.child("style:table-cell-properties"));
        let lined = style.is_some_and(|s| {
            s.attrs.iter().any(|(name, value)| {
                name.starts_with("fo:border") && !value.is_empty() && value != "none"
            })
        });
        Cell {
            fill: filled(style.and_then(|s| s.attr("fo:background-color"))),
            plain: !lined,
            ..Cell::default()
        }
    }

    fn inline(&mut self, el: &El, text: &Text, b: &mut ParaBuilder) -> Result<(), String> {
        let format = &text.format;
        for kid in &el.kids {
            let e = match kid {
                Kid::Text(t) => {
                    b.push(format, &text.props, &collapse(t));
                    continue;
                }
                Kid::El(e) => e,
            };
            match e.name.as_str() {
                "text:span" => {
                    let chain = self.styles.chain(e.attr("text:style-name"));
                    let own = Styles::props_of(&chain);
                    let mut props = text.props.clone();
                    props.over(&own);
                    let base = text.props.size_pt.unwrap_or(self.base_size);
                    props.size_pt = Some(Styles::size_of(&chain, base));
                    let format = own.apply(format);
                    self.inline(e, &Text { props, format }, b)?;
                }
                "text:a" => {
                    let mut format = format.clone();
                    format.link = e.attr("xlink:href").map(str::to_owned);
                    let props = text.props.clone();
                    self.inline(e, &Text { props, format }, b)?;
                }
                "text:line-break" => b.inline.push(format, "\n"),
                "text:tab" => b.tab(format),
                "text:s" => {
                    let n = e
                        .attr("text:c")
                        .and_then(|c| c.parse::<usize>().ok())
                        .unwrap_or(1)
                        .min(100);
                    b.inline.push(format, &" ".repeat(n));
                }
                "text:page-number" if self.running => {
                    b.push(format, &text.props, styles::PAGE_FIELD);
                }
                "text:page-count" if self.running => {
                    b.push(format, &text.props, styles::PAGES_FIELD);
                }
                // One with no mark in the text has nothing pointing at it.
                "text:note" => {
                    if let (Some(_), Some(body)) =
                        (e.child("text:note-citation"), e.child("text:note-body"))
                    {
                        self.notes.push(body.clone());
                        b.inline.push(format, &format!("[{}]", self.notes.len()));
                    }
                }
                name if shape(name) => self.shape(e, b)?,
                "draw:g" => {
                    let before = std::mem::replace(&mut self.grouped, true);
                    let done = self.inline(e, text, b);
                    self.grouped = before;
                    done?;
                }
                name if skipped(name) => {}
                _ => self.inline(e, text, b)?,
            }
        }
        Ok(())
    }

    /// A frame or a drawn shape: a picture, or a box with text in it.
    fn shape(&mut self, e: &El, b: &mut ParaBuilder) -> Result<(), String> {
        let picture = e
            .child("draw:image")
            .and_then(|i| i.attr("xlink:href"))
            .filter(|h| !h.contains("://"));
        if let Some(href) = picture {
            return self.picture(e, href, b);
        }
        let mut paras = match e.child("draw:text-box") {
            Some(text) => self.apart(|r| r.blocks(text))?,
            None if e.name == "draw:frame" => return Ok(()),
            None => self.apart(|r| r.blocks(e))?,
        };
        while paras.last().is_some_and(|p| !shows(p)) {
            paras.pop();
        }
        if paras.is_empty() {
            return Ok(());
        }
        let style = e.attr("draw:style-name");
        let get = |attr: &str| self.styles.graphic(style, attr);
        let fill = match get("draw:fill") {
            Some("solid") => filled(get("draw:fill-color")),
            Some(_) => None,
            None => filled(get("fo:background-color")),
        };
        let lined = if e.name == "draw:frame" {
            get("fo:border").is_some_and(|b| b != "none")
        } else {
            get("draw:stroke") != Some("none")
        };
        let float = Float {
            lined: lined || fill.is_some(),
            fill,
            paras,
            ..self.place(e)
        };
        if self.running {
            // What stands on the right, as the page's number does, is on the line.
            let far = float.x + float.w / 2.0 > 0.62;
            for mut para in float.paras {
                if far {
                    para.block.add_class(FRAMED);
                }
                b.out.push(para);
            }
            return Ok(());
        }
        self.out.float(float);
        Ok(())
    }

    fn picture(&mut self, frame: &El, href: &str, b: &mut ParaBuilder) -> Result<(), String> {
        let name = super::zip_join("", href.trim_start_matches("./"));
        let alt = frame
            .child("svg:title")
            .or_else(|| frame.child("svg:desc"))
            .map(text_of)
            .unwrap_or_default();
        // Its width as a share of the text's, said outright or in a length.
        let length = |name: &str| frame.attr(name).and_then(length_mm);
        let share = frame
            .attr("style:rel-width")
            .and_then(|w| w.trim().strip_suffix('%')?.trim().parse::<f32>().ok())
            .map(|percent| percent / 100.0)
            .or_else(|| {
                length("svg:width")
                    .zip(self.text_width_mm)
                    .map(|(w, text)| w / text)
            });
        let Some(src) = self.pictures.save(self.zip, &name)? else {
            return Ok(());
        };
        let placed = matches!(
            frame.attr("text:anchor-type"),
            Some("page" | "paragraph" | "char")
        );
        if !placed {
            b.picture(&src, alt.trim(), share);
            return Ok(());
        }
        let mut alone = ParaBuilder::new(Block::default(), None, false);
        alone.picture(&src, alt.trim(), share);
        let Some(mut para) = alone.out.pop() else {
            return Ok(());
        };
        let over = |have: Option<f32>, of: f32| have.is_some_and(|h| h > 0.85 * of);
        if over(length("svg:width"), self.page.w) && over(length("svg:height"), self.page.h) {
            // A cover: it is behind the text of its page.
            para.block.add_class(styles::BACKGROUND);
            b.behind.push(para);
            return Ok(());
        }
        let mut float = self.place(frame);
        align(&mut para.block, &float);
        if self.running {
            let text = self.text_width_mm.unwrap_or(160.0);
            pin(
                &mut para.block,
                &float,
                (self.page.left, self.page.top),
                text,
            );
            b.out.push(para);
            return Ok(());
        }
        float.top_mm = None;
        float.paras = vec![para];
        self.out.float(float);
        Ok(())
    }

    /// Where a frame or shape is.
    fn place(&self, e: &El) -> Float {
        let style = e.attr("draw:style-name");
        let get = |attr: &str| self.styles.graphic(style, attr);
        let length = |name: &str| e.attr(name).and_then(length_mm);
        let text = self.text_width_mm.unwrap_or(160.0);
        let w = length("svg:width")
            .or_else(|| {
                e.child("draw:text-box")
                    .and_then(|t| t.attr("fo:min-width"))
                    .and_then(length_mm)
            })
            .unwrap_or(text);
        let h = length("svg:height")
            .or_else(|| {
                e.child("draw:text-box")
                    .and_then(|t| t.attr("fo:min-height"))
                    .and_then(length_mm)
            })
            .unwrap_or(5.0);
        let from_page = get("style:horizontal-rel") == Some("page");
        let (start, room) = if from_page {
            (-self.page.left, self.page.w)
        } else {
            (0.0, text)
        };
        let x = match get("style:horizontal-pos").filter(|_| !self.grouped) {
            Some("center") => start + (room - w) / 2.0,
            Some("right" | "outside") => start + room - w,
            Some("left" | "inside") => start,
            _ => start + length("svg:x").unwrap_or(0.0),
        };
        let down = length("svg:y").unwrap_or(0.0);
        let anchor = e.attr("text:anchor-type");
        let rel = get("style:vertical-rel").unwrap_or("paragraph");
        let from_top = match rel {
            _ if anchor == Some("as-char") => None,
            "page" => Some(0.0),
            "page-content" => Some(self.page.top),
            _ if anchor == Some("page") => Some(0.0),
            _ => None,
        };
        let (y, top_mm) = match from_top {
            Some(start) => {
                let down = match get("style:vertical-pos") {
                    Some("top") => start,
                    Some("middle") => (self.page.h - h) / 2.0,
                    Some("bottom") => self.page.h - h - self.page.top,
                    _ => start + down,
                };
                ((down - self.page.top) * PT_PER_MM, Some(down))
            }
            None => (self.out.y + down * PT_PER_MM, None),
        };
        Float {
            x: x / text,
            w: w / text,
            y,
            h: h * PT_PER_MM,
            top_mm: top_mm.filter(|_| down_the_page(y)),
            lined: false,
            fill: None,
            wraps: get("style:wrap") != Some("run-through"),
            paras: Vec::new(),
        }
    }
}

/// What a run's text is in: all its properties, and the format they give it over its
/// paragraph's style.
struct Text {
    props: TextProps,
    format: Format,
}

/// Text as ODF means it: every run of white space is one space.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            if !space {
                out.push(' ');
            }
            space = true;
        } else {
            out.push(c);
            space = false;
        }
    }
    out
}

fn text_of(el: &El) -> String {
    let mut out = String::new();
    for kid in &el.kids {
        match kid {
            Kid::Text(t) => out.push_str(t),
            Kid::El(e) => out.push_str(&text_of(e)),
        }
    }
    out
}
