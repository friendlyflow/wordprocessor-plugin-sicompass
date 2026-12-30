//! The page on `d`: one page of the [`Layout`] at a time, on a canvas the shape of
//! the paper.
//!
//! The canvas is the page's size in points (`CanvasSize::Fit`), so an item is drawn
//! where the layout put it, and the app scales the whole to the window. Text is
//! [`CanvasOp::StyledText`], which the app draws in the same face the layout
//! measured with. Pictures are sent once, as the canvas opens, made smaller when
//! they are larger than a page needs.
//!
//! Up and Down, PageUp and PageDown, Home and End, and the wheel turn the pages.
//! Escape and Enter leave, onto the paragraph the page starts with.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sicompass_sdk::DashboardKeysym as K;
use sicompass_sdk::canvas::{
    CanvasEvent, CanvasFrame, CanvasInput, CanvasOp, CanvasSize, CanvasSpec, Sprite, SpriteSource,
    TextAlign,
};
use sicompass_sdk::dashboard::DashboardMouseKind;

use crate::layout::{Item, Layout};
use crate::localize;

/// The longest side a picture is sent at, in pixels: sharp on a page that fills a
/// large screen, and small enough to send quickly.
pub const PICTURE_SIDE: u32 = 1600;
/// The most pictures a canvas takes (`canvas::MAX_SPRITES`).
const MAX_PICTURES: usize = 256;
/// The most bytes of pictures a canvas takes. They go to the app in one message, and
/// one over `plugin_ipc::MAX_MESSAGE_BYTES` (64 MiB) ends the plugin.
pub const PICTURE_BYTES: usize = 60 << 20;
/// The paper.
const PAPER: u32 = 0xFFFFFFFF;
/// What stands where a picture could not be read.
const MISSING: u32 = 0xE0E0E0FF;
const MISSING_TEXT: u32 = 0x616161FF;

/// A picture's width, height and RGBA pixels, rows top down.
pub type Pixels = (u32, u32, Vec<u8>);

/// The page view: the layout, the page shown, and the pictures sent.
pub struct PageView {
    pub layout: Layout,
    pub page: usize,
    /// The sprite of each picture, by its path. A picture that could not be read
    /// has none.
    sprites: HashMap<PathBuf, u16>,
    /// The pictures, until [`PageView::spec`] sends them.
    pending: Vec<Sprite>,
    /// What the canvas is, said as it opens.
    title: String,
}

/// What a frame asks of the plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Nothing,
    /// Leave, onto the paragraph the page shown starts with.
    Leave,
}

impl PageView {
    /// A view of `layout` on page `page`, its pictures read with `load`.
    pub fn new(
        layout: Layout,
        page: usize,
        title: String,
        load: &dyn Fn(&Path) -> Option<Pixels>,
    ) -> PageView {
        let page = page.min(layout.pages.len().saturating_sub(1));
        let mut sprites = HashMap::new();
        let mut pending = Vec::new();
        let mut room = PICTURE_BYTES;
        for item in layout.pages.iter().flat_map(|p| &p.items) {
            let Item::Image { src, .. } = item else {
                continue;
            };
            if sprites.contains_key(src) || pending.len() >= MAX_PICTURES {
                continue;
            }
            let Some((width, height, pixels)) = load(src) else {
                continue;
            };
            // One there is no room for shows its description, as a missing one.
            let Some(left) = room.checked_sub(pixels.len()) else {
                continue;
            };
            room = left;
            let id = pending.len() as u16;
            sprites.insert(src.clone(), id);
            pending.push(Sprite {
                id,
                source: SpriteSource::Rgba {
                    width,
                    height,
                    pixels,
                },
            });
        }
        PageView {
            layout,
            page,
            sprites,
            pending,
            title,
        }
    }

    pub fn pages(&self) -> usize {
        self.layout.pages.len().max(1)
    }

    /// The canvas, its pictures with it (only the first time).
    pub fn spec(&mut self) -> CanvasSpec {
        CanvasSpec {
            size: CanvasSize::Fit {
                width: self.layout.width,
                height: self.layout.height,
            },
            sprites: std::mem::take(&mut self.pending),
            sounds: Vec::new(),
            smooth: true,
            description: format!("{}. {}", self.title, self.description()),
        }
    }

    /// What the screen reader finds: which page, and what it says.
    pub fn description(&self) -> String {
        let mut args = localize::Args::new();
        args.set("page", self.page + 1);
        args.set("pages", self.pages());
        let head = localize::t_args("wordprocessor-page-of", &args);
        match self.layout.pages.get(self.page).map(|p| p.text.trim()) {
            Some(text) if !text.is_empty() => format!("{head}. {text}"),
            _ => head,
        }
    }

    /// Go to page `to`, kept within the document. Whether it moved.
    pub fn turn_to(&mut self, to: usize) -> bool {
        let to = to.min(self.pages() - 1);
        let moved = to != self.page;
        self.page = to;
        moved
    }

    fn turn_by(&mut self, by: isize) -> bool {
        self.turn_to(self.page.saturating_add_signed(by))
    }

    /// The paragraph the page shown starts with, as its node path.
    pub fn first(&self) -> Option<Vec<usize>> {
        self.layout
            .pages
            .get(self.page)
            .and_then(|p| p.first.clone())
    }

    /// One frame: the input's keys and wheel turn pages, then the page is drawn.
    pub fn frame(&mut self, input: &CanvasInput) -> (CanvasFrame, Asked) {
        let mut asked = Asked::Nothing;
        let mut turned = false;
        for event in &input.events {
            match *event {
                CanvasEvent::KeyDown { key, ctrl, .. } => match key {
                    K::Down | K::PageDown | K::Right | K::Char(' ') => turned |= self.turn_by(1),
                    K::Up | K::PageUp | K::Left => turned |= self.turn_by(-1),
                    K::Char('j') if !ctrl => turned |= self.turn_by(1),
                    K::Char('k') if !ctrl => turned |= self.turn_by(-1),
                    K::Home => turned |= self.turn_to(0),
                    K::End => turned |= self.turn_to(usize::MAX),
                    K::Escape | K::Enter => asked = Asked::Leave,
                    _ => {}
                },
                CanvasEvent::Mouse { kind, .. } => match kind {
                    DashboardMouseKind::WheelDown => turned |= self.turn_by(1),
                    DashboardMouseKind::WheelUp => turned |= self.turn_by(-1),
                    _ => {}
                },
                _ => {}
            }
        }
        let mut frame = self.draw();
        if turned {
            frame.announce = Some(self.description());
        }
        frame.description = Some(self.description());
        frame.idle = true;
        frame.leave = asked == Asked::Leave;
        (frame, asked)
    }

    /// The page shown, as canvas ops.
    pub fn draw(&self) -> CanvasFrame {
        let mut frame = CanvasFrame::default();
        frame.clear(PAPER);
        let Some(page) = self.layout.pages.get(self.page) else {
            return frame;
        };
        for item in &page.items {
            match item {
                Item::Rect { x, y, w, h, color } => {
                    frame.rect(*x, *y, *w, *h, *color);
                }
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
                    frame.ops.push(CanvasOp::StyledText {
                        x: *x,
                        y: *y,
                        size: *size,
                        color: *color,
                        text: text.clone(),
                        align: TextAlign::Left,
                        font: family.clone(),
                        bold: *bold,
                        italic: *italic,
                        underline: *underline,
                    });
                }
                Item::Image {
                    x,
                    y,
                    w,
                    h,
                    src,
                    alt,
                } => match self.sprites.get(src) {
                    Some(&id) => {
                        frame.sprite(id, *x, *y, *w, *h);
                    }
                    None => {
                        frame.rect(*x, *y, *w, *h, MISSING);
                        let size = (h / 6.0).clamp(6.0, 12.0);
                        frame.ops.push(CanvasOp::StyledText {
                            x: x + w / 2.0,
                            y: y + h / 2.0 + size / 3.0,
                            size,
                            color: MISSING_TEXT,
                            text: alt.clone(),
                            align: TextAlign::Center,
                            font: String::new(),
                            bold: false,
                            italic: false,
                            underline: false,
                        });
                    }
                },
            }
        }
        frame
    }
}

/// A picture file as RGBA pixels, made smaller when its longer side passes
/// [`PICTURE_SIDE`].
pub fn load_picture(path: &Path) -> Option<Pixels> {
    let picture = image::open(path).ok()?;
    let picture = if picture.width().max(picture.height()) > PICTURE_SIDE {
        picture.resize(
            PICTURE_SIDE,
            PICTURE_SIDE,
            image::imageops::FilterType::Triangle,
        )
    } else {
        picture
    };
    let rgba = picture.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Page;

    fn text(t: &str) -> Item {
        Item::Text {
            x: 10.0,
            y: 20.0,
            size: 11.0,
            family: "Liberation Serif".into(),
            bold: true,
            italic: false,
            underline: true,
            color: 0x000000FF,
            text: t.into(),
        }
    }

    fn layout() -> Layout {
        Layout {
            width: 595.0,
            height: 842.0,
            pages: vec![
                Page {
                    items: vec![
                        text("one"),
                        Item::Image {
                            x: 0.0,
                            y: 30.0,
                            w: 100.0,
                            h: 50.0,
                            src: "/a.png".into(),
                            alt: "a".into(),
                        },
                    ],
                    first: Some(vec![1]),
                    text: "one".into(),
                },
                Page {
                    items: vec![
                        text("two"),
                        Item::Image {
                            x: 0.0,
                            y: 30.0,
                            w: 100.0,
                            h: 50.0,
                            src: "/missing.png".into(),
                            alt: "gone".into(),
                        },
                        Item::Image {
                            x: 0.0,
                            y: 90.0,
                            w: 10.0,
                            h: 5.0,
                            src: "/a.png".into(),
                            alt: "a".into(),
                        },
                    ],
                    first: Some(vec![3, 0]),
                    text: "two".into(),
                },
            ],
        }
    }

    fn view() -> PageView {
        PageView::new(layout(), 0, "doc".into(), &|p: &Path| {
            (p == Path::new("/a.png")).then(|| (2, 1, vec![0; 8]))
        })
    }

    fn input(events: Vec<CanvasEvent>) -> CanvasInput {
        CanvasInput {
            width: 595.0,
            height: 842.0,
            px_per_unit: 1.0,
            dt_ms: 16,
            now_ms: 0,
            events,
            held: Vec::new(),
            palette: None,
            reduce_motion: false,
            focused: true,
        }
    }

    fn key(key: K) -> CanvasEvent {
        CanvasEvent::KeyDown {
            key,
            ctrl: false,
            shift: false,
            alt: false,
            repeat: false,
        }
    }

    #[test]
    fn the_canvas_is_the_paper_and_each_picture_is_sent_once() {
        let mut v = view();
        let spec = v.spec();
        assert_eq!(
            spec.size,
            CanvasSize::Fit {
                width: 595.0,
                height: 842.0
            }
        );
        assert_eq!(spec.sprites.len(), 1);
        assert!(v.spec().sprites.is_empty(), "sent only once");
    }

    #[test]
    fn the_pictures_fit_one_message_to_the_app() {
        let picture = |n: usize| Item::Image {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
            src: format!("/{n}.png").into(),
            alt: "photo".into(),
        };
        let mut layout = layout();
        layout.pages[0].items = (0..12).map(picture).collect();
        let mut v = PageView::new(layout, 0, "doc".into(), &|p: &Path| {
            (p != Path::new("/missing.png")).then(|| (1600, 1600, vec![0; 1600 * 1600 * 4]))
        });
        let sent: usize = v
            .spec()
            .sprites
            .iter()
            .map(|s| match &s.source {
                SpriteSource::Rgba { pixels, .. } => pixels.len(),
                SpriteSource::Asset(_) => 0,
            })
            .sum();
        assert!(sent > PICTURE_BYTES / 2);
        assert!(sent < sicompass_sdk::plugin_ipc::MAX_MESSAGE_BYTES as usize);
    }

    #[test]
    fn text_is_styled_text_at_its_baseline_in_its_family() {
        let frame = view().draw();
        assert_eq!(frame.ops[0], CanvasOp::Clear(PAPER));
        assert!(frame.ops.iter().any(|op| matches!(op,
            CanvasOp::StyledText { text, font, bold: true, underline: true, y, .. }
                if text == "one" && font == "Liberation Serif" && *y == 20.0)));
        assert!(
            frame
                .ops
                .iter()
                .any(|op| matches!(op, CanvasOp::Sprite { id: 0, .. }))
        );
    }

    #[test]
    fn a_picture_that_cannot_be_read_shows_its_description() {
        let mut v = view();
        v.turn_to(1);
        let frame = v.draw();
        assert!(frame.ops.iter().any(|op| matches!(op,
            CanvasOp::StyledText { text, align: TextAlign::Center, .. } if text == "gone")));
        // The same picture twice is one sprite.
        assert!(
            frame
                .ops
                .iter()
                .any(|op| matches!(op, CanvasOp::Sprite { id: 0, .. }))
        );
    }

    #[test]
    fn keys_and_the_wheel_turn_pages_within_the_document() {
        let mut v = view();
        let (frame, asked) = v.frame(&input(vec![key(K::PageDown)]));
        assert_eq!((v.page, asked), (1, Asked::Nothing));
        assert!(frame.announce.unwrap().contains("2"));
        v.frame(&input(vec![key(K::Down)]));
        assert_eq!(v.page, 1, "no page after the last");
        v.frame(&input(vec![CanvasEvent::Mouse {
            kind: DashboardMouseKind::WheelUp,
            button: None,
            x: 0.0,
            y: 0.0,
        }]));
        assert_eq!(v.page, 0);
        v.frame(&input(vec![key(K::End)]));
        assert_eq!(v.page, 1);
        v.frame(&input(vec![key(K::Home)]));
        assert_eq!(v.page, 0);
    }

    #[test]
    fn escape_leaves_onto_the_pages_first_paragraph() {
        let mut v = view();
        v.turn_to(1);
        let (frame, asked) = v.frame(&input(vec![key(K::Escape)]));
        assert!(frame.leave);
        assert_eq!(asked, Asked::Leave);
        assert_eq!(v.first(), Some(vec![3, 0]));
    }

    #[test]
    fn the_description_says_the_page_and_its_text() {
        let v = view();
        let d = v.description();
        assert!(
            d.contains('1') && d.contains('2') && d.ends_with("one"),
            "{d}"
        );
    }
}
