//! Word documents (`.docx`, Office Open XML): `word/document.xml` with its
//! styles, numbering, theme and relationships.

use std::collections::HashMap;
use std::io::{Read, Seek};

use zip::ZipArchive;

use super::{
    El, Format, Imported, Kid, ListItem, ParaBuilder, Pictures, TextProps, hue_class, parse_xml,
    read_text, set_page, zip_join,
};
use crate::doc::{self, Block};

/// Twips (1/20 pt) in a millimetre.
const TWIPS_PER_MM: f32 = 1440.0 / 25.4;
/// English Metric Units in a twip.
const EMU_PER_TWIP: f32 = 635.0;

/// The document part the package names (`word/document.xml` nearly always).
pub(super) fn main_part<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Option<String> {
    let rels = parse_xml(&read_text(zip, "_rels/.rels")?).ok()?;
    rels.children("Relationship")
        .find(|r| {
            r.attr("Type")
                .is_some_and(|t| t.ends_with("/officeDocument"))
        })
        .and_then(|r| r.attr("Target"))
        .map(|t| zip_join("", t))
}

pub(super) fn read<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    pictures: &mut Pictures,
) -> Result<Imported, String> {
    let main = main_part(zip).unwrap_or_else(|| "word/document.xml".to_owned());
    let (dir, file) = main.rsplit_once('/').unwrap_or(("", main.as_str()));
    let (dir, file) = (dir.to_owned(), file.to_owned());
    let document = read_text(zip, &main).ok_or_else(|| format!("no {main} in it"))?;
    let document = parse_xml(&document).map_err(|e| format!("{main}: {e}"))?;
    let rels = read_rels(zip, &zip_join(&dir, &format!("_rels/{file}.rels")));
    let part = |kind: &str, fallback: &str| {
        rels.values()
            .find(|r| r.kind.ends_with(kind) && !r.external)
            .map_or_else(|| zip_join(&dir, fallback), |r| zip_join(&dir, &r.target))
    };
    let theme = read_text(zip, &part("/theme", "theme/theme1.xml"))
        .and_then(|t| parse_xml(&t).ok())
        .map(|t| Theme::read(&t))
        .unwrap_or_default();
    let styles = read_text(zip, &part("/styles", "styles.xml"))
        .and_then(|t| parse_xml(&t).ok())
        .map(|s| Styles::read(&s, &theme))
        .unwrap_or_default();
    let numbering = read_text(zip, &part("/numbering", "numbering.xml"))
        .and_then(|t| parse_xml(&t).ok())
        .map(|n| Numbering::read(&n))
        .unwrap_or_default();

    let body = document
        .child("w:body")
        .ok_or_else(|| format!("{main}: no body"))?;
    let mut settings = doc::Settings::default();
    let section = body.child("w:sectPr").or_else(|| body.find("w:sectPr"));
    let mut text_width_emu = None;
    if let Some(section) = section {
        let twips = |el: Option<&El>, name: &str| {
            el.and_then(|e| e.attr(name))
                .and_then(|v| v.trim().parse::<f32>().ok())
        };
        let size = section.child("w:pgSz");
        let margins = section.child("w:pgMar");
        let (mut w, mut h) = (
            twips(size, "w:w").unwrap_or(11906.0),
            twips(size, "w:h").unwrap_or(16838.0),
        );
        if size.and_then(|s| s.attr("w:orient")) == Some("landscape") && w < h {
            std::mem::swap(&mut w, &mut h);
        }
        let left = twips(margins, "w:left").unwrap_or(1440.0);
        let right = twips(margins, "w:right").unwrap_or(1440.0);
        set_page(
            &mut settings,
            w / TWIPS_PER_MM,
            h / TWIPS_PER_MM,
            left / TWIPS_PER_MM,
        );
        text_width_emu = Some((w - left - right) * EMU_PER_TWIP).filter(|w| *w > 0.0);
    }
    let body_props = styles.body_props();
    if let Some(font) = body_props.font.as_deref().filter(|f| !f.is_empty()) {
        settings.set(doc::KEY_FONT, font);
    }
    if let Some(size) = body_props.size_pt {
        settings.set(doc::KEY_FONT_SIZE, &format!("{size}pt"));
    }
    if let Some(font) = styles.heading_font()
        && Some(&font) != body_props.font.as_ref()
    {
        settings.set(doc::KEY_HEADING_FONT, &font);
    }

    let mut reader = Reader {
        zip,
        pictures,
        styles,
        numbering,
        rels,
        dir,
        text_width_emu,
        out: Imported {
            settings,
            paras: Vec::new(),
        },
        page_break: false,
    };
    reader.blocks(body)?;
    Ok(reader.out)
}

/// One relationship of a part: what it points at.
#[derive(Debug, Clone)]
struct Rel {
    kind: String,
    target: String,
    external: bool,
}

fn read_rels<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> HashMap<String, Rel> {
    let Some(rels) = read_text(zip, name).and_then(|t| parse_xml(&t).ok()) else {
        return HashMap::new();
    };
    rels.children("Relationship")
        .filter_map(|r| {
            Some((
                r.attr("Id")?.to_owned(),
                Rel {
                    kind: r.attr("Type").unwrap_or_default().to_owned(),
                    target: r.attr("Target")?.to_owned(),
                    external: r.attr("TargetMode") == Some("External"),
                },
            ))
        })
        .collect()
}

/// The theme's two fonts, which styles name as `minorHAnsi`, `majorHAnsi`…
#[derive(Debug, Default)]
struct Theme {
    major: Option<String>,
    minor: Option<String>,
}

impl Theme {
    fn read(theme: &El) -> Theme {
        let font = |which: &str| {
            theme
                .find(which)
                .and_then(|f| f.child("a:latin"))
                .and_then(|l| l.attr("typeface"))
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        Theme {
            major: font("a:majorFont"),
            minor: font("a:minorFont"),
        }
    }
}

/// `<w:b/>` is on, `<w:b w:val="0"/>` off.
fn toggle(el: &El) -> bool {
    !matches!(el.attr("w:val"), Some("0" | "false" | "off"))
}

/// The text properties a `w:rPr` sets.
fn run_props(rpr: &El, theme: &Theme) -> TextProps {
    let mut props = TextProps::default();
    for e in rpr.elements() {
        match e.name.as_str() {
            "w:b" => props.bold = Some(toggle(e)),
            "w:i" => props.italic = Some(toggle(e)),
            "w:u" => props.underline = Some(!matches!(e.attr("w:val"), Some("none"))),
            "w:highlight" => props.highlight = Some(!matches!(e.attr("w:val"), Some("none"))),
            "w:color" => {
                props.color = Some(e.attr("w:val").and_then(hue_class));
            }
            "w:rFonts" => {
                let theme_font = |name: &str| {
                    let value = e.attr(name)?;
                    if value.starts_with("major") {
                        theme.major.clone()
                    } else {
                        theme.minor.clone()
                    }
                };
                props.font = e
                    .attr("w:ascii")
                    .or_else(|| e.attr("w:hAnsi"))
                    .map(str::to_owned)
                    .or_else(|| theme_font("w:asciiTheme"))
                    .or_else(|| theme_font("w:hAnsiTheme"));
            }
            "w:sz" => {
                props.size_pt = e
                    .attr("w:val")
                    .and_then(|v| v.parse::<f32>().ok())
                    .map(|half| half / 2.0);
            }
            _ => {}
        }
    }
    props
}

/// A style of `styles.xml`.
#[derive(Debug, Default, Clone)]
struct Style {
    name: String,
    id: String,
    based_on: Option<String>,
    is_default: bool,
    paragraph: bool,
    jc: Option<String>,
    /// Its list: `numId`, and the level when it says.
    num: Option<(String, Option<usize>)>,
    outline: Option<usize>,
    break_before: Option<bool>,
    run: TextProps,
}

#[derive(Debug, Default)]
struct Styles {
    by_id: HashMap<String, Style>,
    defaults: TextProps,
}

impl Styles {
    fn read(styles: &El, theme: &Theme) -> Styles {
        let defaults = styles
            .at(&["w:docDefaults", "w:rPrDefault", "w:rPr"])
            .map(|rpr| run_props(rpr, theme))
            .unwrap_or_default();
        let mut by_id = HashMap::new();
        for s in styles.children("w:style") {
            let Some(id) = s.attr("w:styleId") else {
                continue;
            };
            let ppr = s.child("w:pPr");
            let num = ppr.and_then(|p| p.child("w:numPr")).and_then(|n| {
                let id = n.child("w:numId")?.attr("w:val")?.to_owned();
                let level = n
                    .child("w:ilvl")
                    .and_then(|l| l.attr("w:val"))
                    .and_then(|v| v.parse().ok());
                Some((id, level))
            });
            let style = Style {
                name: s
                    .child("w:name")
                    .and_then(|n| n.attr("w:val"))
                    .unwrap_or(id)
                    .to_owned(),
                id: id.to_owned(),
                based_on: s
                    .child("w:basedOn")
                    .and_then(|b| b.attr("w:val"))
                    .map(str::to_owned),
                is_default: matches!(s.attr("w:default"), Some("1" | "true" | "on")),
                paragraph: s.attr("w:type").is_none_or(|t| t == "paragraph"),
                jc: ppr
                    .and_then(|p| p.child("w:jc"))
                    .and_then(|j| j.attr("w:val"))
                    .map(str::to_owned),
                num,
                outline: ppr
                    .and_then(|p| p.child("w:outlineLvl"))
                    .and_then(|o| o.attr("w:val"))
                    .and_then(|v| v.parse().ok()),
                break_before: ppr.and_then(|p| p.child("w:pageBreakBefore")).map(toggle),
                run: s
                    .child("w:rPr")
                    .map(|r| run_props(r, theme))
                    .unwrap_or_default(),
            };
            by_id.insert(id.to_owned(), style);
        }
        Styles { by_id, defaults }
    }

    /// The style `id` and the ones it is based on, nearest first.
    fn chain(&self, id: Option<&str>) -> Vec<&Style> {
        let mut out: Vec<&Style> = Vec::new();
        let mut next = id
            .and_then(|id| self.by_id.get(id))
            .or_else(|| self.default_paragraph());
        while let Some(style) = next {
            if out.len() > 16 || out.iter().any(|s| s.id == style.id) {
                break;
            }
            out.push(style);
            next = style.based_on.as_deref().and_then(|b| self.by_id.get(b));
        }
        out
    }

    fn default_paragraph(&self) -> Option<&Style> {
        let mut defaults: Vec<&Style> = self
            .by_id
            .values()
            .filter(|s| s.paragraph && s.is_default)
            .collect();
        defaults.sort_by(|a, b| a.id.cmp(&b.id));
        defaults.first().copied()
    }

    /// The run properties of a style chain, the furthest base first.
    fn props_of(chain: &[&Style]) -> TextProps {
        let mut props = TextProps::default();
        for style in chain.iter().rev() {
            props.over(&style.run);
        }
        props
    }

    /// The body's font and size: the defaults under the default paragraph style.
    fn body_props(&self) -> TextProps {
        let mut props = self.defaults.clone();
        props.over(&Self::props_of(&self.chain(None)));
        props
    }

    /// The font the first heading style sets.
    fn heading_font(&self) -> Option<String> {
        let heading = self
            .by_id
            .values()
            .find(|s| block_of_style(s) == Some(("h1", None)))?;
        Self::props_of(&self.chain(Some(&heading.id))).font
    }
}

/// The block a style is by its name (or id): a title, a heading or a quote.
fn block_of_style(style: &Style) -> Option<(&'static str, Option<&'static str>)> {
    for name in [&style.name, &style.id] {
        let key: String = name
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        if key == "title" {
            return Some(("p", Some("title")));
        }
        if matches!(key.as_str(), "quote" | "intensequote" | "blocktext") {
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

/// Which list levels are numbered, by `numId`.
#[derive(Debug, Default)]
struct Numbering {
    /// `numId` → its abstract numbering, and the levels it overrides.
    nums: HashMap<String, (String, HashMap<usize, bool>)>,
    /// Abstract numbering → whether each level is numbered.
    abstracts: HashMap<String, HashMap<usize, bool>>,
}

fn levels(el: &El) -> HashMap<usize, bool> {
    el.children("w:lvl")
        .filter_map(|lvl| {
            let level = lvl.attr("w:ilvl")?.parse().ok()?;
            let format = lvl
                .child("w:numFmt")
                .and_then(|f| f.attr("w:val"))
                .unwrap_or("decimal");
            Some((level, !matches!(format, "bullet" | "none")))
        })
        .collect()
}

impl Numbering {
    fn read(numbering: &El) -> Numbering {
        let abstracts = numbering
            .children("w:abstractNum")
            .filter_map(|a| Some((a.attr("w:abstractNumId")?.to_owned(), levels(a))))
            .collect();
        let nums = numbering
            .children("w:num")
            .filter_map(|n| {
                let id = n.attr("w:numId")?.to_owned();
                let abs = n.child("w:abstractNumId")?.attr("w:val")?.to_owned();
                let mut overrides = HashMap::new();
                for o in n.children("w:lvlOverride") {
                    if let Some(lvl) = o.child("w:lvl") {
                        overrides.extend(levels(&El {
                            kids: vec![Kid::El(lvl.clone())],
                            ..El::default()
                        }));
                    }
                }
                Some((id, (abs, overrides)))
            })
            .collect();
        Numbering { nums, abstracts }
    }

    /// Whether level `level` of list `num_id` is numbered. `None` when it is no
    /// list (`numId` 0 takes a style's list away).
    fn numbered(&self, num_id: &str, level: usize) -> Option<bool> {
        let (abs, overrides) = self.nums.get(num_id)?;
        if let Some(numbered) = overrides.get(&level) {
            return Some(*numbered);
        }
        Some(
            self.abstracts
                .get(abs)
                .and_then(|l| l.get(&level))
                .copied()
                .unwrap_or(false),
        )
    }
}

struct Reader<'a, R> {
    zip: &'a mut ZipArchive<R>,
    pictures: &'a mut Pictures,
    styles: Styles,
    numbering: Numbering,
    rels: HashMap<String, Rel>,
    /// The document part's folder in the zip.
    dir: String,
    text_width_emu: Option<f32>,
    out: Imported,
    page_break: bool,
}

/// Elements whose content is not the document's text.
fn skipped(name: &str) -> bool {
    matches!(
        name,
        "w:sectPr"
            | "w:pPr"
            | "w:rPr"
            | "w:tblPr"
            | "w:tblGrid"
            | "w:trPr"
            | "w:tcPr"
            | "w:sdtPr"
            | "w:sdtEndPr"
            | "w:del"
            | "w:moveFrom"
            | "w:txbxContent"
            | "mc:Fallback"
    )
}

impl<R: Read + Seek> Reader<'_, R> {
    /// The paragraphs in `el`: the body, a table, a cell…
    fn blocks(&mut self, el: &El) -> Result<(), String> {
        for e in el.elements() {
            match e.name.as_str() {
                "w:p" => self.paragraph(e)?,
                name if skipped(name) => {}
                _ => self.blocks(e)?,
            }
        }
        Ok(())
    }

    fn paragraph(&mut self, p: &El) -> Result<(), String> {
        let ppr = p.child("w:pPr");
        let style_id = ppr
            .and_then(|p| p.child("w:pStyle"))
            .and_then(|s| s.attr("w:val"));
        let chain = self.styles.chain(style_id);
        let mut block = Block::default();
        let kind = chain.iter().find_map(|s| block_of_style(s)).or_else(|| {
            chain
                .iter()
                .find_map(|s| s.outline)
                .filter(|o| *o < 9)
                .map(|o| (heading_tag(o + 1), None))
        });
        if let Some((tag, class)) = kind {
            block.tag = tag.to_owned();
            if let Some(class) = class {
                block.add_class(class);
            }
        }
        let jc = ppr
            .and_then(|p| p.child("w:jc"))
            .and_then(|j| j.attr("w:val"))
            .or_else(|| chain.iter().find_map(|s| s.jc.as_deref()));
        match jc {
            Some("center") => block.add_class("center"),
            Some("right" | "end") => block.add_class("right"),
            _ => {}
        }
        let break_before = ppr
            .and_then(|p| p.child("w:pageBreakBefore"))
            .map(toggle)
            .or_else(|| chain.iter().find_map(|s| s.break_before))
            .unwrap_or(false);
        // Headings and titles numbered by Word stay headings.
        let list = if block.tag == "p" && !block.has_class("title") {
            self.list_item(ppr, &chain)
        } else {
            None
        };
        let mut builder = ParaBuilder::new(block, list, self.page_break || break_before);
        self.inline(p, None, &mut builder)?;
        let (paras, pending) = builder.finish();
        self.out.paras.extend(paras);
        self.page_break = pending;
        Ok(())
    }

    fn list_item(&self, ppr: Option<&El>, chain: &[&Style]) -> Option<ListItem> {
        let num_pr = ppr.and_then(|p| p.child("w:numPr"));
        let direct_id = num_pr
            .and_then(|n| n.child("w:numId"))
            .and_then(|n| n.attr("w:val"));
        let direct_level = num_pr
            .and_then(|n| n.child("w:ilvl"))
            .and_then(|l| l.attr("w:val"))
            .and_then(|v| v.parse::<usize>().ok());
        let style_num = chain.iter().find_map(|s| s.num.as_ref());
        let num_id = direct_id.or(style_num.map(|(id, _)| id.as_str()))?;
        let level = direct_level
            .or(style_num.and_then(|(_, l)| *l))
            .unwrap_or(0)
            .min(8);
        let numbered = self.numbering.numbered(num_id, level)?;
        Some(ListItem { level, numbered })
    }

    /// The runs of a paragraph, or of a link or field in it.
    fn inline(&mut self, el: &El, link: Option<&str>, b: &mut ParaBuilder) -> Result<(), String> {
        for e in el.elements() {
            match e.name.as_str() {
                "w:r" => self.run(e, link, b)?,
                "w:hyperlink" => {
                    let href = e
                        .attr("r:id")
                        .and_then(|id| self.rels.get(id))
                        .filter(|r| r.external)
                        .map(|r| r.target.clone());
                    self.inline(e, href.as_deref().or(link), b)?;
                }
                name if skipped(name) => {}
                _ => self.inline(e, link, b)?,
            }
        }
        Ok(())
    }

    fn run(&mut self, r: &El, link: Option<&str>, b: &mut ParaBuilder) -> Result<(), String> {
        let mut props = TextProps::default();
        if let Some(rpr) = r.child("w:rPr") {
            let char_style = rpr
                .child("w:rStyle")
                .and_then(|s| s.attr("w:val"))
                .and_then(|id| self.styles.by_id.get(id))
                .map(|s| s.id.clone());
            if let Some(id) = char_style {
                props = Styles::props_of(&self.styles.chain(Some(&id)));
            }
            props.over(&run_props(rpr, &Theme::default()));
        }
        let mut format = props.apply(&Format::default());
        format.link = link.map(str::to_owned);
        self.run_content(r, &format, b)
    }

    fn run_content(&mut self, r: &El, format: &Format, b: &mut ParaBuilder) -> Result<(), String> {
        for e in r.elements() {
            match e.name.as_str() {
                "w:t" => b.inline.push(format, &text_of(e)),
                "w:tab" | "w:ptab" => b.inline.push(format, "    "),
                "w:br" => match e.attr("w:type") {
                    Some("page") => b.page_break(),
                    Some("column") => {}
                    _ => b.inline.push(format, "\n"),
                },
                "w:cr" => b.inline.push(format, "\n"),
                "w:noBreakHyphen" => b.inline.push(format, "-"),
                "w:drawing" => self.drawing(e, b)?,
                "w:pict" | "w:object" => {
                    if let Some(id) = e.find("v:imagedata").and_then(|i| i.attr("r:id")) {
                        let alt = e.find("v:imagedata").and_then(|i| i.attr("o:title"));
                        self.picture(id, alt.unwrap_or_default(), None, b)?;
                    }
                }
                "mc:AlternateContent" => {
                    if let Some(choice) = e.child("mc:Choice") {
                        self.run_content(choice, format, b)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn drawing(&mut self, d: &El, b: &mut ParaBuilder) -> Result<(), String> {
        let Some(id) = d.find("a:blip").and_then(|blip| blip.attr("r:embed")) else {
            return Ok(());
        };
        let alt = d
            .find("wp:docPr")
            .and_then(|p| p.attr("descr").or_else(|| p.attr("title")))
            .unwrap_or_default();
        let share = d
            .find("wp:extent")
            .and_then(|e| e.attr("cx"))
            .and_then(|cx| cx.parse::<f32>().ok())
            .zip(self.text_width_emu)
            .map(|(cx, width)| cx / width);
        self.picture(id, alt, share, b)
    }

    fn picture(
        &mut self,
        id: &str,
        alt: &str,
        share: Option<f32>,
        b: &mut ParaBuilder,
    ) -> Result<(), String> {
        let Some(rel) = self.rels.get(id).filter(|r| !r.external) else {
            return Ok(());
        };
        let name = zip_join(&self.dir, &rel.target);
        if let Some(src) = self.pictures.save(self.zip, &name)? {
            b.picture(&src, alt, share);
        }
        Ok(())
    }
}

/// The text of an element.
fn text_of(el: &El) -> String {
    let mut out = String::new();
    for kid in &el.kids {
        if let Kid::Text(t) = kid {
            out.push_str(t);
        }
    }
    out
}
