//! OpenOffice and LibreOffice documents (`.odt`, OpenDocument text):
//! `content.xml` with `styles.xml`.

use std::collections::HashMap;
use std::io::{Read, Seek};

use zip::ZipArchive;

use super::{
    El, Format, Imported, Kid, ListItem, ParaBuilder, Pictures, TextProps, hue_class, length_mm,
    parse_xml, read_text, set_page,
};
use crate::doc::{self, Block};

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
    if let Some(layout) = styles_xml.as_ref().and_then(page_layout) {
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

    let text = content
        .at(&["office:body", "office:text"])
        .ok_or("content.xml: no text")?;
    let mut reader = Reader {
        zip,
        pictures,
        styles,
        text_width_mm,
        out: Imported {
            settings,
            paras: Vec::new(),
        },
        page_break: false,
    };
    reader.blocks(text)?;
    Ok(reader.out)
}

/// The page layout of the master page the text is on (`Standard`, else the
/// first).
fn page_layout(styles: &El) -> Option<&El> {
    let masters = styles.child("office:master-styles")?;
    let master = masters
        .children("style:master-page")
        .find(|m| m.attr("style:name") == Some("Standard"))
        .or_else(|| masters.child("style:master-page"))?;
    let name = master.attr("style:page-layout-name")?;
    styles
        .child("office:automatic-styles")?
        .children("style:page-layout")
        .find(|l| l.attr("style:name") == Some(name))?
        .child("style:page-layout-properties")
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
    text: TextProps,
}

#[derive(Debug, Default)]
struct Styles {
    by_name: HashMap<String, Style>,
    /// The paragraph family's default style.
    default: TextProps,
    /// List style → whether each level (from 1) is numbered.
    lists: HashMap<String, HashMap<usize, bool>>,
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
                        text: self.text_props(s.child("style:text-properties")),
                    };
                    self.by_name.insert(name.to_owned(), style);
                }
                "style:default-style" if s.attr("style:family") == Some("paragraph") => {
                    self.default = self.text_props(s.child("style:text-properties"));
                }
                "text:list-style" => {
                    let Some(name) = s.attr("style:name") else {
                        continue;
                    };
                    let levels = s
                        .elements()
                        .filter_map(|l| {
                            let level = l.attr("text:level")?.parse().ok()?;
                            let numbered = l.name == "text:list-level-style-number"
                                && l.attr("style:num-format").is_none_or(|f| !f.is_empty());
                            Some((level, numbered))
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
            .copied()
            .unwrap_or(false)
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
    out: Imported,
    page_break: bool,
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
                | "text:note"
                | "office:annotation"
                | "office:annotation-end"
                | "draw:text-box"
        )
}

impl<R: Read + Seek> Reader<'_, R> {
    fn blocks(&mut self, el: &El) -> Result<(), String> {
        for e in el.elements() {
            match e.name.as_str() {
                "text:p" | "text:h" => self.paragraph(e, None)?,
                "text:list" => self.list(e, 0, None)?,
                name if skipped(name) => {}
                _ => self.blocks(e)?,
            }
        }
        Ok(())
    }

    /// A list `level` deep (0 outermost), in list style `style` unless it names
    /// its own.
    fn list(&mut self, list: &El, level: usize, style: Option<&str>) -> Result<(), String> {
        let style = list.attr("text:style-name").or(style).map(str::to_owned);
        for item in list.elements() {
            if !matches!(item.name.as_str(), "text:list-item" | "text:list-header") {
                continue;
            }
            for e in item.elements() {
                match e.name.as_str() {
                    "text:p" | "text:h" => {
                        let para_list = self
                            .styles
                            .chain(e.attr("text:style-name"))
                            .iter()
                            .find_map(|s| s.list_style.clone());
                        let numbered = self
                            .styles
                            .numbered(style.as_deref().or(para_list.as_deref()), level);
                        self.paragraph(e, Some(ListItem { level, numbered }))?;
                    }
                    "text:list" => self.list(e, level + 1, style.as_deref())?,
                    name if skipped(name) => {}
                    _ => self.blocks(e)?,
                }
            }
        }
        Ok(())
    }

    fn paragraph(&mut self, p: &El, list: Option<ListItem>) -> Result<(), String> {
        let chain = self.styles.chain(p.attr("text:style-name"));
        let mut block = Block::default();
        let kind = chain.iter().find_map(|s| block_of_style(s));
        if p.name == "text:h" && kind != Some(("p", Some("title"))) {
            let level = p
                .attr("text:outline-level")
                .and_then(|l| l.parse().ok())
                .unwrap_or(1);
            block.tag = heading_tag(level).to_owned();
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
        let break_before = chain.iter().find_map(|s| s.break_before).unwrap_or(false);
        let break_after = chain.iter().find_map(|s| s.break_after).unwrap_or(false);
        let list = list.filter(|_| block.tag == "p" && !block.has_class("title"));
        // Direct formatting of the whole paragraph is its own automatic style's.
        let base = chain
            .first()
            .filter(|s| s.automatic)
            .map(|s| s.text.apply(&Format::default()))
            .unwrap_or_default();
        let mut builder = ParaBuilder::new(block, list, self.page_break || break_before);
        self.inline(p, &base, &mut builder)?;
        let (paras, pending) = builder.finish();
        self.out.paras.extend(paras);
        self.page_break = pending || break_after;
        Ok(())
    }

    fn inline(&mut self, el: &El, format: &Format, b: &mut ParaBuilder) -> Result<(), String> {
        for kid in &el.kids {
            let e = match kid {
                Kid::Text(text) => {
                    b.inline.push(format, &collapse(text));
                    continue;
                }
                Kid::El(e) => e,
            };
            match e.name.as_str() {
                "text:span" => {
                    let props = Styles::props_of(&self.styles.chain(e.attr("text:style-name")));
                    let inner = props.apply(format);
                    self.inline(e, &inner, b)?;
                }
                "text:a" => {
                    let mut inner = format.clone();
                    inner.link = e.attr("xlink:href").map(str::to_owned);
                    self.inline(e, &inner, b)?;
                }
                "text:line-break" => b.inline.push(format, "\n"),
                "text:tab" => b.inline.push(format, "    "),
                "text:s" => {
                    let n = e
                        .attr("text:c")
                        .and_then(|c| c.parse::<usize>().ok())
                        .unwrap_or(1)
                        .min(100);
                    b.inline.push(format, &" ".repeat(n));
                }
                "draw:frame" => self.frame(e, b)?,
                name if skipped(name) => {}
                _ => self.inline(e, format, b)?,
            }
        }
        Ok(())
    }

    fn frame(&mut self, frame: &El, b: &mut ParaBuilder) -> Result<(), String> {
        let Some(href) = frame.child("draw:image").and_then(|i| i.attr("xlink:href")) else {
            return Ok(());
        };
        if href.contains("://") {
            return Ok(());
        }
        let name = super::zip_join("", href.trim_start_matches("./"));
        let alt = frame
            .child("svg:title")
            .or_else(|| frame.child("svg:desc"))
            .map(text_of)
            .unwrap_or_default();
        // Its width as a share of the text's, said outright or in a length.
        let share = frame
            .attr("style:rel-width")
            .and_then(|w| w.trim().strip_suffix('%')?.trim().parse::<f32>().ok())
            .map(|percent| percent / 100.0)
            .or_else(|| {
                frame
                    .attr("svg:width")
                    .and_then(length_mm)
                    .zip(self.text_width_mm)
                    .map(|(w, text)| w / text)
            });
        if let Some(src) = self.pictures.save(self.zip, &name)? {
            b.picture(&src, alt.trim(), share);
        }
        Ok(())
    }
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
