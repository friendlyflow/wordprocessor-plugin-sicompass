//! Word documents (`.docx`, Office Open XML): `word/document.xml` with its
//! styles, numbering, theme and relationships, and the parts for what is at the top
//! and bottom of its pages.
//!
//! Word keeps a drawing twice, as it is and in the older VML for programs that do
//! not know it (`mc:Fallback`), so only the first of the two is read.

use std::collections::HashMap;
use std::io::{Read, Seek};

use zip::ZipArchive;

use super::{
    Body, Cell, El, FRAMED, Float, Format, Imported, Kid, ListItem, Para, ParaBuilder, Pictures,
    TextProps, align, down_the_page, framed, hue_class, looks, parse_xml, pin, read_text, set_page,
    shows, tabbed, zip_join,
};
use crate::doc::{self, Block};
use crate::styles;

/// Twips (1/20 pt) in a millimetre.
const TWIPS_PER_MM: f32 = 1440.0 / 25.4;
/// English Metric Units in a twip.
const EMU_PER_TWIP: f32 = 635.0;
const EMU_PER_PT: f32 = 12700.0;
const TWIPS_PER_PT: f32 = 20.0;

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
    let mut sections = Vec::new();
    sections_of(body, &mut sections);
    let section = body.child("w:sectPr").or_else(|| body.find("w:sectPr"));
    let mut text_width_emu = None;
    let mut page = Paper::default();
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
        let top = twips(margins, "w:top").unwrap_or(1440.0).abs();
        let bottom = twips(margins, "w:bottom").unwrap_or(1440.0).abs();
        for (key, margin) in [(doc::KEY_MARGIN_TOP, top), (doc::KEY_MARGIN_BOTTOM, bottom)] {
            if (margin - left).abs() > TWIPS_PER_MM {
                settings.set_other(key, format!("{}mm", (margin / TWIPS_PER_MM).round()));
            }
        }
        page = Paper {
            w: w * EMU_PER_TWIP,
            h: h * EMU_PER_TWIP,
            left: left * EMU_PER_TWIP,
            top: top * EMU_PER_TWIP,
            head: twips(margins, "w:header").unwrap_or(708.0) * EMU_PER_TWIP,
            foot: twips(margins, "w:footer").unwrap_or(708.0) * EMU_PER_TWIP,
        };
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

    // Where each section but the first starts, which is with a new page unless it
    // says otherwise.
    let breaks = sections
        .iter()
        .skip(1)
        .map(|s| {
            let kind = s.child("w:type").and_then(|t| t.attr("w:val"));
            !matches!(kind, Some("continuous" | "nextColumn"))
        })
        .collect();
    let mut reader = Reader {
        zip,
        pictures,
        styles,
        numbering,
        rels,
        dir,
        text_width_emu,
        page,
        out: Body::default(),
        page_break: false,
        breaks,
        running: false,
        fields: Vec::new(),
        cell: None,
        notes: Vec::new(),
        base_size: body_props.size_pt.unwrap_or(11.0),
    };
    let mut paras = reader.running(&sections)?;
    reader.blocks(body)?;
    reader.out.flush();
    reader.write_notes()?;
    paras.append(&mut reader.out.paras);
    Ok(Imported { settings, paras })
}

/// The paper and where the text on it starts, in EMU.
#[derive(Debug, Clone, Copy)]
struct Paper {
    w: f32,
    h: f32,
    left: f32,
    top: f32,
    /// From the paper's edge to the header, and to the footer.
    head: f32,
    foot: f32,
}

impl Default for Paper {
    fn default() -> Self {
        Paper {
            w: 7_560_000.0,
            h: 10_692_000.0,
            left: 900_000.0,
            top: 900_000.0,
            head: 449_580.0,
            foot: 449_580.0,
        }
    }
}

/// The properties of every section, in order.
fn sections_of<'a>(el: &'a El, out: &mut Vec<&'a El>) {
    for e in el.elements() {
        match e.name.as_str() {
            "w:sectPr" => out.push(e),
            "w:p" => out.extend(e.at(&["w:pPr", "w:sectPr"])),
            "w:tbl" => {}
            _ => sections_of(e, out),
        }
    }
}

/// The elements called `name` in `el`, however deep in content controls and the like,
/// but not inside each other.
fn deep<'a>(el: &'a El, name: &str, out: &mut Vec<&'a El>) {
    for e in el.elements() {
        if e.name == name {
            out.push(e);
        } else if e.name != "mc:Fallback" {
            deep(e, name, out);
        }
    }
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
                props.rgb = Some(e.attr("w:val").and_then(styles::hex_color));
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

/// The room round a paragraph and between its lines, as a `w:pPr` sets them.
#[derive(Debug, Default, Clone)]
struct Spacing {
    before: Option<f32>,
    after: Option<f32>,
    /// Twips of 240 to a line, and whether it is that rather than a height.
    line: Option<(f32, bool)>,
    /// Nothing between it and a paragraph of the same style.
    contextual: Option<bool>,
}

impl Spacing {
    fn read(ppr: Option<&El>) -> Spacing {
        let Some(ppr) = ppr else {
            return Spacing::default();
        };
        let spacing = ppr.child("w:spacing");
        let number = |name: &str| {
            spacing
                .and_then(|s| s.attr(name))
                .and_then(|v| v.parse::<f32>().ok())
        };
        let auto = |name: &str| {
            spacing
                .and_then(|s| s.attr(name))
                .is_some_and(|v| matches!(v, "1" | "true" | "on"))
        };
        let side = |name: &str, automatic: &str| {
            if auto(automatic) {
                Some(14.0)
            } else {
                number(name).map(|t| t / TWIPS_PER_PT)
            }
        };
        let rule = spacing.and_then(|s| s.attr("w:lineRule")).unwrap_or("auto");
        Spacing {
            before: side("w:before", "w:beforeAutospacing"),
            after: side("w:after", "w:afterAutospacing"),
            line: number("w:line").map(|l| (l, rule == "auto")),
            contextual: ppr.child("w:contextualSpacing").map(toggle),
        }
    }

    fn over(&mut self, other: &Spacing) {
        self.before = other.before.or(self.before);
        self.after = other.after.or(self.after);
        self.line = other.line.or(self.line);
        self.contextual = other.contextual.or(self.contextual);
    }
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
    num: Option<(Option<String>, Option<usize>)>,
    outline: Option<usize>,
    break_before: Option<bool>,
    run: TextProps,
    spacing: Spacing,
    /// A table's: whether it has lines, and its first row's colour and text.
    lines: Option<bool>,
    first_row: Option<(Option<u32>, TextProps)>,
}

#[derive(Debug, Default)]
struct Styles {
    by_id: HashMap<String, Style>,
    defaults: TextProps,
    spacing: Spacing,
}

impl Styles {
    fn read(styles: &El, theme: &Theme) -> Styles {
        let defaults = styles
            .at(&["w:docDefaults", "w:rPrDefault", "w:rPr"])
            .map(|rpr| run_props(rpr, theme))
            .unwrap_or_default();
        let spacing = Spacing::read(styles.at(&["w:docDefaults", "w:pPrDefault", "w:pPr"]));
        let mut by_id = HashMap::new();
        for s in styles.children("w:style") {
            let Some(id) = s.attr("w:styleId") else {
                continue;
            };
            let ppr = s.child("w:pPr");
            let num = ppr.and_then(|p| p.child("w:numPr")).map(|n| {
                let id = n
                    .child("w:numId")
                    .and_then(|i| i.attr("w:val"))
                    .map(str::to_owned);
                let level = n
                    .child("w:ilvl")
                    .and_then(|l| l.attr("w:val"))
                    .and_then(|v| v.parse().ok());
                (id, level)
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
                spacing: Spacing::read(ppr),
                lines: s
                    .at(&["w:tblPr", "w:tblBorders"])
                    .and_then(|b| lined(Some(b))),
                first_row: s
                    .children("w:tblStylePr")
                    .find(|t| t.attr("w:type") == Some("firstRow"))
                    .map(|t| {
                        let props = t.child("w:rPr").map(|r| run_props(r, theme));
                        (shade(t.child("w:tcPr")), props.unwrap_or_default())
                    }),
            };
            by_id.insert(id.to_owned(), style);
        }
        Styles {
            by_id,
            defaults,
            spacing,
        }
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

/// Whether borders draw anything, `None` when they do not say.
fn lined(borders: Option<&El>) -> Option<bool> {
    let mut sides = borders?
        .elements()
        .filter_map(|b| b.attr("w:val"))
        .peekable();
    sides.peek()?;
    Some(sides.any(|v| !matches!(v, "nil" | "none")))
}

/// The colour a cell's properties put behind it.
fn shade(props: Option<&El>) -> Option<u32> {
    let shd = props?.child("w:shd")?;
    if shd.attr("w:val") == Some("solid") {
        return shd.attr("w:color").and_then(styles::hex_color);
    }
    shd.attr("w:fill").and_then(styles::hex_color)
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

/// A level of a list.
#[derive(Debug, Clone, Default)]
struct Level {
    /// How it is counted: `decimal`, `lowerLetter`, or `bullet`.
    format: String,
    /// Its marker, `%1.%2.` standing for the numbers of the first two levels.
    text: Option<String>,
    start: usize,
}

impl Level {
    fn numbered(&self) -> bool {
        !matches!(self.format.as_str(), "bullet" | "none")
    }
}

type Levels = HashMap<usize, Level>;

/// The lists of the document, and how far each has counted.
#[derive(Debug, Default)]
struct Numbering {
    /// `numId` → its abstract numbering, the levels it overrides, and those it
    /// starts anew.
    nums: HashMap<String, (String, Levels, HashMap<usize, usize>)>,
    abstracts: HashMap<String, Levels>,
    /// The last number of each level, by abstract numbering.
    counts: HashMap<String, [Option<usize>; 9]>,
    /// The lists counted in so far, which start anew only once.
    begun: Vec<String>,
}

fn levels(el: &El) -> Levels {
    let value = |lvl: &El, name: &str| {
        lvl.child(name)
            .and_then(|f| f.attr("w:val"))
            .map(str::to_owned)
    };
    el.children("w:lvl")
        .filter_map(|lvl| {
            let level = lvl.attr("w:ilvl")?.parse().ok()?;
            Some((
                level,
                Level {
                    format: value(lvl, "w:numFmt").unwrap_or_else(|| "decimal".to_owned()),
                    text: value(lvl, "w:lvlText"),
                    start: value(lvl, "w:start")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(1),
                },
            ))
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
                let mut overrides = Levels::new();
                let mut starts = HashMap::new();
                for o in n.children("w:lvlOverride") {
                    let at = o.attr("w:ilvl").and_then(|l| l.parse::<usize>().ok());
                    let start = o
                        .child("w:startOverride")
                        .and_then(|s| s.attr("w:val"))
                        .and_then(|v| v.parse().ok());
                    starts.extend(at.zip(start));
                    if let Some(lvl) = o.child("w:lvl") {
                        overrides.extend(levels(&El {
                            kids: vec![Kid::El(lvl.clone())],
                            ..El::default()
                        }));
                    }
                }
                Some((id, (abs, overrides, starts)))
            })
            .collect();
        Numbering {
            nums,
            abstracts,
            ..Numbering::default()
        }
    }

    fn level(&self, num_id: &str, level: usize) -> Option<&Level> {
        let (abs, overrides, _) = self.nums.get(num_id)?;
        overrides
            .get(&level)
            .or_else(|| self.abstracts.get(abs)?.get(&level))
    }

    /// Whether level `level` of list `num_id` is numbered. `None` when it is no
    /// list (`numId` 0 takes a style's list away).
    fn numbered(&self, num_id: &str, level: usize) -> Option<bool> {
        self.nums.get(num_id)?;
        Some(self.level(num_id, level).is_some_and(Level::numbered))
    }

    /// Count one more item of `level` in list `num_id`: its number.
    fn count(&mut self, num_id: &str, level: usize) -> usize {
        let Some((abs, _, starts)) = self.nums.get(num_id) else {
            return 1;
        };
        let first: Vec<usize> = (0..9)
            .map(|l| self.level(num_id, l).map_or(1, |l| l.start))
            .collect();
        let mut counts = self.counts.get(abs).copied().unwrap_or_default();
        if !self.begun.iter().any(|n| n == num_id) {
            for (l, n) in starts.iter().filter(|(l, _)| **l < 9) {
                counts[*l] = n.checked_sub(1);
            }
            self.begun.push(num_id.to_owned());
        }
        // The levels above it count from their start when they had no item.
        for (l, slot) in counts.iter_mut().enumerate().take(level) {
            slot.get_or_insert(first[l]);
        }
        let n = counts[level].map_or(first[level], |n| n + 1);
        counts[level] = Some(n);
        for slot in &mut counts[level + 1..] {
            *slot = None;
        }
        let abs = abs.clone();
        self.counts.insert(abs, counts);
        n
    }

    /// The marker of the item of `level` last counted, as the document writes it.
    fn marker(&self, num_id: &str, level: usize) -> Option<String> {
        let own = self.level(num_id, level).filter(|l| l.numbered())?;
        let counts = self.counts.get(&self.nums.get(num_id)?.0)?;
        let mut out = String::new();
        let mut chars = own.text.as_deref()?.chars();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            let Some(l) = chars.next().and_then(|d| d.to_digit(10)) else {
                continue;
            };
            let l = (l as usize).checked_sub(1).filter(|l| *l < 9)?;
            let n = counts[l].unwrap_or(1);
            let format = self.level(num_id, l).map_or("decimal", |l| &l.format);
            out.push_str(&match format {
                "lowerLetter" => styles::letters(n.max(1) - 1),
                "upperLetter" => styles::letters(n.max(1) - 1).to_uppercase(),
                "lowerRoman" => styles::roman(n),
                "upperRoman" => styles::roman(n).to_uppercase(),
                "decimalZero" => format!("{n:02}"),
                _ => n.to_string(),
            });
        }
        Some(out.trim().to_owned()).filter(|t| !t.is_empty())
    }
}

/// A field, whose result is what the document shows of it.
#[derive(Debug, Default)]
struct Field {
    code: String,
    /// What comes now is its result.
    result: bool,
    /// Its result was written as what the page fills in.
    filled: bool,
}

/// The place a page fills in, for a field that numbers them.
fn page_field(code: &str) -> Option<&'static str> {
    match code.split_whitespace().next()?.to_uppercase().as_str() {
        "PAGE" => Some(styles::PAGE_FIELD),
        "NUMPAGES" | "SECTIONPAGES" => Some(styles::PAGES_FIELD),
        _ => None,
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
    page: Paper,
    out: Body,
    page_break: bool,
    /// For the end of each section, whether the next starts a new page.
    breaks: std::collections::VecDeque<bool>,
    /// In what is at the top or bottom of the pages.
    running: bool,
    /// The fields open, the innermost last.
    fields: Vec<Field>,
    /// In a cell, what its row makes of its text.
    cell: Option<TextProps>,
    /// The footnotes met so far: whether an endnote, and its id.
    notes: Vec<(bool, String)>,
    base_size: f32,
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
            | "w:framePr"
            | "mc:Fallback"
    )
}

impl<R: Read + Seek> Reader<'_, R> {
    /// The paragraphs in `el`: the body, a table, a cell…
    fn blocks(&mut self, el: &El) -> Result<(), String> {
        for e in el.elements() {
            match e.name.as_str() {
                "w:p" => self.paragraph(e)?,
                "w:tbl" => self.table(e)?,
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
        // What the paragraph's style, and its row, make of its text.
        let mut base = self.styles.defaults.clone();
        base.over(&Styles::props_of(&chain));
        let mut spacing = self.styles.spacing.clone();
        for style in chain.iter().rev() {
            spacing.over(&style.spacing);
        }
        spacing.over(&Spacing::read(ppr));
        let mut own = TextProps::default();
        if kind.is_none() {
            // A style of the document's own: its look is in the text.
            let body = self.styles.default_paragraph().map(|s| s.id.clone());
            let named: Vec<&Style> = chain
                .iter()
                .copied()
                .filter(|s| Some(&s.id) != body.as_ref())
                .collect();
            own = Styles::props_of(&named);
        }
        if let Some(cell) = &self.cell {
            base.over(cell);
            own.over(cell);
        }
        let format = own.apply(&Format::default());
        let number = number_of(&mut self.numbering, ppr, &chain);
        let heading = list.is_none() && kind.is_some();
        let prefix = number
            .as_ref()
            .filter(|_| heading)
            .and_then(|(id, level, _)| self.numbering.marker(id, *level));
        let list = list.map(|item| ListItem {
            number: number.map(|(_, _, n)| n).filter(|_| item.numbered),
            ..item
        });
        // The mark at its end says how high an empty one is.
        let mut mark = base.clone();
        if let Some(rpr) = ppr.and_then(|p| p.child("w:rPr")) {
            mark.over(&run_props(rpr, &Theme::default()));
        }
        if self.page_break || break_before {
            self.out.start_page();
        }
        let mut builder = ParaBuilder::new(block, list, self.page_break || break_before);
        let size = mark.size_pt.unwrap_or(self.base_size);
        let natural = looks::natural_line(base.font.as_deref());
        let line = match spacing.line {
            Some((l, true)) => l / 240.0 * natural,
            Some((l, false)) => l / TWIPS_PER_PT / size.max(1.0),
            None => natural,
        };
        let is_list = builder.list.is_some();
        let contextual = is_list && spacing.contextual == Some(true);
        let gap = |side: Option<f32>| Some(side.filter(|_| !contextual).unwrap_or(0.0));
        builder.measured = looks::Measured {
            size: Some(size),
            font: base.font.clone(),
            letters: 0,
            bold: false,
            style: kind.is_some().then(|| base.look()),
            before: gap(spacing.before),
            after: gap(spacing.after),
            line: Some(line),
        };
        if self.running {
            builder.cells = Some(Vec::new());
        }
        if let Some(prefix) = prefix {
            builder.inline.push(&format, &format!("{prefix} "));
        }
        self.inline(
            p,
            None,
            &Text {
                props: base,
                format,
            },
            &mut builder,
        )?;
        let cells = builder.cells.take().filter(|c| !c.is_empty());
        let behind = std::mem::take(&mut builder.behind);
        let (mut paras, pending) = builder.finish();
        if let Some(cells) = cells {
            tabbed(&mut paras, cells);
        }
        if self.running {
            frame(&mut paras, ppr);
        }
        super::covers(&mut paras, behind, &mut self.out);
        let text = self.text_width_emu.unwrap_or(5_760_000.0) / EMU_PER_PT;
        for para in paras {
            self.out.push_text(para, text);
        }
        self.page_break = pending;
        if ppr.is_some_and(|p| p.child("w:sectPr").is_some())
            && self.breaks.pop_front().unwrap_or(false)
        {
            self.page_break = true;
        }
        Ok(())
    }

    fn list_item(&self, ppr: Option<&El>, chain: &[&Style]) -> Option<ListItem> {
        let (id, level) = list_of(ppr, chain)?;
        let numbered = self.numbering.numbered(&id, level)?;
        Some(ListItem {
            level,
            numbered,
            number: None,
        })
    }

    /// What `read` finds in blocks of their own: a cell, a box, a header.
    fn apart(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<Vec<Para>, String> {
        let out = std::mem::take(&mut self.out);
        let page_break = std::mem::take(&mut self.page_break);
        let fields = std::mem::take(&mut self.fields);
        let done = read(self);
        self.out.flush();
        let found = std::mem::replace(&mut self.out, out).paras;
        self.page_break = page_break;
        self.fields = fields;
        done.map(|()| found)
    }

    fn table(&mut self, table: &El) -> Result<(), String> {
        let props = table.child("w:tblPr");
        let value = |name: &str| {
            props
                .and_then(|p| p.child(name))
                .and_then(|e| e.attr("w:val"))
        };
        let mut lines = None;
        let mut first_row = None;
        let mut id = value("w:tblStyle").map(str::to_owned);
        for _ in 0..8 {
            let Some(style) = id.as_ref().and_then(|id| self.styles.by_id.get(id)) else {
                break;
            };
            lines = lines.or(style.lines);
            first_row = first_row.or_else(|| style.first_row.clone());
            id = style.based_on.clone();
        }
        let lines = lined(props.and_then(|p| p.child("w:tblBorders"))).or(lines);
        let look = props.and_then(|p| p.child("w:tblLook"));
        if look.and_then(|l| l.attr("w:firstRow")) == Some("0") {
            first_row = None;
        }
        let align = match value("w:jc") {
            Some("center") => Some("center"),
            Some("right" | "end") => Some("right"),
            _ => None,
        };
        let text_width = self.text_width_emu.unwrap_or(5_760_000.0) / EMU_PER_TWIP;
        let shares: Vec<f32> = table
            .child("w:tblGrid")
            .into_iter()
            .flat_map(|g| g.children("w:gridCol"))
            .filter_map(|c| c.attr("w:w")?.parse::<f32>().ok())
            .map(|w| (w / text_width).max(0.01))
            .collect();
        let mut rows = Vec::new();
        deep(table, "w:tr", &mut rows);
        let mut read = Vec::new();
        for (n, tr) in rows.iter().enumerate() {
            let first = first_row.as_ref().filter(|_| n == 0);
            let mut tcs = Vec::new();
            deep(tr, "w:tc", &mut tcs);
            let mut cells = Vec::new();
            for tc in tcs {
                let props = tc.child("w:tcPr");
                let borders = props.and_then(|p| p.child("w:tcBorders"));
                let outer = std::mem::replace(&mut self.cell, first.map(|f| f.1.clone()));
                let paras = self.apart(|r| r.blocks(tc));
                self.cell = outer;
                cells.push(Cell {
                    paras: paras?,
                    span: props
                        .and_then(|p| p.child("w:gridSpan"))
                        .and_then(|s| s.attr("w:val"))
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1),
                    fill: shade(props)
                        .or(first.and_then(|f| f.0))
                        .filter(|c| *c != 0xFFFFFFFF),
                    merged: props
                        .and_then(|p| p.child("w:vMerge"))
                        .is_some_and(|m| m.attr("w:val") != Some("restart")),
                    plain: false,
                });
                if let Some(cell) = cells.last_mut() {
                    // A table without lines can have cells with them, and the
                    // other way round.
                    cell.plain = !lined(borders).or(lines).unwrap_or(false);
                }
            }
            read.push(cells);
        }
        self.out.flush();
        self.page_break = false;
        let paras = super::table_of(read, &shares, align);
        for para in paras {
            self.out.push(para, self.base_size * 1.5);
        }
        Ok(())
    }

    /// What is at the top and bottom of the pages. A document has one of each here,
    /// and one for its first page: those of the last section that has them.
    fn running(&mut self, sections: &[&El]) -> Result<Vec<Para>, String> {
        let mut out = Vec::new();
        let apart = sections
            .first()
            .and_then(|s| s.child("w:titlePg"))
            .is_some_and(toggle);
        for (reference, class) in [
            ("w:headerReference", styles::PAGE_HEADER),
            ("w:footerReference", styles::PAGE_FOOTER),
        ] {
            let mut found = Vec::new();
            for kind in ["default", "first"] {
                let mut paras = Vec::new();
                let ids: Vec<String> = sections
                    .iter()
                    .rev()
                    .flat_map(|s| s.children(reference))
                    .filter(|r| r.attr("w:type").unwrap_or("default") == kind)
                    .filter_map(|r| r.attr("r:id").map(str::to_owned))
                    .collect();
                for id in ids {
                    paras = self.running_part(&id)?;
                    if !paras.is_empty() {
                        break;
                    }
                }
                found.push(paras);
            }
            let first = found.pop().filter(|_| apart).unwrap_or_default();
            let every = found.pop().unwrap_or_default();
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

    /// The blocks of the header or footer part `id`, none when it shows nothing.
    fn running_part(&mut self, id: &str) -> Result<Vec<Para>, String> {
        let Some(rel) = self.rels.get(id).filter(|r| !r.external) else {
            return Ok(Vec::new());
        };
        let name = zip_join(&self.dir, &rel.target);
        let Some(part) = read_text(self.zip, &name).and_then(|t| parse_xml(&t).ok()) else {
            return Ok(Vec::new());
        };
        let (dir, file) = name.rsplit_once('/').unwrap_or(("", name.as_str()));
        let rels = read_rels(self.zip, &zip_join(dir, &format!("_rels/{file}.rels")));
        let outer = std::mem::replace(&mut self.rels, rels);
        self.running = true;
        // How far down it starts, from where the text does: a header from the top, a
        // footer by its height, which reading it once tells.
        let start = if part.name == "w:ftr" {
            let mut height = 0.0;
            self.apart(|r| {
                let done = r.blocks(&part);
                height = r.out.y;
                done
            })?;
            (self.page.h - self.page.foot - self.page.top) / EMU_PER_PT - height
        } else {
            (self.page.head - self.page.top) / EMU_PER_PT
        };
        let paras = self.apart(|r| {
            r.out.y = start;
            r.blocks(&part)
        });
        self.running = false;
        self.rels = outer;
        let mut paras = paras?;
        paras.retain(shows);
        Ok(framed(paras))
    }

    /// The notes the text pointed at, after it.
    fn write_notes(&mut self) -> Result<(), String> {
        let notes = std::mem::take(&mut self.notes);
        for (n, (end, id)) in notes.into_iter().enumerate() {
            let (kind, file, tag) = if end {
                ("/endnotes", "endnotes.xml", "w:endnote")
            } else {
                ("/footnotes", "footnotes.xml", "w:footnote")
            };
            let name = self
                .rels
                .values()
                .find(|r| r.kind.ends_with(kind) && !r.external)
                .map_or(file, |r| r.target.as_str());
            let name = zip_join(&self.dir, name);
            let Some(part) = read_text(self.zip, &name).and_then(|t| parse_xml(&t).ok()) else {
                continue;
            };
            let Some(note) = part.children(tag).find(|e| e.attr("w:id") == Some(&id)) else {
                continue;
            };
            let mut paras = self.apart(|r| r.blocks(note))?;
            super::number_note(&mut paras, n + 1);
            self.out.paras.extend(paras);
        }
        Ok(())
    }

    /// The runs of a paragraph, or of a link or field in it.
    fn inline(
        &mut self,
        el: &El,
        link: Option<&str>,
        text: &Text,
        b: &mut ParaBuilder,
    ) -> Result<(), String> {
        for e in el.elements() {
            match e.name.as_str() {
                "w:r" => self.run(e, link, text, b)?,
                "w:hyperlink" => {
                    let href = e
                        .attr("r:id")
                        .and_then(|id| self.rels.get(id))
                        .filter(|r| r.external)
                        .map(|r| r.target.clone());
                    self.inline(e, href.as_deref().or(link), text, b)?;
                }
                "w:fldSimple" => {
                    let field = e.attr("w:instr").and_then(page_field);
                    match field.filter(|_| self.running) {
                        Some(field) => b.push(&text.format, &text.props, field),
                        None => self.inline(e, link, text, b)?,
                    }
                }
                name if skipped(name) => {}
                _ => self.inline(e, link, text, b)?,
            }
        }
        Ok(())
    }

    fn run(
        &mut self,
        r: &El,
        link: Option<&str>,
        text: &Text,
        b: &mut ParaBuilder,
    ) -> Result<(), String> {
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
        let mut format = props.apply(&text.format);
        format.link = link.map(str::to_owned);
        let mut all = text.props.clone();
        all.over(&props);
        self.run_content(r, &Text { props: all, format }, b)
    }

    /// A field's page number, where a page fills it in. Whether what comes now is
    /// to be left out, being what was there when the document was saved.
    fn in_filled_field(&mut self, text: &Text, b: &mut ParaBuilder) -> bool {
        let Some(field) = self.fields.last_mut().filter(|_| self.running) else {
            return false;
        };
        let Some(place) = page_field(&field.code) else {
            return false;
        };
        if !field.filled {
            field.filled = true;
            b.push(&text.format, &text.props, place);
        }
        true
    }

    fn run_content(&mut self, r: &El, text: &Text, b: &mut ParaBuilder) -> Result<(), String> {
        let format = &text.format;
        for e in r.elements() {
            match e.name.as_str() {
                "w:fldChar" => match e.attr("w:fldCharType") {
                    Some("begin") => self.fields.push(Field::default()),
                    Some("separate") => {
                        if let Some(field) = self.fields.last_mut() {
                            field.result = true;
                        }
                    }
                    Some("end") => {
                        self.in_filled_field(text, b);
                        self.fields.pop();
                    }
                    _ => {}
                },
                "w:instrText" => {
                    if let Some(field) = self.fields.last_mut().filter(|f| !f.result) {
                        field.code.push_str(&text_of(e));
                    }
                }
                "w:t" => {
                    if !self.in_filled_field(text, b) {
                        b.push(format, &text.props, &text_of(e));
                    }
                }
                "w:tab" | "w:ptab" => b.tab(format),
                "w:br" => match e.attr("w:type") {
                    Some("page") => b.page_break(),
                    Some("column") => {}
                    _ => b.inline.push(format, "\n"),
                },
                "w:cr" => b.inline.push(format, "\n"),
                "w:noBreakHyphen" => b.inline.push(format, "-"),
                "w:footnoteReference" | "w:endnoteReference" => {
                    if let Some(id) = e.attr("w:id") {
                        self.notes
                            .push((e.name == "w:endnoteReference", id.to_owned()));
                        b.inline.push(format, &format!("[{}]", self.notes.len()));
                    }
                }
                "w:drawing" => self.drawing(e, b)?,
                "w:pict" | "w:object" => {
                    let mut boxes = Vec::new();
                    deep(e, "w:txbxContent", &mut boxes);
                    for content in boxes {
                        let paras = self.apart(|r| r.blocks(content))?;
                        self.boxed(paras);
                    }
                    if let Some(id) = e.find("v:imagedata").and_then(|i| i.attr("r:id")) {
                        let alt = e.find("v:imagedata").and_then(|i| i.attr("o:title"));
                        self.picture(id, alt.unwrap_or_default(), None, b)?;
                    }
                }
                "mc:AlternateContent" => {
                    if let Some(choice) = e.child("mc:Choice") {
                        self.run_content(choice, text, b)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// A box with no place given: before the paragraph it is in, where it starts.
    fn boxed(&mut self, paras: Vec<Para>) {
        if paras.iter().any(shows) {
            self.out.float(Float {
                x: 0.0,
                w: 1.0,
                y: self.out.y,
                h: 0.0,
                top_mm: None,
                lined: false,
                fill: None,
                wraps: true,
                paras,
            });
        }
    }

    fn drawing(&mut self, d: &El, b: &mut ParaBuilder) -> Result<(), String> {
        let anchor = d.child("wp:anchor");
        let mut boxes = Vec::new();
        deep(d, "w:txbxContent", &mut boxes);
        let place = |r: &Self| r.place(d, anchor);
        if !boxes.is_empty() {
            let mut paras = Vec::new();
            for content in &boxes {
                paras.append(&mut self.apart(|r| r.blocks(content))?);
            }
            // The room under the last line of a box is no paragraph.
            while paras.last().is_some_and(|p| !shows(p)) {
                paras.pop();
            }
            if !paras.is_empty() {
                let shape = d.find("wps:spPr");
                let (fill, line) = shape_look(shape, d.at(&["wps:style"]).or(d.find("wps:style")));
                let float = Float {
                    lined: boxes.len() == 1 && (line || fill.is_some_and(|f| f != 0xFFFFFFFF)),
                    fill: fill.filter(|f| *f != 0xFFFFFFFF),
                    paras,
                    ..place(self)
                };
                self.out.float(float);
            }
            return Ok(());
        }
        let Some(id) = d.find("a:blip").and_then(|blip| blip.attr("r:embed")) else {
            return Ok(());
        };
        let alt = d
            .find("wp:docPr")
            .and_then(|p| p.attr("descr").or_else(|| p.attr("title")))
            .unwrap_or_default();
        let extent = |name: &str| {
            d.find("wp:extent")
                .and_then(|e| e.attr(name))
                .and_then(|v| v.parse::<f32>().ok())
        };
        let share = extent("cx")
            .zip(self.text_width_emu)
            .map(|(cx, width)| cx / width);
        if anchor.is_none() || self.running {
            let before = b.out.len();
            self.picture(id, alt, share, b)?;
            if let (Some(_), Some(para)) = (anchor, b.out.get_mut(before)) {
                let float = place(self);
                align(&mut para.block, &float);
                let mm = |emu: f32| emu / EMU_PER_TWIP / TWIPS_PER_MM;
                let text = mm(self.text_width_emu.unwrap_or(5_760_000.0));
                let origin = (mm(self.page.left), mm(self.page.top));
                pin(&mut para.block, &float, origin, text);
            }
            return Ok(());
        }
        let mut alone = ParaBuilder::new(Block::default(), None, false);
        self.picture(id, alt, share, &mut alone)?;
        let Some(mut para) = alone.out.pop() else {
            return Ok(());
        };
        let mut float = place(self);
        let over = |have: Option<f32>, of: f32| have.is_some_and(|h| h > 0.85 * of);
        if over(extent("cx"), self.page.w) && over(extent("cy"), self.page.h) {
            // A cover: it is behind the text of its page.
            para.block.add_class(styles::BACKGROUND);
            b.behind.push(para);
            return Ok(());
        }
        align(&mut para.block, &float);
        float.top_mm = None;
        float.paras = vec![para];
        self.out.float(float);
        Ok(())
    }

    /// Where an anchored drawing is.
    fn place(&self, d: &El, anchor: Option<&El>) -> Float {
        let number = |e: Option<&El>, name: &str| {
            e.and_then(|e| e.attr(name))
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(0.0)
        };
        let extent = d.find("wp:extent");
        let (cx, cy) = (number(extent, "cx"), number(extent, "cy"));
        let text = self.text_width_emu.unwrap_or(5_760_000.0);
        let side = |name: &str| {
            let position = anchor.and_then(|a| a.child(name));
            let from = position
                .and_then(|p| p.attr("relativeFrom"))
                .unwrap_or("column")
                .to_owned();
            let said = |what: &str| {
                position
                    .and_then(|p| p.child(what))
                    .map(text_of)
                    .map(|t| t.trim().to_owned())
            };
            let offset = said("wp:posOffset").and_then(|t| t.parse::<f32>().ok());
            (from, said("wp:align"), offset)
        };
        let (from, align, offset) = side("wp:positionH");
        // From the text's left side, in EMU.
        let (start, room) = if from == "page" {
            (-self.page.left, self.page.w)
        } else {
            (0.0, text)
        };
        let x = match (align.as_deref(), offset) {
            (Some("center"), _) => start + (room - cx) / 2.0,
            (Some("right" | "outside"), _) => start + room - cx,
            (Some(_), _) => start,
            (None, offset) => start + offset.unwrap_or(0.0),
        };
        let (from, align, offset) = side("wp:positionV");
        let offset = offset.unwrap_or(0.0);
        let (y, top_mm) = match from.as_str() {
            "page" | "margin" | "topMargin" => {
                let start = if from == "margin" { self.page.top } else { 0.0 };
                let down = match align.as_deref() {
                    Some("center") => (self.page.h - cy) / 2.0,
                    Some("bottom" | "outside") => self.page.h - cy - start,
                    Some(_) => start,
                    None => start + offset,
                };
                let mm = down / EMU_PER_TWIP / TWIPS_PER_MM;
                ((down - self.page.top) / EMU_PER_PT, Some(mm))
            }
            _ => (self.out.y + offset / EMU_PER_PT, None),
        };
        Float {
            x: x / text,
            w: cx / text,
            y,
            h: cy / EMU_PER_PT,
            // A box high on the page is where the text starts anyway.
            top_mm: top_mm.filter(|_| down_the_page(y)),
            lined: false,
            fill: None,
            wraps: anchor.is_none_or(|a| a.child("wp:wrapNone").is_none()),
            paras: Vec::new(),
        }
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

/// What a run's text is in: all its properties, and the format they give it over its
/// paragraph's style.
struct Text {
    props: TextProps,
    format: Format,
}

/// The list and level a paragraph is in, by its own properties or its styles'.
fn list_of(ppr: Option<&El>, chain: &[&Style]) -> Option<(String, usize)> {
    let num_pr = ppr.and_then(|p| p.child("w:numPr"));
    let direct_id = num_pr
        .and_then(|n| n.child("w:numId"))
        .and_then(|n| n.attr("w:val"));
    let direct_level = num_pr
        .and_then(|n| n.child("w:ilvl"))
        .and_then(|l| l.attr("w:val"))
        .and_then(|v| v.parse::<usize>().ok());
    // A style can say the level and leave the list to the one it is based on.
    let style_id = chain.iter().find_map(|s| s.num.as_ref()?.0.as_deref());
    let style_level = chain.iter().find_map(|s| s.num.as_ref()?.1);
    let id = direct_id.or(style_id)?.to_owned();
    let level = direct_level.or(style_level).unwrap_or(0).min(8);
    Some((id, level))
}

/// The list a paragraph is in, its level, and its number there, counted.
fn number_of(
    numbering: &mut Numbering,
    ppr: Option<&El>,
    chain: &[&Style],
) -> Option<(String, usize, usize)> {
    let (id, level) = list_of(ppr, chain)?;
    numbering.level(&id, level).filter(|l| l.numbered())?;
    let n = numbering.count(&id, level);
    Some((id, level, n))
}

/// The colour in a shape, and whether it has a line round it.
fn shape_look(shape: Option<&El>, style: Option<&El>) -> (Option<u32>, bool) {
    let solid = |e: Option<&El>| {
        e.and_then(|e| e.at(&["a:solidFill", "a:srgbClr"]))
            .and_then(|c| c.attr("val"))
            .and_then(styles::hex_color)
    };
    let line = match shape.and_then(|s| s.child("a:ln")) {
        Some(ln) => ln.child("a:noFill").is_none(),
        None => style
            .and_then(|s| s.child("a:lnRef"))
            .and_then(|r| r.attr("idx"))
            .is_some_and(|idx| idx != "0"),
    };
    (solid(shape), line)
}

/// Mark a paragraph that Word puts in a frame on the right, as it does with the
/// page's number.
fn frame(paras: &mut [Para], ppr: Option<&El>) {
    let Some(frame) = ppr.and_then(|p| p.child("w:framePr")) else {
        return;
    };
    let far = frame
        .attr("w:x")
        .and_then(|x| x.parse::<f32>().ok())
        .is_some_and(|x| x > 5000.0);
    if frame.attr("w:xAlign") == Some("right") || far {
        for para in paras {
            para.block.add_class(FRAMED);
        }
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
