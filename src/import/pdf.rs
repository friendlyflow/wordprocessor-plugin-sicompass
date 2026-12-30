//! PDF files: their text, as paragraphs.
//!
//! A PDF has no paragraphs, only letters at places on pages. `pdf-extract` gives
//! each letter with its place and size, and this puts them back together: letters
//! on one baseline are a line, lines that run on are a paragraph, a larger size is
//! a heading, and a line starting with a bullet or the next number is a list's
//! item. Its pictures, and whether text is bold, are not read.
//!
//! A page with no text, scanned or drawn, is shown as a picture of the page, which
//! `hayro` draws. It draws the pages for `d` too ([`PdfPages`]), as they look, which
//! the paragraphs do not say.

mod arrange;
mod pages;

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};
pub(crate) use pages::PdfPages;
use pdf_extract::{Document, MediaBox, Object, OutputDev, OutputError, Transform, output_doc_page};

use super::{Format, Imported, Inline, ListItem, Para, Pictures, set_page};
use crate::doc::{Block, Settings};
use crate::page::Pixels;
use crate::styles::{self, ListKind};
use crate::t;

/// The narrowest column lines are broken in, in ems: about thirty letters.
const MIN_COLUMN: f64 = 14.0;

const MM_PER_POINT: f32 = 25.4 / 72.0;

/// The longest side a page is drawn with, in pixels.
const DRAWN_SIDE: f32 = 1600.0;

/// The document in `path`, and its pages. Those have no paragraph yet
/// ([`PdfPages::starting_with`]).
pub(super) fn read(path: &Path, pictures: &mut Pictures) -> Result<(Imported, PdfPages), String> {
    let bytes = Arc::new(std::fs::read(path).map_err(|e| e.to_string())?);
    let (mut pages, placed, media, broken) = match text_of(&bytes) {
        Ok((pages, placed, media)) => (pages, placed, media, None),
        Err(err) => (Vec::new(), HashMap::new(), None, Some(err)),
    };
    drop_running_lines(&mut pages);

    // A page with no text (a scan, a drawing), or whose text did not all read, is
    // shown as it looks.
    let wanted: Vec<u32> = pages
        .iter()
        .filter(|(_, lines, whole)| lines.is_empty() || !whole)
        .map(|(number, _, _)| *number)
        .collect();
    let mut drawn = HashMap::new();
    let mut size = media;
    if broken.is_some() || !wanted.is_empty() {
        match draw(&bytes, (broken.is_none()).then_some(&wanted[..])) {
            Ok(found) => {
                size = size.or(found.size);
                if broken.is_some() {
                    pages = (1..=found.pages).map(|n| (n, Vec::new(), true)).collect();
                }
                for (number, png) in found.drawn {
                    let src = pictures.keep(&format!("page-{number}.png"), &png)?;
                    drawn.insert(number, src);
                }
            }
            Err(err) => {
                if let Some(broken) = broken {
                    return Err(err.unwrap_or(broken));
                }
            }
        }
    }
    if drawn.is_empty() && pages.iter().all(|(_, lines, _)| lines.is_empty()) {
        return Err(t("wordprocessor-error-pdf-empty", &[]));
    }

    let mut settings = Settings::default();
    if let Some((width, height)) = size {
        let left = pages
            .iter()
            .flat_map(|(_, lines, _)| lines)
            .map(|l| l.x)
            .reduce(f64::min)
            // Nothing but pictures of pages, which have their margins in them.
            .unwrap_or(0.0);
        let margin = left.clamp(0.0, width / 4.0);
        set_page(
            &mut settings,
            width as f32 * MM_PER_POINT,
            height as f32 * MM_PER_POINT,
            margin as f32 * MM_PER_POINT,
        );
    }
    let texts = paragraphs(&pages, &drawn);
    let shown = PdfPages::new(&pages, placed, &texts);
    Ok((
        Imported {
            settings,
            paras: with_lists(texts),
        },
        shown,
    ))
}

/// The lines of every page, what stands where on each, and the first page's size in
/// points.
#[allow(clippy::type_complexity)]
fn text_of(bytes: &[u8]) -> Result<(Pages, HashMap<u32, Vec<Placed>>, Option<(f64, f64)>), String> {
    // The parser panics on what it does not expect, which must not take the word
    // processor with it.
    let mut pdf = catch_unwind(|| Document::load_mem(bytes))
        .map_err(|_| "it is not a PDF that can be read".to_owned())?
        .map_err(|e| e.to_string())?;
    if pdf.is_encrypted() {
        pdf.decrypt("").map_err(|e| e.to_string())?;
    }
    // pdf-extract panics on a FontAwesome font that says what its icons mean, which
    // it knows by this name only.
    for object in pdf.objects.values_mut() {
        if let Ok(font) = object.as_dict_mut()
            && font
                .get(b"BaseFont")
                .and_then(|name| name.as_name())
                .is_ok_and(|name| String::from_utf8_lossy(name).contains("FontAwesome"))
        {
            font.set("BaseFont", Object::Name(b"Icons".to_vec()));
        }
    }
    let numbers: Vec<u32> = pdf.get_pages().into_keys().collect();
    let read = at_once(&numbers, |number| {
        let mut page = Page::default();
        let done = catch_unwind(AssertUnwindSafe(|| {
            output_doc_page(&pdf, &mut page, number)
        }));
        let whole = matches!(done, Ok(Ok(())));
        let (lines, placed) = page.lines();
        (page.size(), lines, placed, whole)
    });
    let media = read.iter().find_map(|(_, (media, ..))| *media);
    let mut pages = Vec::with_capacity(read.len());
    let mut places = HashMap::with_capacity(read.len());
    for (number, (_, lines, placed, whole)) in read {
        pages.push((number, lines, whole));
        places.insert(number, placed);
    }
    Ok((pages, places, media))
}

/// `work` done for each of `pages`, several at a time, as the app waits for all of
/// it. In the order of `pages`.
fn at_once<T: Send>(pages: &[u32], work: impl Fn(u32) -> T + Sync) -> Vec<(u32, T)> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(1, 8)
        .min(pages.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&number) = pages.get(at) else { break };
                    let result = work(number);
                    done.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((at, number, result));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_by_key(|(at, _, _)| *at);
    done.into_iter().map(|(_, number, r)| (number, r)).collect()
}

/// Pages as pictures.
struct Drawn {
    /// How many pages the PDF has.
    pages: u32,
    /// The first one's size, in points.
    size: Option<(f64, f64)>,
    /// The pages drawn, as PNG files. A blank page is none.
    drawn: Vec<(u32, Vec<u8>)>,
}

/// Draw the pages `wanted` (counted from 1), or all. An error is the reason when it is known.
fn draw(bytes: &Arc<Vec<u8>>, wanted: Option<&[u32]>) -> Result<Drawn, Option<String>> {
    let pdf = catch_unwind(|| Pdf::new(bytes.clone()))
        .map_err(|_| None)?
        .map_err(|e| {
            matches!(e, LoadPdfError::Decryption(_))
                .then(|| t("wordprocessor-error-pdf-password", &[]))
        })?;
    let count = pdf.pages().len() as u32;
    let wanted: Vec<u32> = match wanted {
        Some(wanted) => wanted.iter().copied().filter(|n| *n <= count).collect(),
        None => (1..=count).collect(),
    };
    let drawn = at_once(&wanted, |number| {
        catch_unwind(AssertUnwindSafe(|| draw_page(&pdf, number)))
            .ok()
            .flatten()
    })
    .into_iter()
    .filter_map(|(number, png)| Some((number, png?)))
    .collect();
    let size = pdf.pages().first().map(|page| {
        let (width, height) = page.render_dimensions();
        (f64::from(width), f64::from(height))
    });
    Ok(Drawn {
        pages: count,
        size,
        drawn,
    })
}

/// One page as a PNG file, `None` when there is nothing on it.
fn draw_page(pdf: &Pdf, number: u32) -> Option<Vec<u8>> {
    let (width, height, pixels) = render(pdf, number, DRAWN_SIDE)?;
    let rgb: Vec<u8> = pixels.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive)
        .write_image(&rgb, width, height, ExtendedColorType::Rgb8)
        .ok()?;
    Some(png)
}

/// One page as pixels, its longest side `side` of them, `None` when there is nothing
/// on it.
fn render(pdf: &Pdf, number: u32, side: f32) -> Option<Pixels> {
    let page = pdf.pages().get(number as usize - 1)?;
    let (width, height) = page.render_dimensions();
    let scale = side / width.max(height);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let pixels = hayro::render(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    // On white, so nothing is see-through.
    let rgba = pixels.data_as_u8_slice();
    if rgba.iter().all(|v| *v > 250) {
        return None;
    }
    let (width, height) = (u32::from(pixels.width()), u32::from(pixels.height()));
    Some((width, height, rgba.to_vec()))
}

/// A letter (or a few, a ligature) as the page shows it: where it starts and ends
/// along its line, its baseline (up is more) and its size, in points.
#[derive(Debug, Clone)]
struct Glyph {
    x: f64,
    end: f64,
    y: f64,
    size: f64,
    text: String,
}

/// The letters of one page, by the way they run: 0 across, 1 up, 2 upside down,
/// 3 down.
#[derive(Default)]
struct Page {
    glyphs: [Vec<Glyph>; 4],
    media: Option<MediaBox>,
}

/// Text where it stands on its page: from the left, and its baseline from the top,
/// in points, the page the way up it is read.
#[derive(Debug, Clone, PartialEq)]
struct Placed {
    x: f32,
    y: f32,
    width: f32,
    size: f32,
    text: String,
}

impl OutputDev for Page {
    fn begin_page(
        &mut self,
        _number: u32,
        media: &MediaBox,
        _art: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), OutputError> {
        self.media = Some(*media);
        Ok(())
    }

    fn end_page(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn output_character(
        &mut self,
        at: &Transform,
        width: f64,
        spacing: f64,
        font_size: f64,
        text: &str,
    ) -> Result<(), OutputError> {
        let (turn, x, y) = match (at.m11, at.m12) {
            (a, b) if a.abs() >= b.abs() && a >= 0.0 => (0, at.m31, at.m32),
            (a, b) if a.abs() >= b.abs() => (2, -at.m31, -at.m32),
            (_, b) if b > 0.0 => (1, at.m32, -at.m31),
            _ => (3, -at.m32, at.m31),
        };
        let across = at.m11.hypot(at.m12);
        let size = (font_size * at.m21.hypot(at.m22)).abs();
        let text = clean(text);
        if !text.is_empty() && size > 0.0 && x.is_finite() && y.is_finite() {
            self.glyphs[turn].push(Glyph {
                x,
                end: x + (width * font_size + spacing) * across,
                y,
                size,
                text,
            });
        }
        Ok(())
    }

    fn begin_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn end_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn end_line(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
}

impl Page {
    /// Width and height, in points.
    fn size(&self) -> Option<(f64, f64)> {
        self.media.map(|m| (m.urx - m.llx, m.ury - m.lly))
    }

    /// Its lines in the order they are read ([`arrange`]), and where each piece of
    /// them stands. Text that runs another way than most of the page (a stamp in the
    /// margin) is left out.
    fn lines(&mut self) -> (Vec<Line>, Vec<Placed>) {
        let (turn, glyphs) = std::mem::take(&mut self.glyphs)
            .into_iter()
            .enumerate()
            .rev()
            .max_by_key(|(_, g)| g.len())
            .expect("four ways");
        let mut lines: Vec<Vec<Glyph>> = Vec::new();
        for glyph in glyphs {
            let on_line = lines
                .last()
                .and_then(|line| line.last())
                .is_some_and(|last| {
                    let first = &lines[lines.len() - 1][0];
                    let off = (first.y - glyph.y).abs() / first.size.max(glyph.size);
                    // A raised or lowered letter is on the line too. Small text under a
                    // large title is not: it goes back.
                    off < 0.1 || (off < 0.5 && glyph.x > last.x - last.size)
                });
            match lines.last_mut() {
                Some(line) if on_line => line.push(glyph),
                _ => lines.push(vec![glyph]),
            }
        }
        let (lines, pieces) = arrange::arrange(lines);
        // The page's top left, turned as its letters are (`output_character`).
        let (left, top) = self.media.map_or((0.0, 0.0), |m| match turn {
            0 => (m.llx, m.ury),
            1 => (m.lly, -m.llx),
            2 => (-m.urx, -m.lly),
            _ => (-m.ury, m.urx),
        });
        let placed = pieces
            .into_iter()
            .map(|l| Placed {
                x: (l.x - left) as f32,
                y: (top - l.y) as f32,
                width: (l.end - l.x) as f32,
                size: l.size as f32,
                text: l.text,
            })
            .collect();
        (lines, placed)
    }
}

/// A letter's text without what only the PDF needs: ligatures as their letters,
/// a symbol font's bullet as a bullet and an icon font's tick and cross as those, no control characters or soft hyphens.
fn clean(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{F0B7}' => out.push('•'),
            '\u{F0A7}' => out.push('▪'),
            '\u{F00C}' => out.push('✓'),
            '\u{F00D}' => out.push('✗'),
            '\u{AD}' | '\u{200B}' | '\u{FEFF}' => {}
            c if c.is_whitespace() => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// One line of a page.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    x: f64,
    end: f64,
    y: f64,
    /// The size most of it is in.
    size: f64,
    text: String,
    /// Where its first word ends, and its second starts.
    first_end: f64,
    second: Option<f64>,
    /// It is a paragraph already, put together by [`arrange`].
    alone: bool,
}

impl Line {
    fn of(mut glyphs: Vec<Glyph>) -> Option<Line> {
        glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
        // Bold made by writing a letter twice.
        glyphs.dedup_by(|b, a| a.text == b.text && (b.x - a.x).abs() < 0.1 * a.size);
        let y = glyphs.iter().max_by(|a, b| a.size.total_cmp(&b.size))?.y;
        let mut words: Vec<(f64, f64, String)> = Vec::new();
        let mut open = false;
        for g in &glyphs {
            if g.text.trim().is_empty() {
                open = false;
                continue;
            }
            match words.last_mut() {
                Some((_, end, word)) if open && g.x - *end <= 0.15 * g.size => {
                    word.push_str(&g.text);
                    *end = g.end;
                }
                _ => words.push((g.x, g.end, g.text.clone())),
            }
            open = !g.text.ends_with(' ');
        }
        let (x, first_end) = words.first().map(|w| (w.0, w.1))?;
        let sizes = glyphs
            .iter()
            .filter(|g| !g.text.trim().is_empty())
            .map(|g| (g.size, g.text.len()));
        Some(Line {
            x,
            end: words.last()?.1,
            y,
            size: most_common(sizes)?,
            first_end,
            second: words.get(1).map(|w| w.0),
            alone: false,
            text: words
                .iter()
                .map(|w| w.2.trim())
                .collect::<Vec<_>>()
                .join(" "),
        })
    }
}

/// The size with the most text, to a tenth of a point.
fn most_common(sizes: impl Iterator<Item = (f64, usize)>) -> Option<f64> {
    let mut count: HashMap<i64, usize> = HashMap::new();
    for (size, letters) in sizes {
        *count.entry((size * 10.0).round() as i64).or_default() += letters;
    }
    count
        .into_iter()
        .max_by_key(|&(size, letters)| (letters, size))
        .map(|(size, _)| size as f64 / 10.0)
}

type Pages = Vec<(u32, Vec<Line>, bool)>;

/// Take out the headers and footers: a page's highest or lowest line that is, but
/// for its numbers, on at least a third of the pages, as left and right pages can have
/// their own, and on three.
fn drop_running_lines(pages: &mut Pages) {
    let shape = |line: &Line| -> (String, i64) {
        let text = line
            .text
            .split(|c: char| c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("#");
        (text, (line.y / 3.0).round() as i64)
    };
    let edges = |lines: &[Line]| -> Vec<usize> {
        let by_height = |a: &usize, b: &usize| lines[*a].y.total_cmp(&lines[*b].y);
        let mut found: Vec<usize> = (0..lines.len()).max_by(by_height).into_iter().collect();
        found.extend((0..lines.len()).min_by(by_height));
        found.dedup();
        found
    };
    let mut seen: HashMap<(String, i64), usize> = HashMap::new();
    for (_, lines, _) in pages.iter() {
        for i in edges(lines) {
            *seen.entry(shape(&lines[i])).or_default() += 1;
        }
    }
    let enough = pages.len().div_ceil(3).max(3);
    for (_, lines, _) in pages.iter_mut() {
        let mut out = edges(lines);
        out.retain(|&i| seen[&shape(&lines[i])] >= enough);
        out.sort_unstable();
        for i in out.into_iter().rev() {
            lines.remove(i);
        }
    }
}

/// A paragraph put together from its lines.
#[derive(Debug, Clone, PartialEq)]
struct Text {
    text: String,
    x: f64,
    /// Its size as a share of the document's.
    share: f64,
    size: f64,
    /// The page it starts on.
    page: u32,
    /// It is a picture of a page, at this `src`, and `text` describes it.
    picture: Option<String>,
}

/// The bullets a line can start with.
const BULLETS: &[&str] = &["•", "◦", "▪", "‣", "·", "●", "○", "■", "-", "✓", "✗"];
/// Those that say something themselves, which an item keeps.
const TELLING: &[&str] = &["✓", "✗"];

/// Whether `word` can be a list's marker: a bullet, or a number or letters with a
/// full stop or bracket.
fn is_marker(word: &str) -> bool {
    BULLETS.contains(&word)
        || word.strip_suffix(['.', ')']).is_some_and(|n| {
            !n.is_empty()
                && n.len() <= 4
                && (n.chars().all(|c| c.is_ascii_digit())
                    || n.chars().all(|c| c.is_ascii_lowercase()))
        })
}

fn first_word(text: &str) -> &str {
    text.split(' ').next().unwrap_or_default()
}

/// `drawn` has the `src` of the picture of each page that has one.
fn paragraphs(pages: &Pages, drawn: &HashMap<u32, String>) -> Vec<Text> {
    let all = || pages.iter().flat_map(|(_, lines, _)| lines);
    let body = most_common(all().map(|l| (l.size, l.text.len()))).unwrap_or(11.0);
    // How far apart lines of one paragraph are, in their size: the lower quarter
    // of what is found, as the space between paragraphs is found too.
    let mut gaps: Vec<f64> = pages
        .iter()
        .flat_map(|(_, lines, _)| lines.windows(2))
        .map(|w| (w[0].y - w[1].y) / w[0].size)
        .filter(|gap| (0.8..3.0).contains(gap))
        .collect();
    gaps.sort_by(f64::total_cmp);
    let spacing = gaps.get(gaps.len() / 4).copied().unwrap_or(1.2);

    let mut out: Vec<Text> = Vec::new();
    // The line before, where its column ends, whether it starts its paragraph, and
    // where the paragraph's next line is expected.
    let mut before: Option<(Line, f64, bool, f64)> = None;
    for (number, lines, whole) in pages {
        for line in lines {
            let column = lines
                .iter()
                .filter(|l| (l.x - line.x).abs() < 3.0 * line.size)
                .map(|l| l.end)
                .fold(line.end, f64::max);
            let sentence = out
                .last()
                .is_some_and(|text| arrange::in_sentence(&text.text, &line.text));
            let goes_on = before.as_ref().is_some_and(|(last, column, first, next)| {
                goes_on(last, *column, *first, *next, line, spacing, body, sentence)
            });
            match out.last_mut() {
                Some(text) if goes_on => join(&mut text.text, &line.text),
                _ => out.push(Text {
                    text: line.text.clone(),
                    x: line.x,
                    share: line.size / body,
                    size: line.size,
                    page: *number,
                    picture: None,
                }),
            }
            // An item's next lines are under its text, not its marker.
            let next = match line.second {
                Some(second)
                    if !goes_on && (starts_item(line) || is_marker(first_word(&line.text))) =>
                {
                    second
                }
                _ => line.x,
            };
            before = Some((line.clone(), column, !goes_on, next));
        }
        let picture = drawn.get(number).cloned();
        if picture.is_some() || !whole {
            let key = match picture {
                Some(_) => "wordprocessor-pdf-page-picture",
                None => "wordprocessor-pdf-page-unread",
            };
            out.push(Text {
                text: t(key, &[("page", number.to_string())]),
                x: 0.0,
                share: 1.0,
                size: body,
                page: *number,
                picture,
            });
            before = None;
        }
    }
    out
}

/// Whether `line` is the next line of the paragraph that `last` is in. `sentence`:
/// it goes on in that paragraph's sentence.
#[allow(clippy::too_many_arguments)]
fn goes_on(
    last: &Line,
    column: f64,
    first: bool,
    expected: f64,
    line: &Line,
    spacing: f64,
    body: f64,
    sentence: bool,
) -> bool {
    let em = last.size;
    if last.alone || line.alone {
        return false;
    }
    if (line.size - em).abs() > 0.08 * em || starts_item(line) {
        return false;
    }
    let gap = (last.y - line.y) / em;
    // A heading of two lines, often centred.
    if em > 1.08 * body {
        return gap > 0.0 && gap < 1.6;
    }
    // Had the next word fitted, the line would have had it: it ended there. Where
    // every line is short, none of them shows where the column ends.
    let fitted = last.end + em + (line.first_end - line.x) < column;
    let leader = has_leader(&last.text);
    let ended = column - last.x < MIN_COLUMN * em || fitted || leader;
    if ended && !is_broken(&last.text, &line.text) && (leader || !sentence || gap <= 0.0) {
        return false;
    }
    if gap <= 0.0 || gap > 3.0 * spacing {
        // The next column or page: it goes on in the middle of a sentence.
        return !last.text.ends_with(['.', '!', '?', ':']);
    }
    if gap > 1.25 * spacing {
        return false;
    }
    let shift = line.x - expected;
    // A marker left of the item's text is the next item's.
    if shift < -0.8 * em && line.second.is_some() && is_marker(first_word(&line.text)) {
        return false;
    }
    // Further in is a new paragraph's first line. Further out follows one.
    shift < 0.8 * em && (first || shift > -0.8 * em)
}

/// A line that can only be a new item: a bullet and text. Word's second bullet is a
/// letter o, with more room after it than a word has.
fn starts_item(line: &Line) -> bool {
    let word = first_word(&line.text);
    line.second.is_some_and(|second| {
        (word != "-" && BULLETS.contains(&word))
            || (word == "o" && second - line.first_end > 0.6 * line.size)
    })
}

/// A word broken over the end of `text` and the start of `next`.
fn is_broken(text: &str, next: &str) -> bool {
    text.strip_suffix('-')
        .is_some_and(|t| t.ends_with(char::is_lowercase))
        && next.starts_with(char::is_lowercase)
}

/// A line of a table of contents, dots leading to its page number.
fn has_leader(text: &str) -> bool {
    text.contains(". . . ") || text.contains("....")
}

/// The words after a hyphen that stands for the rest of a word: "vlees- en
/// visresten", "Vor- und Nachname".
const HANGING: &[&str] = &[
    "en", "of", "and", "or", "und", "oder", "et", "ou", "to", "tot", "bis",
];

/// `text` with the dots that lead to a page number as one sign, not a row of them.
fn without_leader(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for word in text.split(' ') {
        let dots = word.chars().all(|c| c == '.') && !word.is_empty();
        match out.last() {
            Some(&"…") if dots => {}
            Some(&".") if word == "." => {
                out.pop();
                out.push("…");
            }
            _ if dots && word.len() > 3 => out.push("…"),
            _ => out.push(word),
        }
    }
    out.join(" ")
}

/// Put `next` after `text`, a word broken over the two made whole.
fn join(text: &mut String, next: &str) {
    if is_broken(text, next) && !HANGING.contains(&first_word(next)) {
        text.pop();
    } else {
        text.push(' ');
    }
    text.push_str(next);
}

/// The paragraphs in their styles, those that start with a marker as items.
fn with_lists(texts: Vec<Text>) -> Vec<Para> {
    let mut out = Vec::new();
    let mut titled = false;
    let mut i = 0;
    while i < texts.len() {
        let items = list_at(&texts[i..]);
        if items.is_empty() {
            out.push(Para::new(
                block(&texts[i], &texts[i].text, &mut titled),
                None,
            ));
            i += 1;
            continue;
        }
        for (item, text) in items.iter().zip(&texts[i..]) {
            let words = match text.text.split_once(' ') {
                Some((mark, _)) if TELLING.contains(&mark) => &text.text,
                Some((_, rest)) => rest,
                None => "",
            };
            out.push(Para::new(block(text, words, &mut titled), Some(*item)));
        }
        i += items.len();
    }
    out
}

/// The list at the start of `texts`: its items, none when it is no list. The word
/// processor counts from one itself, so a number is only an item's when it is the
/// one it would give, and a 1 with no 2 is a numbered heading or a sentence.
fn list_at(texts: &[Text]) -> Vec<ListItem> {
    // Each open level: where its markers are, whether they are numbers, and how
    // many there have been.
    let mut levels: Vec<(f64, bool, usize)> = Vec::new();
    let mut out: Vec<ListItem> = Vec::new();
    for text in texts {
        let word = first_word(&text.text);
        // Word's second bullet is a letter o, which only counts inside a list.
        let bullet = BULLETS.contains(&word) || (word == "o" && !out.is_empty());
        if text.share > 1.08 || word.len() == text.text.len() || !(bullet || is_marker(word)) {
            break;
        }
        let em = text.size;
        let mut open = levels.clone();
        while open.len() > 1 && open.last().is_some_and(|l| text.x < l.0 - 0.5 * em) {
            open.pop();
        }
        let numbered = !bullet;
        let deeper = open.last().is_none_or(|l| text.x > l.0 + 0.5 * em);
        if deeper {
            open.push((text.x, numbered, 0));
        }
        let level = open.len() - 1;
        let last = open.last_mut().expect("one is open");
        if last.1 != numbered {
            break;
        }
        if numbered {
            let word = word.replace(')', ".");
            let digits = format!("{}.", last.2 + 1);
            let named = level > 0
                && (0..3).any(|depth| styles::marker(ListKind::Numbers, depth, last.2) == word);
            if word != digits && !named {
                break;
            }
        }
        last.2 += 1;
        levels = open;
        out.push(ListItem {
            level,
            numbered,
            number: None,
        });
    }
    let top = out.iter().filter(|i| i.level == 0).count();
    if out.first().is_some_and(|i| i.numbered) && top < 2 {
        out.clear();
    }
    out
}

/// The block of a paragraph, its style from its size.
fn block(from: &Text, text: &str, titled: &mut bool) -> Block {
    if let Some(src) = &from.picture {
        let mut block = Block::picture_of(src, text);
        block.remove_class(styles::DEFAULT_PICTURE_SIZE);
        block.add_class("full");
        return block;
    }
    let mut block = Block::default();
    let short = text.chars().count() <= 300;
    match from.share {
        s if s >= 1.95 && short && !*titled => {
            *titled = true;
            block.add_class("title");
        }
        s if s >= 1.5 && short => block.tag = "h1".to_owned(),
        s if s >= 1.25 && short => block.tag = "h2".to_owned(),
        s if s >= 1.1 && short => block.tag = "h3".to_owned(),
        s if s <= 0.9 => block.add_class("small"),
        _ => {}
    }
    let mut inline = Inline::default();
    if has_leader(text) {
        inline.push(&Format::default(), &without_leader(text));
    } else {
        inline.push(&Format::default(), text);
    }
    block.inline = inline.take();
    block
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of `text` at `x`, 10 points in size with 12 between them, each letter
    /// 5 wide.
    fn lines(rows: &[(f64, &str)]) -> Vec<Line> {
        rows.iter()
            .enumerate()
            .filter_map(|(i, (x, text))| {
                let glyphs = text
                    .chars()
                    .enumerate()
                    .map(|(n, c)| Glyph {
                        x: x + 5.0 * n as f64,
                        end: x + 5.0 * (n + 1) as f64,
                        y: 700.0 - 12.0 * i as f64,
                        size: 10.0,
                        text: c.to_string(),
                    })
                    .collect();
                Line::of(glyphs)
            })
            .collect()
    }

    fn read_lines(rows: &[(f64, &str)]) -> Vec<String> {
        paragraphs(&vec![(1, lines(rows), true)], &HashMap::new())
            .into_iter()
            .map(|t| t.text)
            .collect()
    }

    #[test]
    fn a_word_broken_over_two_lines_is_whole_again() {
        assert_eq!(
            read_lines(&[
                (50.0, "This is a line as long as the column, improv-"),
                (50.0, "ing on it, and this one is short."),
                (50.0, "The next paragraph."),
            ]),
            [
                "This is a line as long as the column, improving on it, and this one is short.",
                "The next paragraph.",
            ]
        );
    }

    #[test]
    fn a_hyphen_that_stands_for_a_word_stays() {
        let mut text = "resten van vlees-".to_owned();
        join(&mut text, "en visresten");
        assert_eq!(text, "resten van vlees- en visresten");
    }

    #[test]
    fn the_lines_of_a_contents_page_stay_apart() {
        let rows = [
            (50.0, "1.1 The first . . . . . . . . . . . . . . . 4"),
            (50.0, "1.2 The second . . . . . . . . . . . . . . 5"),
        ];
        assert_eq!(read_lines(&rows), [rows[0].1, rows[1].1]);
        assert_eq!(without_leader(rows[0].1), "1.1 The first … 4");
        assert_eq!(without_leader("Goal ........... 3"), "Goal … 3");
        assert_eq!(without_leader("Wait... what"), "Wait... what");
    }

    #[test]
    fn a_line_further_in_starts_a_paragraph() {
        assert_eq!(
            read_lines(&[
                (50.0, "This line is about as long as the column is ok"),
                (65.0, "And this one is further in, so it is a new"),
                (50.0, "paragraph."),
            ])
            .len(),
            2
        );
    }

    #[test]
    fn letters_apart_are_words_and_ligatures_are_letters() {
        let glyph = |x: f64, text: &str| Glyph {
            x,
            end: x + 5.0,
            y: 0.0,
            size: 10.0,
            text: clean(text),
        };
        // No spaces in the file, only room, as TeX writes it.
        let line = Line::of(vec![
            glyph(0.0, "o"),
            glyph(5.0, "\u{FB01}"),
            glyph(13.0, "x"),
        ])
        .unwrap();
        assert_eq!(line.text, "ofi x");
        assert_eq!(line.second, Some(13.0));
    }

    #[test]
    fn a_header_on_every_page_is_left_out() {
        let mut pages: Pages = (1..=4)
            .map(|n| {
                let page = format!("Page {n} of 4");
                let text = format!("Text {}", ["a", "b", "c", "d"][n as usize - 1]);
                (n, lines(&[(50.0, &page), (50.0, &text)]), true)
            })
            .collect();
        drop_running_lines(&mut pages);
        for (_, lines, _) in &pages {
            assert_eq!(lines.len(), 1);
            assert!(lines[0].text.starts_with("Text"));
        }
    }

    #[test]
    fn a_number_out_of_order_is_text_not_an_item() {
        let texts = |rows: &[&str]| -> Vec<Text> {
            rows.iter()
                .map(|text| Text {
                    text: (*text).to_owned(),
                    x: 50.0,
                    share: 1.0,
                    size: 10.0,
                    page: 1,
                    picture: None,
                })
                .collect()
        };
        assert_eq!(list_at(&texts(&["1. a", "2. b", "4. c"])).len(), 2);
        assert!(list_at(&texts(&["1. Introduction", "Text"])).is_empty());
        assert!(list_at(&texts(&["5. a", "6. b"])).is_empty());
        assert_eq!(list_at(&texts(&["• a", "o b"])).len(), 2);
        // A tick is a bullet that is kept, as it says something.
        let ticked = with_lists(texts(&["✓ a", "✗ b"]));
        assert!(ticked.iter().all(|p| p.list.is_some()));
        assert!(ticked[1].block.inline.contains("✗ b"));
        assert!(list_at(&texts(&["o a"])).is_empty());
    }
}
