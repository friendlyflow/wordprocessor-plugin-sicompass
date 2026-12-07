//! A laid-out document as a PDF: the pages of [`crate::layout`], with the fonts
//! they use subset and embedded, and the pictures.
//!
//! Every run of text starts where the layout put it, and every letter goes where the
//! layout measured it. A letter the face lacks is drawn from the app's font, as the
//! page on `d` draws it, and a face whose licence forbids embedding is drawn all in
//! the app's font. Where that font is wider or narrower than what the layout
//! measured, the gap is made up after the letter, so a line ends where it did on the
//! page. The fonts are subset to the letters used and embedded as CID fonts, each
//! with a table from its glyphs back to text, so the PDF can be searched and copied.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use pdf_writer::types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use sicompass_sdk::fonts::{APP_FONT_ADVANCE, Face};
use subsetter::GlyphRemapper;
use ttf_parser::Tag;

use crate::fonts::{self, FontSet};
use crate::layout::{Item, Layout};

/// What the PDF says made it.
const PRODUCER: &str = "sicompass word processor";

/// What stands for a picture that cannot be read: a light grey box its size.
const MISSING_PICTURE: u32 = 0xE0E0E0FF;

const IDENTITY: SystemInfo = SystemInfo {
    registry: Str(b"Adobe"),
    ordering: Str(b"Identity"),
    supplement: 0,
};

/// The PDF of `layout`, its text in the faces `fonts` finds, as the page on `d`
/// draws it.
pub fn write(layout: &Layout, fonts: &mut FontSet, title: &str) -> Result<Vec<u8>, String> {
    let mut w = Writer {
        pdf: Pdf::new(),
        next: 1,
        set: fonts,
        embedded: Vec::new(),
        by_file: HashMap::new(),
        allowed: HashMap::new(),
        pictures: HashMap::new(),
    };
    w.pdf.set_version(1, 7);
    let catalog = w.alloc();
    let tree = w.alloc();
    let info = w.alloc();

    let mut page_refs = Vec::new();
    for page in &layout.pages {
        let mut used = Used::default();
        let mut content = Content::new();
        for item in &page.items {
            w.item(&mut content, &mut used, item, layout.height);
        }
        let stream = w.alloc();
        let data = deflate(&content.finish());
        w.pdf.stream(stream, &data).filter(Filter::FlateDecode);

        let page_ref = w.alloc();
        let mut p = w.pdf.page(page_ref);
        p.parent(tree)
            .media_box(Rect::new(0.0, 0.0, layout.width, layout.height))
            .contents(stream);
        let mut resources = p.resources();
        let mut fonts = resources.fonts();
        for &i in &used.fonts {
            fonts.pair(Name(font_name(i).as_bytes()), w.embedded[i].type0);
        }
        fonts.finish();
        let mut objects = resources.x_objects();
        for (name, id) in &used.pictures {
            objects.pair(Name(name.as_bytes()), *id);
        }
        objects.finish();
        resources.finish();
        p.finish();
        page_refs.push(page_ref);
    }

    w.pdf
        .pages(tree)
        .kids(page_refs.iter().copied())
        .count(page_refs.len() as i32);
    w.pdf.catalog(catalog).pages(tree);
    w.pdf
        .document_info(info)
        .title(TextStr(title))
        .producer(TextStr(PRODUCER));

    for i in 0..w.embedded.len() {
        w.write_font(i)?;
    }
    Ok(w.pdf.finish())
}

/// What a page draws with: its fonts by their place in [`Writer::embedded`], its
/// pictures by name.
#[derive(Default)]
struct Used {
    fonts: BTreeSet<usize>,
    pictures: BTreeMap<String, Ref>,
}

/// A font file the PDF embeds, and the glyphs used from it.
struct Embedded {
    face: Face,
    type0: Ref,
    remapper: GlyphRemapper,
    /// Each character's glyph in the subset, `None` when the face lacks it.
    glyphs: HashMap<char, Option<u16>>,
    /// What each glyph of the subset says, for copying text out.
    text: BTreeMap<u16, char>,
    /// Each glyph's advance in the subset, in thousandths of an em.
    widths: BTreeMap<u16, f32>,
}

impl Embedded {
    /// The glyph for `ch` in the subset and its advance in thousandths of an em,
    /// `None` when the face has no glyph for it.
    fn glyph(&mut self, ch: char) -> Option<(u16, f32)> {
        if let Some(found) = self.glyphs.get(&ch) {
            return found.map(|g| (g, self.widths[&g]));
        }
        let bytes = self.face.bytes().clone();
        let parsed = ttf_parser::Face::parse(&bytes, self.face.index()).ok()?;
        let found = parsed.glyph_index(ch).map(|id| {
            let new = self.add(&parsed, id.0);
            self.text.entry(new).or_insert(ch);
            new
        });
        self.glyphs.insert(ch, found);
        found.map(|g| (g, self.widths[&g]))
    }

    /// The font's empty box, for a letter no font here has.
    fn notdef(&mut self) -> (u16, f32) {
        let bytes = self.face.bytes().clone();
        match ttf_parser::Face::parse(&bytes, self.face.index()) {
            Ok(parsed) => {
                let g = self.add(&parsed, 0);
                (g, self.widths[&g])
            }
            Err(_) => (0, 0.0),
        }
    }

    fn add(&mut self, parsed: &ttf_parser::Face, old: u16) -> u16 {
        let new = self.remapper.remap(old);
        let units = f32::from(parsed.units_per_em().max(1));
        let advance = parsed
            .glyph_hor_advance(ttf_parser::GlyphId(old))
            .map_or(0.0, f32::from);
        self.widths.insert(new, advance * 1000.0 / units);
        new
    }
}

struct Writer<'a> {
    pdf: Pdf,
    next: i32,
    set: &'a mut FontSet,
    embedded: Vec<Embedded>,
    /// The fonts embedded so far, by family, file length and face index. The same
    /// file comes back as different copies (each family that is not installed is
    /// the app's font again), and this makes them one.
    by_file: HashMap<(String, usize, u32), usize>,
    /// Whether each face may be embedded, by the same key.
    allowed: HashMap<(String, usize, u32), bool>,
    /// Each picture, written once: its name and object, `None` when it does not read.
    pictures: HashMap<PathBuf, Option<(String, Ref)>>,
}

/// One piece of a `TJ`: glyphs to show, or a move after them in thousandths of an
/// em (positive to the left).
enum Shown {
    Glyphs(Vec<u8>),
    Adjust(f32),
}

impl Writer<'_> {
    fn alloc(&mut self) -> Ref {
        let r = Ref::new(self.next);
        self.next += 1;
        r
    }

    fn item(&mut self, content: &mut Content, used: &mut Used, item: &Item, height: f32) {
        match item {
            Item::Rect { x, y, w, h, color } => {
                fill(content, *color);
                content.rect(*x, height - y - h, *w, *h).fill_nonzero();
            }
            Item::Image {
                x, y, w, h, src, ..
            } => match self.picture(src) {
                Some((name, id)) => {
                    used.pictures.insert(name.clone(), id);
                    content
                        .save_state()
                        .transform([*w, 0.0, 0.0, *h, *x, height - y - h])
                        .x_object(Name(name.as_bytes()))
                        .restore_state();
                }
                None => {
                    fill(content, MISSING_PICTURE);
                    content.rect(*x, height - y - h, *w, *h).fill_nonzero();
                }
            },
            Item::Text {
                x,
                y,
                size,
                family,
                bold,
                italic,
                underline,
                color,
                text,
            } => {
                let face = self.set.face(family, *bold, *italic);
                fill(content, *color);
                self.text(content, used, &face, *bold, (*x, height - y), *size, text);
                if *underline {
                    let (below, thickness) = face.underline(*size);
                    let width = fonts::width(&face, text, *size);
                    content
                        .rect(*x, height - y - below - thickness / 2.0, width, thickness)
                        .fill_nonzero();
                }
            }
        }
    }

    /// A run of text, its baseline starting at `at` (PDF space, `y` up).
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        content: &mut Content,
        used: &mut Used,
        face: &Face,
        bold: bool,
        at: (f32, f32),
        size: f32,
        text: &str,
    ) {
        let own = self.allowed(face).then(|| self.embed(face));
        // The app's font, embedded only once a letter needs it.
        let mut app = None;
        // Runs of one font, each a list of glyphs and moves.
        let mut runs: Vec<(usize, Vec<Shown>)> = Vec::new();
        for ch in text.chars() {
            // Where the layout put the next letter, in thousandths of an em.
            let measured = face
                .advance(ch, 1000.0)
                .unwrap_or(1000.0 * APP_FONT_ADVANCE);
            let mine = own.and_then(|i| self.embedded[i].glyph(ch).map(|g| (i, g)));
            let (font, (glyph, advance)) = match mine {
                Some(found) => found,
                None => {
                    let i = *app.get_or_insert_with(|| self.embed(&fonts::app_face(bold)));
                    let e = &mut self.embedded[i];
                    (i, e.glyph(ch).unwrap_or_else(|| e.notdef()))
                }
            };
            if runs.last().is_none_or(|(f, _)| *f != font) {
                runs.push((font, Vec::new()));
            }
            let shown = &mut runs.last_mut().expect("just pushed").1;
            match shown.last_mut() {
                Some(Shown::Glyphs(bytes)) => bytes.extend(glyph.to_be_bytes()),
                _ => shown.push(Shown::Glyphs(glyph.to_be_bytes().to_vec())),
            }
            let gap = advance - measured;
            if gap.abs() > 0.01 {
                shown.push(Shown::Adjust(gap));
            }
        }
        if runs.is_empty() {
            return;
        }
        content.begin_text();
        content.set_text_matrix([1.0, 0.0, 0.0, 1.0, at.0, at.1]);
        for (font, shown) in &runs {
            used.fonts.insert(*font);
            content.set_font(Name(font_name(*font).as_bytes()), size);
            let mut tj = content.show_positioned();
            let mut items = tj.items();
            for piece in shown {
                match piece {
                    Shown::Glyphs(bytes) => {
                        items.show(Str(bytes));
                    }
                    Shown::Adjust(gap) => {
                        items.adjust(*gap);
                    }
                }
            }
        }
        content.end_text();
    }

    fn key(face: &Face) -> (String, usize, u32) {
        (face.family().to_owned(), face.bytes().len(), face.index())
    }

    /// Whether `face` may be embedded: its licence allows it and the subsetter can
    /// read it.
    fn allowed(&mut self, face: &Face) -> bool {
        *self.allowed.entry(Self::key(face)).or_insert_with(|| {
            ttf_parser::Face::parse(face.bytes(), face.index()).is_ok_and(|parsed| {
                parsed.permissions() != Some(ttf_parser::Permissions::Restricted)
                    && parsed.is_subsetting_allowed()
                    && parsed.raw_face().table(Tag::from_bytes(b"CFF2")).is_none()
            })
        })
    }

    /// `face`'s place in [`Self::embedded`], adding it the first time.
    fn embed(&mut self, face: &Face) -> usize {
        let key = Self::key(face);
        if let Some(&i) = self.by_file.get(&key) {
            return i;
        }
        let type0 = self.alloc();
        self.embedded.push(Embedded {
            face: face.clone(),
            type0,
            remapper: GlyphRemapper::new(),
            glyphs: HashMap::new(),
            text: BTreeMap::new(),
            widths: BTreeMap::new(),
        });
        let i = self.embedded.len() - 1;
        self.by_file.insert(key, i);
        i
    }

    /// The picture at `src` as an image object, written the first time.
    fn picture(&mut self, src: &Path) -> Option<(String, Ref)> {
        if let Some(found) = self.pictures.get(src) {
            return found.clone();
        }
        let name = format!("Im{}", self.pictures.len() + 1);
        let found = match std::fs::read(src) {
            Ok(bytes) => self.write_picture(&bytes).map(|id| (name, id)),
            Err(_) => None,
        };
        self.pictures.insert(src.to_owned(), found.clone());
        found
    }

    /// A JPEG as it is when it is grey or RGB, anything else decoded to RGB and
    /// compressed, its transparency as a soft mask.
    fn write_picture(&mut self, bytes: &[u8]) -> Option<Ref> {
        if let Some((width, height, components)) = jpeg_header(bytes)
            && matches!(components, 1 | 3)
        {
            let id = self.alloc();
            let mut image = self.pdf.image_xobject(id, bytes);
            image
                .width(i32::from(width))
                .height(i32::from(height))
                .bits_per_component(8);
            image.filter(Filter::DctDecode);
            if components == 1 {
                image.color_space().device_gray();
            } else {
                image.color_space().device_rgb();
            }
            image.finish();
            return Some(id);
        }
        let decoded = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (width, height) = (decoded.width() as i32, decoded.height() as i32);
        let rgb: Vec<u8> = decoded
            .pixels()
            .flat_map(|p| [p.0[0], p.0[1], p.0[2]])
            .collect();
        let alpha: Vec<u8> = decoded.pixels().map(|p| p.0[3]).collect();
        let mask = alpha.iter().any(|&a| a < 255).then(|| {
            let id = self.alloc();
            let data = deflate(&alpha);
            let mut image = self.pdf.image_xobject(id, &data);
            image.width(width).height(height).bits_per_component(8);
            image.filter(Filter::FlateDecode);
            image.color_space().device_gray();
            image.finish();
            id
        });
        let id = self.alloc();
        let data = deflate(&rgb);
        let mut image = self.pdf.image_xobject(id, &data);
        image.width(width).height(height).bits_per_component(8);
        image.filter(Filter::FlateDecode);
        image.color_space().device_rgb();
        if let Some(mask) = mask {
            image.s_mask(mask);
        }
        image.finish();
        Some(id)
    }

    /// Font `i`, subset to the glyphs used: the Type 0 font the pages name, its CID
    /// font, descriptor, file and table back to text.
    fn write_font(&mut self, i: usize) -> Result<(), String> {
        let bytes = self.embedded[i].face.bytes().clone();
        let index = self.embedded[i].face.index();
        let parsed = ttf_parser::Face::parse(&bytes, index)
            .map_err(|e| format!("{}: {e}", self.embedded[i].face.family()))?;
        let cff = parsed.raw_face().table(Tag::from_bytes(b"CFF ")).is_some();
        let subset = subsetter::subset(&bytes, index, &self.embedded[i].remapper)
            .map_err(|e| format!("{}: {e}", self.embedded[i].face.family()))?;

        let (cid, descriptor, file, cmap) =
            (self.alloc(), self.alloc(), self.alloc(), self.alloc());
        let e = &self.embedded[i];
        let base = format!("{}+{}", subset_tag(i), postscript_name(&parsed));
        let base = Name(base.as_bytes());
        let units = f32::from(parsed.units_per_em().max(1));
        let em = |v: f32| v * 1000.0 / units;

        self.pdf
            .type0_font(e.type0)
            .base_font(base)
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid)
            .to_unicode(cmap);

        let widths: Vec<f32> = (0..e.remapper.num_gids())
            .map(|g| e.widths.get(&g).copied().unwrap_or(0.0))
            .collect();
        let mut font = self.pdf.cid_font(cid);
        font.subtype(if cff {
            CidFontType::Type0
        } else {
            CidFontType::Type2
        })
        .base_font(base)
        .system_info(IDENTITY)
        .font_descriptor(descriptor)
        .default_width(widths.first().copied().unwrap_or(0.0));
        font.widths().consecutive(0, widths);
        if !cff {
            font.cid_to_gid_map_predefined(Name(b"Identity"));
        }
        font.finish();

        let mut flags = FontFlags::SYMBOLIC;
        if parsed.is_monospaced() {
            flags |= FontFlags::FIXED_PITCH;
        }
        if parsed.is_italic() {
            flags |= FontFlags::ITALIC;
        }
        let bbox = parsed.global_bounding_box();
        let ascent = em(f32::from(parsed.ascender()));
        let weight = f32::from(parsed.weight().to_number());
        let mut d = self.pdf.font_descriptor(descriptor);
        d.name(base)
            .flags(flags)
            .bbox(Rect::new(
                em(f32::from(bbox.x_min)),
                em(f32::from(bbox.y_min)),
                em(f32::from(bbox.x_max)),
                em(f32::from(bbox.y_max)),
            ))
            .italic_angle(parsed.italic_angle())
            .ascent(ascent)
            .descent(em(f32::from(parsed.descender())))
            .cap_height(parsed.capital_height().map_or(ascent, |h| em(f32::from(h))))
            .stem_v(10.0 + 0.244 * (weight - 50.0));
        if cff {
            d.font_file3(file);
        } else {
            d.font_file2(file);
        }
        d.finish();

        let data = deflate(&subset);
        let mut stream = self.pdf.stream(file, &data);
        stream.filter(Filter::FlateDecode);
        if cff {
            stream.pair(Name(b"Subtype"), Name(b"OpenType"));
        } else {
            stream.pair(Name(b"Length1"), subset.len() as i32);
        }
        stream.finish();

        let mut table = UnicodeCmap::new(Name(b"Custom"), IDENTITY);
        for (&glyph, &ch) in &self.embedded[i].text {
            table.pair(glyph, ch);
        }
        let data = deflate(&table.finish());
        self.pdf.cmap(cmap, &data).filter(Filter::FlateDecode);
        Ok(())
    }
}

/// The resource name of font `i` on a page.
fn font_name(i: usize) -> String {
    format!("F{}", i + 1)
}

/// The six capitals before a subset font's name, different for each font in the
/// file.
fn subset_tag(i: usize) -> String {
    let mut n = i;
    (0..6)
        .map(|_| {
            let c = char::from(b'A' + (n % 26) as u8);
            n /= 26;
            c
        })
        .collect::<String>()
        .chars()
        .rev()
        .collect()
}

/// The font's PostScript name, or its family without spaces, as a PDF name may
/// have it.
fn postscript_name(face: &ttf_parser::Face) -> String {
    let names: Vec<String> = [
        ttf_parser::name_id::POST_SCRIPT_NAME,
        ttf_parser::name_id::FAMILY,
    ]
    .iter()
    .filter_map(|id| {
        face.names()
            .into_iter()
            .filter(|n| n.name_id == *id)
            .find_map(|n| n.to_string())
    })
    .collect();
    let name: String = names
        .first()
        .map(String::as_str)
        .unwrap_or("Font")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    if name.is_empty() {
        "Font".to_owned()
    } else {
        name
    }
}

fn fill(content: &mut Content, rgba: u32) {
    let channel = |shift: u32| ((rgba >> shift) & 0xFF) as f32 / 255.0;
    content.set_fill_rgb(channel(24), channel(16), channel(8));
}

fn deflate(data: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(data, 6)
}

/// A JPEG's width, height and number of colour components, from its frame header.
fn jpeg_header(bytes: &[u8]) -> Option<(u16, u16, u8)> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    while at + 4 <= bytes.len() {
        if bytes[at] != 0xFF {
            return None;
        }
        let marker = bytes[at + 1];
        if marker == 0xFF {
            at += 1;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        let frame = matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if frame {
            let h = bytes.get(at + 5..at + 10)?;
            let height = u16::from_be_bytes([h[0], h[1]]);
            let width = u16::from_be_bytes([h[2], h[3]]);
            return (width > 0 && height > 0).then_some((width, height, h[4]));
        }
        at += 2 + len;
    }
    None
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use sicompass_sdk::ff::Node;

    use super::*;
    use crate::layout::{Page, TEXT_COLOR, lay_out, picture_size};

    fn text(x: f32, y: f32, text: &str) -> Item {
        Item::Text {
            x,
            y,
            size: 12.0,
            family: String::new(),
            bold: false,
            italic: false,
            underline: false,
            color: TEXT_COLOR,
            text: text.to_owned(),
        }
    }

    fn count(pdf: &[u8], what: &str) -> usize {
        pdf.windows(what.len())
            .filter(|w| *w == what.as_bytes())
            .count()
    }

    fn pages(pdf: &[u8]) -> usize {
        count(pdf, "/Type /Page") - count(pdf, "/Type /Pages")
    }

    /// Every stream of the file, inflated where it inflates.
    fn streams(pdf: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let mut rest = pdf;
        while let Some(start) = find(rest, b"stream\n") {
            let body = &rest[start + 7..];
            let Some(end) = find(body, b"\nendstream") else {
                break;
            };
            if let Ok(data) = miniz_oxide::inflate::decompress_to_vec_zlib(&body[..end]) {
                out.push(data);
            }
            rest = &body[end + 10..];
        }
        out
    }

    fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
        hay.windows(needle.len()).position(|w| w == needle)
    }

    fn assert_pdf(pdf: &[u8]) {
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf.trim_ascii_end().ends_with(b"%%EOF"));
    }

    fn doc(paragraphs: &[&str]) -> Node {
        let mut root = crate::doc::new_tree();
        root.children.truncate(1);
        for p in paragraphs {
            root.children.push(Node::new(*p));
        }
        root
    }

    #[test]
    fn a_hand_made_layout_is_a_pdf_with_its_pages_and_a_font() {
        let layout = Layout {
            width: 595.0,
            height: 842.0,
            pages: vec![
                Page {
                    items: vec![
                        Item::Rect {
                            x: 70.0,
                            y: 60.0,
                            w: 50.0,
                            h: 14.0,
                            color: 0xFFF176FF,
                        },
                        text(70.0, 72.0, "Ça déjà été"),
                    ],
                    ..Page::default()
                },
                Page {
                    items: vec![text(70.0, 72.0, "page two €")],
                    ..Page::default()
                },
            ],
        };
        let pdf = write(&layout, &mut FontSet::app_only(), "A <title>").unwrap();
        assert_pdf(&pdf);
        assert_eq!(pages(&pdf), 2);
        assert_eq!(count(&pdf, "/FontFile2"), 1, "one font, embedded once");
        assert!(count(&pdf, "/Identity-H") >= 1);
        assert!(count(&pdf, "/MediaBox [0 0 595 842]") == 2);
        assert!(count(&pdf, "sicompass word processor") == 1);
        // The table back to text knows the accents and the euro.
        let cmaps: Vec<String> = streams(&pdf)
            .into_iter()
            .map(|s| String::from_utf8_lossy(&s).into_owned())
            .filter(|s| s.contains("beginbfchar"))
            .collect();
        assert_eq!(cmaps.len(), 1);
        for hex in ["<00c7>", "<00e9>", "<00e0>", "<20ac>"] {
            assert!(
                cmaps[0].to_lowercase().contains(hex),
                "{hex} in {}",
                cmaps[0]
            );
        }
    }

    #[test]
    fn bold_text_is_its_own_font() {
        let mut bold = text(70.0, 100.0, "bold");
        if let Item::Text {
            bold: b, underline, ..
        } = &mut bold
        {
            *b = true;
            *underline = true;
        }
        let layout = Layout {
            width: 595.0,
            height: 842.0,
            pages: vec![Page {
                items: vec![text(70.0, 72.0, "plain"), bold],
                ..Page::default()
            }],
        };
        let pdf = write(&layout, &mut FontSet::app_only(), "t").unwrap();
        assert_eq!(count(&pdf, "/FontFile2"), 2);
    }

    #[test]
    fn a_laid_out_document_has_as_many_pages_as_the_layout() {
        let mut paragraphs = vec!["<p class=\"title\">Title</p>".to_owned()];
        for i in 0..80 {
            paragraphs.push(format!(
                "<p>Paragraph {i} with <b>bold</b> and <u>underlined</u> words.</p>"
            ));
        }
        let refs: Vec<&str> = paragraphs.iter().map(String::as_str).collect();
        let mut fonts = FontSet::app_only();
        let layout = lay_out(&doc(&refs), Path::new("/"), &mut fonts, &|_: &Path| None);
        assert!(layout.pages.len() > 1);
        let pdf = write(&layout, &mut fonts, "Long").unwrap();
        assert_pdf(&pdf);
        assert_eq!(pages(&pdf), layout.pages.len());
    }

    #[test]
    fn a_picture_is_embedded_once_and_a_missing_one_is_a_grey_box() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("dot.png");
        let mut img = image::RgbaImage::new(4, 3);
        for (i, p) in img.pixels_mut().enumerate() {
            *p = image::Rgba([200, 10, 10, if i == 0 { 0 } else { 255 }]);
        }
        img.save(&png).unwrap();
        let jpg = dir.path().join("dot.jpg");
        image::RgbImage::from_pixel(5, 2, image::Rgb([0, 120, 0]))
            .save(&jpg)
            .unwrap();
        let root = doc(&[
            &crate::doc::Block::picture_of("dot.png", "a dot").to_content(),
            "<p>between</p>",
            &crate::doc::Block::picture_of("dot.png", "the same dot").to_content(),
            &crate::doc::Block::picture_of("dot.jpg", "a green dot").to_content(),
            &crate::doc::Block::picture_of("gone.png", "not there").to_content(),
        ]);
        let mut fonts = FontSet::app_only();
        let layout = lay_out(&root, dir.path(), &mut fonts, &picture_size);
        let pdf = write(&layout, &mut fonts, "Pictures").unwrap();
        assert_pdf(&pdf);
        // The PNG once with its soft mask, the JPEG once as it was.
        assert_eq!(count(&pdf, "/Subtype /Image"), 3);
        assert_eq!(count(&pdf, "/SMask"), 1);
        assert_eq!(count(&pdf, "/DCTDecode"), 1);
        let jpeg = std::fs::read(&jpg).unwrap();
        assert!(
            find(&pdf, &jpeg).is_some(),
            "the JPEG's bytes are in the PDF"
        );
        let page = streams(&pdf)
            .into_iter()
            .map(|s| String::from_utf8_lossy(&s).into_owned())
            .find(|s| s.contains(" Do"))
            .unwrap();
        assert_eq!(page.matches("/Im1 Do").count(), 2);
        assert_eq!(page.matches("/Im2 Do").count(), 1);
        assert!(page.contains("0.8784314 0.8784314 0.8784314 rg"), "{page}");
    }

    #[test]
    fn the_jpeg_header_gives_size_and_components() {
        let mut out = Vec::new();
        image::GrayImage::from_pixel(7, 9, image::Luma([90]))
            .write_to(
                &mut std::io::Cursor::new(&mut out),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        assert_eq!(jpeg_header(&out), Some((7, 9, 1)));
        assert_eq!(jpeg_header(b"\x89PNG"), None);
    }

    #[test]
    fn subset_tags_differ_per_font() {
        assert_eq!(subset_tag(0), "AAAAAA");
        assert_eq!(subset_tag(1), "AAAAAB");
        assert_ne!(subset_tag(26), subset_tag(1));
    }

    /// With the computer's fonts: the document's own face is embedded beside the
    /// app's, which draws what it lacks. Skipped where no font is installed.
    #[test]
    fn a_system_font_is_embedded() {
        let families = sicompass_sdk::fonts::families();
        let Some(family) = families.first() else {
            return;
        };
        let mut fonts = FontSet::new();
        let root = doc(&["<p>Ça déjà été, 10 € and ✓</p>"]);
        let mut root = root;
        root.children[0] = crate::doc::Settings {
            font: family.clone(),
            ..crate::doc::Settings::default()
        }
        .to_header();
        let layout = lay_out(&root, Path::new("/"), &mut fonts, &|_: &Path| None);
        let pdf = write(&layout, &mut fonts, "System").unwrap();
        assert_pdf(&pdf);
        assert_eq!(pages(&pdf), 1);
        assert!(count(&pdf, "/FontFile2") + count(&pdf, "/FontFile3") >= 1);
    }
}
