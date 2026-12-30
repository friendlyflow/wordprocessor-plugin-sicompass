//! The word processor plugin.
//!
//! A sicompass plugin: a program sicompass starts (`src/main.rs`), with the
//! user's rights. It works the way the spreadsheet does, for documents.
//!
//! # The folder view
//!
//! It opens on a folder (the `wordprocessorPath` setting, the home folder at
//! first) and lists its folders and documents: `.ff` files, which it reads and
//! writes, and Word (`.docx`), OpenOffice (`.odt`) and PDF files, which it only
//! reads.
//! Ctrl+A and Ctrl+I make a document (a name) or a folder (a name ending in `:`),
//! `i` renames, and Ctrl+D moves to the trash, which Ctrl+Z undoes.
//!
//! # Inside a document
//!
//! A document ([`doc`]) is a `.ff` tree: a header node with its settings, then a
//! node per paragraph, a list's items its children. Right goes in. The first row
//! is the header, the one with the hash, which holds the page size and the fonts.
//! Then a row per paragraph, styled as it is on the page by a `<style>` row at the end
//! ([`styles::style_sheet`]): `<p class="title"><input><src=N>Hi <b>there</b></input></p>`.
//! The paragraph's block is outside the field, its text with its inline markup
//! inside, which is what `i` edits. Every level below starts with a header row of
//! its own, with its hash, as the text editor shows a `.ff` level.
//!
//! Editing is the text editor's `.ff` editing, so the plugin declares its
//! semantics (`has_editor_semantics`): `<src=N>` names a node, Ctrl+I and Ctrl+A
//! send `<srcins=M>`, and the app calls [`Plugin::commit_edit`] and
//! [`Plugin::delete_item`]. Ctrl+: in a field lists what can be done with the
//! highlighted text ([`actions`]). Commands (`:`) set a paragraph's style, its
//! alignment, its list, its picture's size and page breaks, and save the document
//! as PDF, HTML or `.ff`.
//!
//! # The page
//!
//! `d` shows the page ([`page`]), laid out ([`layout`]) in the document's fonts,
//! the ones the PDF has. Escape or Enter leaves it onto the paragraph the page
//! starts with.

pub mod actions;
pub mod desktop;
pub mod doc;
pub mod document;
pub mod files;
pub mod fonts;
pub mod html;
pub mod import;
pub mod layout;
pub mod localize;
pub mod page;
pub mod pdf;
pub mod rich;
pub mod rows;
pub mod styles;

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use sicompass_sdk::canvas::{self, CanvasFrame, CanvasInput, CanvasSpec};
use sicompass_sdk::ff::{self, Node};
use sicompass_sdk::ffon::FfonElement;
use sicompass_sdk::fs_snapshot;
use sicompass_sdk::input::{Edited, FieldContext};
use sicompass_sdk::plugin::{
    DashboardKind, Descriptor, Frame, ListItem, NavigationRequest, Plugin, PollResult, ProviderOp,
};
use sicompass_sdk::tags;
use sicompass_sdk::timeline::FsSideEffect;

use actions::Action;
use desktop::{Desktop, HostDesktop};
use doc::{Block, Settings};
use document::Document;
use fonts::FontSet;
use page::PageView;

/// The commands, by id. The label of each is `wordprocessor-cmd-<id>`.
pub const CMD_BULLETS: &str = "bullets";
pub const CMD_NUMBERS: &str = "numbers";
pub const CMD_PAGE_BREAK: &str = "pagebreak";
pub const CMD_SAVE_PDF: &str = "save-pdf";
pub const CMD_SAVE_HTML: &str = "save-html";
pub const CMD_SAVE_FF: &str = "save-ff";
/// A paragraph style command is `style-<id>`, a picture size `picture-<size>`.
const STYLE_PREFIX: &str = "style-";
const PICTURE_PREFIX: &str = "picture-";

/// Every command id, in the order they are listed. Those that act on a
/// paragraph come only `in_nodes`, the exports always.
pub fn command_ids(in_nodes: bool) -> Vec<String> {
    let mut out = Vec::new();
    if in_nodes {
        out.extend(
            styles::BLOCK_STYLES
                .iter()
                .map(|s| format!("{STYLE_PREFIX}{}", s.id)),
        );
        out.extend(styles::ALIGNMENTS.iter().map(|(_, _, id)| (*id).to_owned()));
        out.push(CMD_BULLETS.to_owned());
        out.push(CMD_NUMBERS.to_owned());
        out.extend(
            styles::PICTURE_SIZES
                .iter()
                .map(|(id, _)| format!("{PICTURE_PREFIX}{id}")),
        );
        out.push(CMD_PAGE_BREAK.to_owned());
    }
    out.push(CMD_SAVE_PDF.to_owned());
    out.push(CMD_SAVE_HTML.to_owned());
    out.push(CMD_SAVE_FF.to_owned());
    out
}

/// A node inserted into or deleted from a file, its subtree in the payload.
const OP_INSERT: &str = "wordprocessor.insert";
const OP_DELETE: &str = "wordprocessor.delete";
/// A node changed whole (a style, the header's settings): both trees in the
/// payload.
const OP_REPLACE: &str = "wordprocessor.replace";
/// A file or folder moved to the trash, with a snapshot to bring it back.
const OP_TRASH: &str = "wordprocessor.trash";

/// The header row of a level inside a document, where a node's position would be
/// in [`WordProcessor::inner`].
const HEADER: usize = usize::MAX - 1;
/// The page size's, the orientation's and the fonts' choices, below the
/// document's header.
const RADIO_SIZE: usize = usize::MAX - 2;
const RADIO_ORIENTATION: usize = usize::MAX - 3;
const RADIO_FONT: usize = usize::MAX - 4;
const RADIO_HEADING_FONT: usize = usize::MAX - 5;

/// The header's radio groups, in the order of its rows after the hash: the
/// level each is in [`WordProcessor::inner`], its `@name` in a path, and the
/// key of its label.
const RADIOS: &[(usize, &str, &str)] = &[
    (RADIO_SIZE, "size", "wordprocessor-setting-size"),
    (
        RADIO_ORIENTATION,
        "orientation",
        "wordprocessor-setting-orientation",
    ),
    (RADIO_FONT, "font", "wordprocessor-setting-font"),
    (
        RADIO_HEADING_FONT,
        "heading-font",
        "wordprocessor-setting-heading-font",
    ),
];

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

fn is_radio(level: usize) -> bool {
    RADIOS.iter().any(|(l, _, _)| *l == level)
}

/// How deep in the document's folder Ctrl+: looks for pictures.
const PICTURE_DEPTH: usize = 2;

pub struct WordProcessor {
    desktop: Box<dyn Desktop>,
    /// The folder the plugin opens on, and that Left stops at.
    root: PathBuf,
    /// The folder the list is in.
    dir: PathBuf,
    /// The document the list is in, if it is in one.
    file: Option<Document>,
    /// Inside the document: the child positions from its root to the node whose
    /// children the list shows, [`HEADER`] last when it is in a header.
    inner: Vec<usize>,
    path_str: String,

    error: Option<String>,
    announcement: Option<String>,
    refresh: bool,
    timeline: Vec<ProviderOp>,
    navigation: Option<NavigationRequest>,

    fonts: FontSet,
    /// The families installed, looked up the first time a font field asks.
    families: Option<Vec<String>>,
    /// Where an office document's pictures go while it is open.
    cache: PathBuf,
    opened: usize,

    page: Option<PageView>,
    /// The document the page shows.
    page_file: Option<PathBuf>,
    entry_path: Vec<usize>,
}

impl WordProcessor {
    /// A word processor that opens on `root`, trashing through `desktop`.
    pub fn new_at(root: PathBuf, desktop: Box<dyn Desktop>) -> Self {
        let mut w = WordProcessor {
            desktop,
            dir: root.clone(),
            root,
            file: None,
            inner: Vec::new(),
            path_str: String::new(),
            error: None,
            announcement: None,
            refresh: false,
            timeline: Vec::new(),
            navigation: None,
            fonts: FontSet::new(),
            families: None,
            cache: std::env::temp_dir()
                .join(format!("sicompass-wordprocessor-{}", std::process::id())),
            opened: 0,
            page: None,
            page_file: None,
            entry_path: Vec::new(),
        };
        w.sync_path_str();
        w
    }

    /// Lay out with the app's font only, whatever is installed: for tests.
    pub fn with_app_font_only(mut self) -> Self {
        self.fonts = FontSet::app_only();
        self.families = Some(Vec::new());
        self
    }

    /// Open on another folder, from the top.
    fn set_root(&mut self, root: PathBuf) {
        self.dir = root.clone();
        self.root = root;
        self.file = None;
        self.inner.clear();
        self.page = None;
        self.sync_path_str();
    }

    /// The path the app keeps for this tab (`path_is_filesystem`): the folder or
    /// file as a real path, then `@N` for each child position inside the file
    /// (`@h` for a header).
    fn sync_path_str(&mut self) {
        let mut path = match &self.file {
            Some(d) => d.path.clone(),
            None => self.dir.clone(),
        };
        for &pos in &self.inner {
            path.push(match pos {
                HEADER => "@h".to_owned(),
                _ => match RADIOS.iter().find(|(l, _, _)| *l == pos) {
                    Some((_, name, _)) => format!("@{name}"),
                    None => format!("@{pos}"),
                },
            });
        }
        self.path_str = path.to_string_lossy().into_owned();
    }

    fn at_root(&self) -> bool {
        self.file.is_none() && self.dir == self.root
    }

    fn say(&mut self, text: String) {
        self.announcement = Some(text);
    }

    fn fail(&mut self, key: &str, args: &[(&str, String)]) -> bool {
        self.error = Some(t(key, args));
        false
    }

    // ---- Rows ---------------------------------------------------------------

    /// The folders and documents in `dir`. An empty folder has no rows, so the
    /// app offers its own `i`.
    fn folder_rows(dir: &Path) -> std::io::Result<Vec<FfonElement>> {
        Ok(files::list(dir)?
            .into_iter()
            .map(|e| {
                let marker = if e.is_dir { "<dir>" } else { "<file>" };
                FfonElement::new_obj(format!(
                    "{marker}{}",
                    tags::format_input(&tags::escape(&e.name))
                ))
            })
            .collect())
    }

    /// The rows of the level `inner` inside the open document.
    fn file_rows(&mut self, inner: &[usize]) -> Vec<FfonElement> {
        if let Some((&HEADER, owner)) = inner.split_last() {
            return self.header_rows(owner);
        }
        if let [HEADER, which] = inner
            && is_radio(*which)
        {
            let at = RADIOS.iter().position(|(l, _, _)| l == which).unwrap_or(0);
            return match self.radios().swap_remove(at) {
                FfonElement::Obj(o) => o.children,
                FfonElement::Str(_) => Vec::new(),
            };
        }
        let Some(d) = &self.file else {
            return Vec::new();
        };
        if let Some(why) = &d.failed {
            return vec![FfonElement::new_str(tags::escape(why))];
        }
        let Some(level) = d.doc.node_at(inner) else {
            return Vec::new();
        };
        let base = d.base();
        let mut rows = vec![FfonElement::new_obj(t("wordprocessor-header", &[]))];
        // At the top the header is a node of its own, the first, and its row is
        // the one above.
        let skip = usize::from(inner.is_empty() && doc::has_header(&d.doc.root));
        // Below, a level's items are a list's, unless it is a table's row, a cell, or
        // what is at the top or bottom of the pages.
        let owner = Block::parse(&level.content);
        let kind =
            (!inner.is_empty() && !owner.is_container()).then(|| styles::list_kind(&owner.classes));
        let start = styles::start(&owner.classes) - 1;
        let depth = (1..inner.len())
            .filter_map(|len| d.doc.node_at(&inner[..len]))
            .filter(|n| !Block::parse(&n.content).is_container())
            .count();
        for (pos, child) in level.children.iter().enumerate().skip(skip) {
            let mut path = inner.to_vec();
            path.push(pos);
            let marker = kind.map(|k| styles::marker(k, depth, start + pos));
            rows.push(paragraph_row(d, &path, child, marker.as_deref(), &base));
        }
        // The style sheet goes last. The app takes it out and moves its cursor
        // up for each one it takes from above it, which after an edit (the
        // cursor already counted without it) would move it off its row.
        let settings = doc::settings(&d.doc.root);
        let looks: Vec<_> = styles::BLOCK_STYLES
            .iter()
            .map(|s| (s, settings.look(s.id)))
            .filter(|(_, look)| *look != styles::Look::default())
            .map(|(s, look)| (s, look, settings.resolve(s).size / settings.font_size_pt))
            .collect();
        let shown: Vec<String> = rows.iter().map(|r| key_of(r).to_owned()).collect();
        let sheet = format!(
            "{} {}",
            styles::style_sheet(),
            styles::level_sheet(&looks, &shown)
        );
        rows.push(FfonElement::Str(format!("<style>{}</style>", sheet.trim())));
        rows
    }

    /// The header's rows: at the top, the document's hash and settings. Below,
    /// the level's hash.
    fn header_rows(&mut self, owner: &[usize]) -> Vec<FfonElement> {
        let Some(d) = &self.file else {
            return Vec::new();
        };
        let Some(hash) = d.doc.hash_hex(owner) else {
            return Vec::new();
        };
        let mut rows = vec![FfonElement::new_str(tags::escape(&t(
            "wordprocessor-sha256",
            &[("hash", hash)],
        )))];
        if !owner.is_empty() {
            return rows;
        }
        let settings = doc::settings(&d.doc.root);
        rows.extend(self.radios());
        // The fonts are radio groups, the other settings text.
        let keys = doc::TEXT_KEYS
            .iter()
            .filter(|k| ![doc::KEY_FONT, doc::KEY_HEADING_FONT].contains(k))
            .map(|k| (*k).to_owned())
            .chain(settings.other.iter().map(|(k, _)| k.clone()));
        for key in keys {
            let value = settings.get(&key);
            rows.push(FfonElement::new_str(tags::format_input(&tags::escape(
                &format!("{key}: {value}"),
            ))));
        }
        for family in [settings.font.clone(), settings.heading_font.clone()] {
            if let Some(stand_in) = self.fonts.stand_in(&family) {
                rows.push(FfonElement::new_str(tags::escape(&t(
                    "wordprocessor-font-stand-in",
                    &[("font", family), ("stand-in", stand_in)],
                ))));
            }
        }
        rows
    }

    /// The page size, the orientation and the fonts, as radio groups with the
    /// document's checked, in the order of [`RADIOS`].
    fn radios(&mut self) -> Vec<FfonElement> {
        let settings = self
            .file
            .as_ref()
            .map(|d| doc::settings(&d.doc.root))
            .unwrap_or_default();
        let sizes = doc::PAGE_SIZES
            .iter()
            .map(|(name, _, _)| (*name).to_owned());
        let size = radio(
            &t("wordprocessor-setting-size", &[]),
            sizes.map(|s| (s.clone(), s == settings.size)),
        );
        let orientation = radio(
            &t("wordprocessor-setting-orientation", &[]),
            doc::ORIENTATIONS.iter().enumerate().map(|(i, o)| {
                (
                    t(&format!("wordprocessor-orientation-{o}"), &[]),
                    settings.landscape == (i == 1),
                )
            }),
        );
        let font = radio(
            &t("wordprocessor-setting-font", &[]),
            self.font_choices(&settings.font, false).into_iter(),
        );
        let heading = radio(
            &t("wordprocessor-setting-heading-font", &[]),
            self.font_choices(&settings.heading_font, true).into_iter(),
        );
        vec![size, orientation, font, heading]
    }

    /// The families a font radio offers, `chosen` checked: the computer's, and
    /// the document's own when it is not installed, first, so it stays the one
    /// checked. The heading font's first choice is the body's font.
    fn font_choices(&mut self, chosen: &str, heading: bool) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        if heading {
            out.push((t("wordprocessor-font-same", &[]), chosen.is_empty()));
        }
        let families = self.families().to_vec();
        if !chosen.is_empty() && !families.iter().any(|f| f.eq_ignore_ascii_case(chosen)) {
            out.push((chosen.to_owned(), true));
        }
        out.extend(
            families
                .into_iter()
                .map(|f| (f.clone(), f.eq_ignore_ascii_case(chosen))),
        );
        out
    }

    // ---- Opening and closing ------------------------------------------------

    fn open_file(&mut self, path: &Path) {
        self.file = Some(self.read(path));
        self.inner.clear();
    }

    /// The document at `path`, or one that says why it could not be opened: the
    /// app goes into the row either way, and has to find something there.
    fn read(&mut self, path: &Path) -> Document {
        self.opened += 1;
        let pictures = self.cache.join(self.opened.to_string());
        Document::open(path, &pictures).unwrap_or_else(|err| {
            let why = t(
                "wordprocessor-error-open",
                &[("file", file_name(path)), ("err", err)],
            );
            Document::failed(path.to_owned(), why)
        })
    }

    /// The node path one level below `inner` that `segment` names, the way the
    /// text editor finds it: the path's own `@N`, the header, the `<src=N>` the
    /// app passes along, or a child whose content reads the same. A segment that
    /// names nothing still takes a level, so `pop_path` stays in step.
    fn child_path(&self, segment: &str) -> Vec<usize> {
        let mut path = self.inner.clone();
        let radio_named = |segment: &str| {
            let clean = tags::strip_display(segment);
            RADIOS
                .iter()
                .find(|(_, name, label)| {
                    segment.strip_prefix('@') == Some(*name)
                        || (self.inner == [HEADER] && clean == t(label, &[]))
                })
                .map(|(level, _, _)| *level)
        };
        if let Some(radio) = radio_named(segment) {
            path.push(radio);
            return path;
        }
        if segment == "@h" {
            path.push(HEADER);
            return path;
        }
        if let Some(pos) = segment.strip_prefix('@').and_then(|p| p.parse().ok()) {
            path.push(pos);
            return path;
        }
        let Some(d) = &self.file else {
            path.push(usize::MAX);
            return path;
        };
        let inner = tags::extract_input(segment).unwrap_or_else(|| segment.to_owned());
        let clean = tags::strip_display(segment);
        if tags::extract_src(segment).is_none() && clean == t("wordprocessor-header", &[]) {
            path.push(HEADER);
            return path;
        }
        let src = tags::extract_src(&inner)
            .map(|(n, _)| n)
            .or_else(|| rows::number_of(segment));
        if let Some(found) = src.and_then(|n| d.doc.path_of(n))
            && found.len() == self.inner.len() + 1
            && found.starts_with(&self.inner)
        {
            return found;
        }
        let level = d.doc.node_at(&self.inner);
        let base = d.base();
        let pos = level
            .and_then(|p| {
                p.children.iter().position(|c| {
                    let block = Block::parse(&c.content);
                    if block.is_container() {
                        // It goes by what its row shows.
                        return tags::strip_display(&container_row(c, 0, &block, &base)) == clean;
                    }
                    c.content == segment || block.plain() == clean
                })
            })
            .unwrap_or(usize::MAX);
        path.push(pos);
        path
    }

    /// Inside a document, in a level that holds paragraphs (not a header).
    fn in_nodes(&self) -> bool {
        self.file.is_some() && !self.inner.contains(&HEADER)
    }

    /// In the document's own header, where its settings are.
    fn in_settings(&self) -> bool {
        self.file.is_some() && self.inner == [HEADER]
    }

    /// In the header or in one of its radio groups, where a radio can change.
    fn in_radios(&self) -> bool {
        self.file.is_some()
            && matches!(self.inner.as_slice(), [HEADER] | [HEADER, _])
            && self.inner.get(1).is_none_or(|l| is_radio(*l))
    }

    // ---- Editing a document ---------------------------------------------------

    fn save(&mut self) -> bool {
        let Some(d) = &self.file else {
            return false;
        };
        match d.save() {
            Ok(()) => {
                self.refresh = true;
                true
            }
            Err(e) => {
                let file = file_name(&d.path);
                self.fail(
                    "wordprocessor-error-save",
                    &[("file", file), ("err", e.to_string())],
                )
            }
        }
    }

    /// The open document, if it may be written. Says why not when it may not.
    fn writable(&mut self) -> bool {
        match &self.file {
            Some(d) if d.read_only => {
                let file = file_name(&d.path);
                self.fail("wordprocessor-error-read-only", &[("file", file)])
            }
            Some(_) => true,
            None => false,
        }
    }

    fn insert_node(&mut self, parent: Vec<usize>, pos: usize, node: Node) -> bool {
        let Some(d) = self.file.as_mut() else {
            return false;
        };
        if d.doc.insert(&parent, pos, node.clone()).is_err() {
            return false;
        }
        let path = d.path.clone();
        if !self.save() {
            return false;
        }
        self.record_node(
            OP_INSERT,
            &path,
            &parent,
            pos,
            &node,
            "wordprocessor-op-insert",
        );
        true
    }

    /// `commit_edit` on a paragraph: the text editor's `.ff` editing, the
    /// paragraph's block kept round what was typed. What was typed is `plain`
    /// text, the field showing no tags, put back into the paragraph's markup
    /// ([`rich::Rich::edit`]). An undo or redo replays whole rows, markup.
    fn edit_file(&mut self, old_inner: &str, text: &str, taken_out: bool, plain: bool) -> bool {
        if !self.writable() || !self.in_nodes() {
            return false;
        }
        let Some(d) = self.file.as_mut() else {
            return false;
        };
        let base = d.base();
        // Node N's text, or (an undo of an insert) node N taken back out.
        if let Some((n, _)) = tags::extract_src(old_inner) {
            if taken_out {
                return d.doc.delete(n).is_some() && self.save();
            }
            let Some(path) = d.doc.path_of(n) else {
                return false;
            };
            let Some(node) = d.doc.node_at(&path) else {
                return false;
            };
            let block = Block::parse(&node.content);
            if block.is_container() {
                return self.fail("wordprocessor-error-no-text", &[]);
            }
            let block = edited_block(block, text, &base, plain);
            return match d.doc.replace_at(&path, &block.to_content()) {
                Ok(true) => self.save(),
                Ok(false) => true,
                Err(_) => false,
            };
        }
        // A new paragraph: at `<srcins=M>` (Ctrl+I, Ctrl+A), or after the last
        // one for the `i` placeholder of an empty level.
        let level = self.inner.clone();
        let pos = match tags::extract_src_insert(old_inner) {
            Some(m) => d.doc.srcins_position(&level, m),
            None if old_inner.is_empty() && !text.is_empty() => {
                d.doc.node_at(&level).map(|p| p.children.len())
            }
            None => None,
        };
        let Some(mut pos) = pos else {
            return false;
        };
        // Never above the header.
        if level.is_empty() && doc::has_header(&d.doc.root) {
            pos = pos.max(1);
        }
        let block = new_block(text, &base, plain);
        self.insert_node(level, pos, Node::new(block.to_content()))
    }

    /// `commit_edit` in the header: `key: value`, a setting changed, added, or
    /// (with no value) taken away.
    fn edit_setting(&mut self, old_inner: &str, text: &str) -> bool {
        if !self.writable() {
            return false;
        }
        let Some(d) = &self.file else {
            return false;
        };
        let mut settings = doc::settings(&d.doc.root);
        let Some((key, at)) = actions::setting_of(text) else {
            return self.fail("wordprocessor-error-setting", &[("text", text.to_owned())]);
        };
        let (key, value) = (key.to_owned(), text[at..].trim().to_owned());
        if key.is_empty() {
            return self.fail("wordprocessor-error-setting", &[("text", text.to_owned())]);
        }
        let old_key =
            actions::setting_of(&tags::strip_display(old_inner)).map(|(k, _)| k.to_owned());
        if let Some(old_key) = old_key.filter(|k| *k != key) {
            settings.other.retain(|(k, _)| *k != old_key);
        }
        let known = [doc::KEY_SIZE, doc::KEY_ORIENTATION]
            .iter()
            .chain(doc::TEXT_KEYS)
            .any(|k| *k == key);
        if known {
            if !settings.set(&key, &value) {
                return self.fail(
                    "wordprocessor-error-value",
                    &[("key", key), ("value", value)],
                );
            }
        } else if value.is_empty() {
            settings.other.retain(|(k, _)| *k != key);
        } else if let Some(slot) = settings.other.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = value;
        } else {
            settings.other.push((key, value));
        }
        self.set_settings(settings)
    }

    /// Write `settings` into the document's header, undoably.
    fn set_settings(&mut self, settings: Settings) -> bool {
        let Some(d) = &self.file else {
            return false;
        };
        if doc::settings(&d.doc.root) == settings {
            return true;
        }
        self.change_node(&[0], "wordprocessor-op-settings", |node| {
            *node = settings.to_header();
            Ok(())
        })
    }

    /// Change the node at `path` with `change`, then save, and record both trees
    /// so it can be undone. `change` may refuse with a message's id.
    fn change_node(
        &mut self,
        path: &[usize],
        label: &str,
        change: impl FnOnce(&mut Node) -> Result<(), &'static str>,
    ) -> bool {
        if !self.writable() {
            return false;
        }
        let Some(d) = self.file.as_mut() else {
            return false;
        };
        let Some(node) = d.doc.node_at_mut(path) else {
            return false;
        };
        let before = node.clone();
        if let Err(key) = change(node) {
            *node = before;
            return self.fail(key, &[]);
        }
        let after = node.clone();
        if after.content == before.content && after.children == before.children {
            return true;
        }
        d.doc.root.rehash();
        let file = d.path.clone();
        if !self.save() {
            return false;
        }
        self.record_replace(&file, path, &before, &after, label);
        true
    }

    // ---- Editing a folder -------------------------------------------------------

    /// A new document in the folder the list is in, or a folder for a name ending
    /// in `:`. Never over anything that is there.
    fn create(&mut self, typed: &str) -> bool {
        if let Some(folder) = typed.trim().strip_suffix(':') {
            let folder = folder.trim();
            if folder.is_empty() || folder.contains(['/', '\\']) {
                return false;
            }
            return match std::fs::create_dir(self.dir.join(folder)) {
                Ok(()) => {
                    self.refresh = true;
                    true
                }
                Err(e) => self.fail(
                    "wordprocessor-error-create",
                    &[("file", folder.to_owned()), ("err", e.to_string())],
                ),
            };
        }
        let Some(name) = files::new_file_name(typed) else {
            return false;
        };
        let path = self.dir.join(&name);
        let written = document::encode(&doc::new_tree()).and_then(|bytes| {
            let mut f = std::fs::File::create_new(&path)?;
            std::io::Write::write_all(&mut f, &bytes)
        });
        match written {
            Ok(()) => {
                self.refresh = true;
                true
            }
            Err(e) => self.fail(
                "wordprocessor-error-create",
                &[("file", name), ("err", e.to_string())],
            ),
        }
    }

    /// The entry a folder row names: the name as it is when that is there, else
    /// with its tags and escapes taken off.
    fn entry_name(&self, row: &str) -> String {
        let inner = tags::extract_input(row).unwrap_or_else(|| row.to_owned());
        if !inner.is_empty() && std::fs::symlink_metadata(self.dir.join(&inner)).is_ok() {
            return inner;
        }
        tags::strip_display(&inner)
    }

    fn rename(&mut self, old_row: &str, new_name: &str) -> bool {
        let old = self.entry_name(old_row);
        let new_name = new_name.trim();
        if old.is_empty() || new_name.is_empty() || old == new_name {
            return false;
        }
        if new_name.contains(['/', '\\']) {
            return false;
        }
        match std::fs::rename(self.dir.join(&old), self.dir.join(new_name)) {
            Ok(()) => {
                self.refresh = true;
                true
            }
            Err(e) => self.fail(
                "wordprocessor-error-rename",
                &[
                    ("old", old),
                    ("new", new_name.to_owned()),
                    ("err", e.to_string()),
                ],
            ),
        }
    }

    /// Ctrl+D in a folder: the file or folder to the trash, after a snapshot so
    /// an undo can bring it back even from an emptied trash.
    fn trash(&mut self, row: &str) -> bool {
        let name = self.entry_name(row);
        if name.is_empty() {
            return false;
        }
        let full = self.dir.join(&name);
        let side_effect = fs_snapshot::snapshot_for_delete(&full);
        if let Err(err) = self.desktop.trash(&full) {
            return self.fail("wordprocessor-error-trash", &[("file", name), ("err", err)]);
        }
        let payload = FfonElement::new_str(B64.encode(fs_snapshot::encode(&side_effect)));
        self.timeline.push(ProviderOp {
            command: OP_TRASH.to_owned(),
            payload: sicompass_sdk::plugin::encode_one(&payload),
            label: t("wordprocessor-op-trash", &[("file", name)]),
        });
        self.refresh = true;
        true
    }

    // ---- Undo ---------------------------------------------------------------

    /// Queue an insert or delete of `node` at `pos` under `parent` in the file at
    /// `file`, the subtree in the payload so both directions can be replayed.
    fn record_node(
        &mut self,
        command: &str,
        file: &Path,
        parent: &[usize],
        pos: usize,
        node: &Node,
        label: &str,
    ) {
        let Ok(bytes) = ff::encode(node) else {
            return;
        };
        let text = format!(
            "{}\n{};{pos};{}",
            file.display(),
            dotted(parent),
            B64.encode(bytes)
        );
        self.push_op(command, text, t(label, &[]));
    }

    /// Queue a change of the node at `path` from `before` to `after`.
    fn record_replace(
        &mut self,
        file: &Path,
        path: &[usize],
        before: &Node,
        after: &Node,
        label: &str,
    ) {
        let (Ok(old), Ok(new)) = (ff::encode(before), ff::encode(after)) else {
            return;
        };
        let text = format!(
            "{}\n{};{};{}",
            file.display(),
            dotted(path),
            B64.encode(old),
            B64.encode(new)
        );
        self.push_op(OP_REPLACE, text, t(label, &[]));
    }

    fn push_op(&mut self, command: &str, text: String, label: String) {
        self.timeline.push(ProviderOp {
            command: command.to_owned(),
            payload: sicompass_sdk::plugin::encode_one(&FfonElement::new_str(text)),
            label,
        });
    }

    /// The document at `file`: the open one, or read for the change.
    fn with_document(
        &mut self,
        file: &Path,
        change: impl FnOnce(&mut Document) -> bool,
    ) -> Result<(), String> {
        let open_here = self.file.as_ref().is_some_and(|d| d.path == file);
        let mut other;
        let d = if open_here {
            self.file.as_mut().expect("open here")
        } else {
            other = Document::open(file, &self.cache.join("undo"))?;
            &mut other
        };
        if !change(d) {
            return Ok(());
        }
        d.doc.root.rehash();
        d.save().map_err(|e| {
            t(
                "wordprocessor-error-save",
                &[("file", file_name(file)), ("err", e.to_string())],
            )
        })?;
        self.refresh = true;
        Ok(())
    }

    /// Apply a recorded node op one way or the other: `put` puts the node back in,
    /// otherwise it is taken out.
    fn replay(&mut self, entry: &ProviderOp, put: bool) -> Result<(), String> {
        let Some(text) = payload_text(entry) else {
            return Ok(());
        };
        let Some((file, parent, pos, node)) = decode_op(&text) else {
            return Ok(());
        };
        self.with_document(&file, |d| {
            if put {
                d.doc.insert(&parent, pos, node).is_ok()
            } else {
                d.doc.remove(&parent, pos).is_some()
            }
        })
    }

    /// Put the node a replace changed back as it was (`undo`) or as it became.
    fn replay_replace(&mut self, entry: &ProviderOp, undo: bool) -> Result<(), String> {
        let Some(text) = payload_text(entry) else {
            return Ok(());
        };
        let Some((file, path, before, after)) = decode_replace(&text) else {
            return Ok(());
        };
        self.with_document(&file, |d| match d.doc.node_at_mut(&path) {
            Some(node) => {
                *node = if undo { before } else { after };
                true
            }
            None => false,
        })
    }

    fn untrash(&mut self, entry: &ProviderOp) -> Result<(), String> {
        let Some(side_effect) = decode_snapshot(entry) else {
            return Ok(());
        };
        let desktop = &self.desktop;
        fs_snapshot::restore(&side_effect, |p| desktop.restore(p))
            .map_err(|err| t("wordprocessor-error-undo", &[("err", err)]))?;
        self.refresh = true;
        Ok(())
    }

    fn retrash(&mut self, entry: &ProviderOp) -> Result<(), String> {
        let path = match decode_snapshot(entry) {
            Some(
                FsSideEffect::TrashedFile { original_path, .. }
                | FsSideEffect::TrashedDir { original_path, .. },
            ) => original_path,
            Some(FsSideEffect::RenameOnly { from, .. }) => from,
            _ => return Ok(()),
        };
        self.desktop
            .trash(&path)
            .map_err(|err| t("wordprocessor-error-undo", &[("err", err)]))?;
        self.refresh = true;
        Ok(())
    }

    // ---- Commands -------------------------------------------------------------

    /// The node path of the paragraph a row names.
    fn paragraph_of_row(&self, elem_key: &str) -> Option<Vec<usize>> {
        if !self.in_nodes() {
            return None;
        }
        let d = self.file.as_ref()?;
        let inner = tags::extract_input(elem_key).unwrap_or_else(|| elem_key.to_owned());
        let n = tags::extract_src(&inner)
            .map(|(n, _)| n)
            .or_else(|| rows::number_of(elem_key))?;
        d.doc
            .path_of(n)
            .filter(|p| p.as_slice() != [0] || !doc::has_header(&d.doc.root))
    }

    /// Change the block of the paragraph on the row `elem_key`.
    fn change_block(
        &mut self,
        elem_key: &str,
        label: &str,
        change: impl FnOnce(&mut Block) -> Result<(), &'static str>,
    ) -> bool {
        let Some(path) = self.paragraph_of_row(elem_key) else {
            return self.fail("wordprocessor-error-no-paragraph", &[]);
        };
        self.change_node(&path, label, |node| {
            let mut block = Block::parse(&node.content);
            change(&mut block)?;
            node.content = block.to_content();
            Ok(())
        })
    }

    /// Make the paragraph on the row a list, `class` its marker. A paragraph with
    /// no items yet is given an empty one, and the list goes to it, so `i` writes
    /// it.
    fn make_list(&mut self, elem_key: &str, class: &'static str) {
        let Some(path) = self.paragraph_of_row(elem_key) else {
            self.fail("wordprocessor-error-no-paragraph", &[]);
            return;
        };
        let mut added = false;
        let done = self.change_node(&path, "wordprocessor-op-list", |node| {
            let mut block = Block::parse(&node.content);
            if block.is_picture() {
                return Err("wordprocessor-error-picture-list");
            }
            if block.is_container() {
                return Err("wordprocessor-error-no-text");
            }
            block.remove_class(styles::BULLETS);
            block.remove_class(styles::NUMBERS);
            block.add_class(class);
            node.content = block.to_content();
            if node.children.is_empty() {
                node.children.push(Node::new(Block::default().to_content()));
                added = true;
            }
            Ok(())
        });
        if !done {
            return;
        }
        if added && let Some(file) = self.file.as_ref().map(|d| d.path.clone()) {
            let mut item = path.clone();
            item.push(0);
            if let Some(mut to) = self.indices_to(&file) {
                to.extend(rows_of(&item));
                self.navigation = Some(NavigationRequest::SelectPath(to));
            }
        }
        self.say(t(&format!("wordprocessor-say-{class}"), &[]));
    }

    /// The ids of the commands on offer here: none on the page, every one in a
    /// document, only the exports elsewhere.
    pub fn command_ids(&self) -> Vec<String> {
        if self.page.is_some() {
            return Vec::new();
        }
        command_ids(self.in_nodes())
    }

    fn run_command(&mut self, cmd: &str, elem_key: &str) {
        if let Some(id) = cmd.strip_prefix(STYLE_PREFIX) {
            let Some(style) = styles::BLOCK_STYLES.iter().find(|s| s.id == id) else {
                return;
            };
            if self.change_block(elem_key, "wordprocessor-op-style", |b| {
                if b.is_picture() {
                    return Err("wordprocessor-error-picture-style");
                }
                if b.is_container() {
                    return Err("wordprocessor-error-no-text");
                }
                b.set_style(style);
                Ok(())
            }) {
                let name = t(&format!("wordprocessor-cmd-style-{id}"), &[]);
                self.say(t("wordprocessor-say-done", &[("what", name)]));
            }
            return;
        }
        if let Some(size) = cmd.strip_prefix(PICTURE_PREFIX) {
            if !styles::PICTURE_SIZES.iter().any(|(id, _)| *id == size) {
                return;
            }
            if self.change_block(elem_key, "wordprocessor-op-picture-size", |b| {
                if !b.is_picture() {
                    return Err("wordprocessor-error-not-picture");
                }
                for (id, _) in styles::PICTURE_SIZES {
                    b.remove_class(id);
                }
                b.add_class(size);
                Ok(())
            }) {
                let name = t(&format!("wordprocessor-cmd-picture-{size}"), &[]);
                self.say(t("wordprocessor-say-done", &[("what", name)]));
            }
            return;
        }
        if let Some((align, _, _)) = styles::ALIGNMENTS.iter().find(|(_, _, id)| *id == cmd) {
            if self.change_block(elem_key, "wordprocessor-op-align", |b| {
                // A table can stand in the middle of the page.
                if b.is_container() && !b.is_row() {
                    return Err("wordprocessor-error-no-text");
                }
                b.set_align(*align);
                Ok(())
            }) {
                let name = t(&format!("wordprocessor-cmd-{cmd}"), &[]);
                self.say(t("wordprocessor-say-done", &[("what", name)]));
            }
            return;
        }
        match cmd {
            CMD_BULLETS => self.make_list(elem_key, styles::BULLETS),
            CMD_NUMBERS => self.make_list(elem_key, styles::NUMBERS),
            CMD_PAGE_BREAK => {
                let mut on = false;
                if self.change_block(elem_key, "wordprocessor-op-page-break", |b| {
                    if b.is_container() && !b.is_row() {
                        return Err("wordprocessor-error-no-text");
                    }
                    on = !b.has_class(styles::PAGE_BREAK);
                    if on {
                        b.add_class(styles::PAGE_BREAK);
                    } else {
                        b.remove_class(styles::PAGE_BREAK);
                    }
                    Ok(())
                }) {
                    let key = if on {
                        "wordprocessor-say-page-break-on"
                    } else {
                        "wordprocessor-say-page-break-off"
                    };
                    self.say(t(key, &[]));
                }
            }
            CMD_SAVE_PDF => self.export(elem_key, Export::Pdf),
            CMD_SAVE_HTML => self.export(elem_key, Export::Html),
            CMD_SAVE_FF => self.export(elem_key, Export::Ff),
            _ => {}
        }
    }

    // ---- Saving as ------------------------------------------------------------

    /// The document a command means: the open one, or in a folder the one on the
    /// row.
    fn document_for(&mut self, elem_key: &str) -> Option<Document> {
        if let Some(d) = &self.file {
            if let Some(why) = &d.failed {
                self.error = Some(why.clone());
                return None;
            }
            return Some(d.copy());
        }
        let name = self.entry_name(elem_key);
        let path = self.dir.join(&name);
        if !files::is_document(&name) || !path.is_file() {
            self.fail("wordprocessor-error-no-document", &[]);
            return None;
        }
        let d = self.read(&path);
        if let Some(why) = d.failed {
            self.error = Some(why);
            return None;
        }
        Some(d)
    }

    fn export(&mut self, elem_key: &str, kind: Export) {
        let Some(d) = self.document_for(elem_key) else {
            return;
        };
        // An office document's pictures are in the plugin's own folder while it is
        // open. A copy that is kept has them beside it.
        let kept = |d: &Document| -> Result<Node, String> {
            if d.read_only {
                import::read(&d.path, &d.pictures_folder())
            } else {
                Ok(d.doc.root.clone())
            }
        };
        let (target, bytes) = match kind {
            // Its text over the original, which looks like more than that.
            Export::Pdf if is_pdf(&d.path) => {
                self.fail(
                    "wordprocessor-error-exists",
                    &[("file", file_name(&d.path))],
                );
                return;
            }
            Export::Pdf => {
                let layout = layout::lay_out(
                    &d.doc.root,
                    &d.base(),
                    &mut self.fonts,
                    &layout::picture_size,
                );
                let target = d.path.with_extension("pdf");
                match pdf::write(&layout, &mut self.fonts, &d.stem()) {
                    Ok(bytes) => (target, bytes),
                    Err(err) => {
                        self.fail(
                            "wordprocessor-error-export",
                            &[("file", file_name(&target)), ("err", err)],
                        );
                        return;
                    }
                }
            }
            Export::Html => {
                let target = d.path.with_extension("html");
                match kept(&d) {
                    Ok(root) => (target, html::write(&root, &d.stem()).into_bytes()),
                    Err(err) => {
                        self.fail(
                            "wordprocessor-error-export",
                            &[("file", file_name(&target)), ("err", err)],
                        );
                        return;
                    }
                }
            }
            Export::Ff => {
                let target = d.path.with_extension(files::OWN_EXTENSION);
                if !d.read_only {
                    self.fail("wordprocessor-error-not-office", &[]);
                    return;
                }
                if target.exists() {
                    self.fail(
                        "wordprocessor-error-exists",
                        &[("file", file_name(&target))],
                    );
                    return;
                }
                match kept(&d).and_then(|root| document::encode(&root).map_err(|e| e.to_string())) {
                    Ok(bytes) => (target, bytes),
                    Err(err) => {
                        self.fail(
                            "wordprocessor-error-export",
                            &[("file", file_name(&target)), ("err", err)],
                        );
                        return;
                    }
                }
            }
        };
        let written = if kind == Export::Ff {
            std::fs::File::create_new(&target)
                .and_then(|mut f| std::io::Write::write_all(&mut f, &bytes))
        } else {
            document::write_atomic(&target, &bytes)
        };
        match written {
            Ok(()) => {
                self.refresh = true;
                self.say(t(
                    "wordprocessor-say-saved-as",
                    &[("file", file_name(&target))],
                ));
            }
            Err(e) => {
                self.fail(
                    "wordprocessor-error-save",
                    &[("file", file_name(&target)), ("err", e.to_string())],
                );
            }
        }
    }

    // ---- Where things are in the list -----------------------------------------

    /// The list rows, level by level from the plugin's top, that lead to `file`.
    fn indices_to(&self, file: &Path) -> Option<Vec<u32>> {
        let rel = file.strip_prefix(&self.root).ok()?;
        let mut dir = self.root.clone();
        let mut out = Vec::new();
        for part in rel.components() {
            let name = part.as_os_str().to_string_lossy();
            let entries = files::list(&dir).ok()?;
            let pos = entries.iter().position(|e| e.name == name)?;
            out.push(pos as u32);
            dir.push(&*name);
        }
        Some(out)
    }

    // ---- The page ---------------------------------------------------------------

    /// The page view on what the list cursor is on: in a document, the paragraph
    /// it is on. In a folder, the document on the row, from its first page.
    fn open_page(&mut self) {
        let entry = std::mem::take(&mut self.entry_path);
        let depth = self
            .dir
            .strip_prefix(&self.root)
            .map_or(0, |rel| rel.components().count());
        let (d, at) = match &self.file {
            Some(open) => (
                Some(open.copy()),
                paragraph_of_rows(entry.get(depth + 1..).unwrap_or(&[])),
            ),
            None => {
                let on = entry.get(depth).copied();
                let name = files::list(&self.dir)
                    .ok()
                    .and_then(|e| on.and_then(|i| e.into_iter().nth(i)))
                    .filter(|e| !e.is_dir)
                    .map(|e| e.name);
                (name.map(|n| self.read(&self.dir.join(n))), Vec::new())
            }
        };
        let Some(d) = d else {
            self.say(t("wordprocessor-say-no-document", &[]));
            self.page = None;
            return;
        };
        let title = t("wordprocessor-page-title", &[("file", file_name(&d.path))]);
        // A PDF's pages are there already, as they look.
        let shown = d
            .pages
            .as_ref()
            .and_then(|pages| pages.show(&d.path, &at, &mut self.fonts));
        self.page = Some(match shown {
            Some((layout, on, pictures)) => {
                let pictures = std::cell::RefCell::new(pictures);
                PageView::new(layout, on, title, &|p| pictures.borrow_mut().remove(p))
            }
            None => {
                let layout = layout::lay_out(
                    &d.doc.root,
                    &d.base(),
                    &mut self.fonts,
                    &layout::picture_size,
                );
                let on = layout::page_of(&layout, &at);
                PageView::new(layout, on, title, &page::load_picture)
            }
        });
        self.page_file = Some(d.path.clone());
    }

    /// Leave the page onto the paragraph it starts with.
    fn leave_page(&mut self) {
        let first = self.page.as_ref().and_then(PageView::first);
        if let (Some(file), Some(first)) = (self.page_file.clone(), first)
            && let Some(mut to) = self.indices_to(&file)
        {
            to.extend(rows_of(&first));
            self.navigation = Some(NavigationRequest::SelectPath(to));
        }
        self.refresh = true;
    }

    fn families(&mut self) -> &[String] {
        if self.families.is_none() {
            self.families = Some(self.fonts.families());
        }
        self.families.as_deref().unwrap_or_default()
    }

    fn action_items(actions: Vec<Action>) -> Vec<ListItem> {
        actions
            .into_iter()
            .map(|a| ListItem {
                label: action_label(&a),
                data: a.data(),
            })
            .collect()
    }

    /// Put the picture at `src` in after the paragraph at `path`, saving what was
    /// typed into the paragraph first. An empty paragraph becomes the picture.
    fn picture_after(&mut self, path: &[usize], src: &str, typed: &str) -> bool {
        let alt = Path::new(src)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let picture = Block::picture_of(src, &alt).to_content();
        let Some(node) = self.file.as_ref().and_then(|d| d.doc.node_at(path)) else {
            return false;
        };
        if typed.trim().is_empty()
            && node.children.is_empty()
            && rich::Rich::parse(&Block::parse(&node.content).inline)
                .plain()
                .trim()
                .is_empty()
        {
            return self.change_node(path, "wordprocessor-op-insert", |node| {
                node.content = picture;
                Ok(())
            });
        }
        let saved = self.change_node(path, "wordprocessor-op-format", |node| {
            let mut block = Block::parse(&node.content);
            let mut text = rich::Rich::parse(&block.inline);
            if text.edit(typed) {
                block.inline = text.to_markup();
                node.content = block.to_content();
            }
            Ok(())
        });
        let Some((&pos, parent)) = path.split_last() else {
            return false;
        };
        saved && self.insert_node(parent.to_vec(), pos + 1, Node::new(picture))
    }
}

/// An action's label, in the list Ctrl+: opens and said when it is done.
fn action_label(action: &Action) -> String {
    match action.label_key() {
        (key, Some((name, value))) => t(&key, &[(name, value)]),
        (key, None) => t(&key, &[]),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Export {
    Pdf,
    Html,
    Ff,
}

/// A radio group: its label, and each choice with whether it is the one.
fn radio(label: &str, choices: impl Iterator<Item = (String, bool)>) -> FfonElement {
    let mut obj = sicompass_sdk::ffon::FfonObject::new(format!("<radio>{}", tags::escape(label)));
    for (choice, checked) in choices {
        let choice = tags::escape(&choice);
        obj.push(FfonElement::new_str(if checked {
            tags::format_checked(&choice)
        } else {
            choice
        }));
    }
    FfonElement::Obj(obj)
}

/// The text of a row.
fn key_of(row: &FfonElement) -> &str {
    match row {
        FfonElement::Str(s) => s,
        FfonElement::Obj(o) => &o.key,
    }
}

/// The row of a node with no text of its own, number `n` in the document. What is at the
/// top or bottom of the pages says that it is.
fn container_row(node: &Node, n: usize, block: &Block, base: &Path) -> String {
    let label = block.is_running().then(|| {
        let first = if block.has_class(styles::FIRST) {
            "first-"
        } else {
            ""
        };
        let side = if block.has_class(styles::PAGE_HEADER) {
            styles::PAGE_HEADER
        } else {
            styles::PAGE_FOOTER
        };
        t(&format!("wordprocessor-{first}{side}"), &[])
    });
    rows::container_row(node, n, label.as_deref(), base)
}

/// A paragraph's row: its block round a field holding its text, pictures named
/// by where they are on this computer, so the list can show them.
fn paragraph_row(
    d: &Document,
    path: &[usize],
    node: &Node,
    marker: Option<&str>,
    base: &Path,
) -> FfonElement {
    let n = d.doc.preorder_of(path).unwrap_or(0);
    let src = tags::format_src(n);
    let block = Block::parse(&node.content);
    let key = if block.is_container() {
        container_row(node, n, &block, base)
    } else if block.is_picture() {
        let (picture, alt) = block.picture().unwrap_or_default();
        let shown = doc::image_tag(&absolute(base, &picture), &alt);
        format!(
            "{}{shown}<input>{src}{}</input></{}>",
            block.open_tag(),
            tags::escape(&alt),
            block.tag
        )
    } else {
        let marker = marker
            .map(|m| format!("{} ", tags::escape(m)))
            .unwrap_or_default();
        format!(
            "{}{marker}<input>{src}{}</input></{}>",
            block.open_tag(),
            rewrite_pictures(&block.inline, |s| absolute(base, s)),
            block.tag
        )
    };
    if node.children.is_empty() {
        FfonElement::new_str(key)
    } else {
        FfonElement::new_obj(key)
    }
}

/// The block a paragraph becomes when `text` is typed into it: its text, or for a
/// picture its description, the block's tag and classes kept. Typed text
/// (`plain`) keeps the paragraph's formatting where it was not changed. Replayed
/// text is the paragraph's markup as it was.
fn edited_block(block: Block, text: &str, base: &Path, plain: bool) -> Block {
    if block.is_picture() {
        let (src, _) = block.picture().unwrap_or_default();
        return Block {
            inline: doc::image_tag(&src, text.trim()),
            ..block
        };
    }
    if plain {
        let mut rich = rich::Rich::parse(&block.inline);
        rich.edit(text);
        return Block {
            inline: rich.to_markup(),
            ..block
        };
    }
    Block {
        inline: rewrite_pictures(text, |s| relative(base, s)),
        ..block
    }
}

/// A new paragraph of `text`: plain text as typed, or a replayed row's block.
fn new_block(text: &str, base: &Path, plain: bool) -> Block {
    if plain {
        return Block {
            inline: rich::Rich::from_plain(text).to_markup(),
            ..Block::default()
        };
    }
    let mut block = Block::parse(text.trim());
    block.inline = rewrite_pictures(&block.inline, |s| relative(base, s));
    block
}

/// `inline` with the `src` of every `<img>` passed through `f`.
pub fn rewrite_pictures(inline: &str, f: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(inline.len());
    let mut rest = inline;
    while let Some(at) = rest.find("<img") {
        let (before, tag_on) = rest.split_at(at);
        out.push_str(before);
        let end = tag_on.find('>').map_or(tag_on.len(), |e| e + 1);
        let (tag, after) = tag_on.split_at(end);
        out.push_str(&rewrite_src(tag, &f));
        rest = after;
    }
    out.push_str(rest);
    out
}

fn rewrite_src(tag: &str, f: &impl Fn(&str) -> String) -> String {
    let Some(at) = tag.find("src=") else {
        return tag.to_owned();
    };
    let value_at = at + 4;
    let Some(quote) = tag[value_at..]
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\''))
    else {
        return tag.to_owned();
    };
    let start = value_at + 1;
    let Some(len) = tag[start..].find(quote) else {
        return tag.to_owned();
    };
    format!(
        "{}{}{}",
        &tag[..start],
        f(&tag[start..start + len]),
        &tag[start + len..]
    )
}

/// Whether a picture's `src` is an address rather than a file.
fn is_address(src: &str) -> bool {
    src.contains("://") || src.starts_with("asset:") || src.starts_with("data:")
}

/// A picture's `src` as a path on this computer.
pub fn absolute(base: &Path, src: &str) -> String {
    if src.is_empty() || is_address(src) {
        return src.to_owned();
    }
    layout::resolve(base, src).to_string_lossy().into_owned()
}

/// A picture's path as the document keeps it: relative to its folder when it is
/// in it, with `/` between folders.
pub fn relative(base: &Path, src: &str) -> String {
    if is_address(src) {
        return src.to_owned();
    }
    match Path::new(src).strip_prefix(base) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        _ => src.to_owned(),
    }
}

/// The list rows of the paragraph at `path`, below the document's own row: the
/// top level has its header node as the first row, and every level below has a
/// header row first, so an item's row is its position plus one.
fn rows_of(path: &[usize]) -> Vec<u32> {
    path.iter()
        .enumerate()
        .map(|(depth, &pos)| if depth == 0 { pos } else { pos + 1 } as u32)
        .collect()
}

/// [`rows_of`] backwards: the paragraph the list rows lead to, as far as they
/// name one.
fn paragraph_of_rows(rows: &[usize]) -> Vec<usize> {
    let mut path = Vec::new();
    for (depth, &row) in rows.iter().enumerate() {
        let pos = if depth == 0 {
            Some(row)
        } else {
            row.checked_sub(1)
        };
        match pos {
            Some(pos) if !(depth == 0 && pos == 0) => path.push(pos),
            _ => break,
        }
    }
    path
}

fn dotted(path: &[usize]) -> String {
    path.iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

fn undotted(text: &str) -> Option<Vec<usize>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    text.split('.').map(|p| p.parse().ok()).collect()
}

/// `path`'s file name, for messages.
fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// A message in the user's language.
fn t(key: &str, args: &[(&str, String)]) -> String {
    let mut a = localize::Args::new();
    for (k, v) in args {
        a.set(k, v.clone());
    }
    localize::t_args(key, &a)
}

fn payload_text(entry: &ProviderOp) -> Option<String> {
    sicompass_sdk::plugin::decode_one(&entry.payload)?
        .as_str()
        .map(str::to_owned)
}

/// A node op's payload: the file, then the parent's path (child positions joined
/// by `.`), the position, and the subtree as base64 `.ff` bytes.
fn decode_op(text: &str) -> Option<(PathBuf, Vec<usize>, usize, Node)> {
    let (file, rest) = text.split_once('\n')?;
    let mut parts = rest.splitn(3, ';');
    let parent = undotted(parts.next()?)?;
    let pos = parts.next()?.parse().ok()?;
    let node = ff::decode(&B64.decode(parts.next()?).ok()?).ok()?;
    Some((PathBuf::from(file), parent, pos, node))
}

/// A replace op's payload: the file, the node's path, and the node before and
/// after.
fn decode_replace(text: &str) -> Option<(PathBuf, Vec<usize>, Node, Node)> {
    let (file, rest) = text.split_once('\n')?;
    let mut parts = rest.splitn(3, ';');
    let path = undotted(parts.next()?)?;
    let before = ff::decode(&B64.decode(parts.next()?).ok()?).ok()?;
    let after = ff::decode(&B64.decode(parts.next()?).ok()?).ok()?;
    Some((PathBuf::from(file), path, before, after))
}

/// A trash op's snapshot.
fn decode_snapshot(entry: &ProviderOp) -> Option<FsSideEffect> {
    let payload = sicompass_sdk::plugin::decode_one(&entry.payload)?;
    let bytes = B64.decode(payload.as_str()?).ok()?;
    fs_snapshot::decode(&bytes)
}

/// Whether this user may write to `path`, a folder (`dir`) or a file.
#[cfg(unix)]
fn may_write(path: &Path, dir: bool) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let mode = if dir {
        libc::W_OK | libc::X_OK
    } else {
        libc::W_OK
    };
    // SAFETY: a valid C string, which `access` only reads.
    if unsafe { libc::access(c.as_ptr(), mode) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(unix))]
fn may_write(_path: &Path, _dir: bool) -> std::io::Result<()> {
    Ok(())
}

fn home_dir() -> Option<PathBuf> {
    std::env::home_dir()
}

// ---------------------------------------------------------------------------
// The plugin
// ---------------------------------------------------------------------------

impl Plugin for WordProcessor {
    fn new() -> Self {
        WordProcessor::new_at(
            files::resolve_folder("", home_dir().as_deref()),
            Box::new(HostDesktop),
        )
    }

    fn describe(&self) -> Descriptor {
        Descriptor {
            name: "wordprocessor".to_owned(),
            display_name: t("wordprocessor-display-name", &[]),
            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            stable_root_key: true,
            // The text editor's way of editing a `.ff` tree: `<src=N>` rows,
            // `<srcins=M>` inserts, `commit_edit` and `delete_item`.
            has_editor_semantics: true,
            path_is_filesystem: true,
            dashboard_kind: DashboardKind::Interactive,
            ..Default::default()
        }
    }

    fn init(&mut self) {
        let setting = sicompass_sdk::plugin::host::get_setting("wordprocessorPath");
        let root = files::resolve_folder(setting.as_deref().unwrap_or(""), home_dir().as_deref());
        self.set_root(root);
    }

    fn cleanup(&mut self) {
        let _ = std::fs::remove_dir_all(&self.cache);
    }

    fn on_setting_change(&mut self, key: &str, value: &str) {
        if key == "wordprocessorPath" {
            let root = files::resolve_folder(value, home_dir().as_deref());
            if root != self.root {
                self.set_root(root);
                self.refresh = true;
            }
        }
    }

    fn poll(&mut self) -> PollResult {
        let needs_refresh = std::mem::take(&mut self.refresh);
        PollResult {
            at_root: self.at_root(),
            needs_refresh,
            error: self.error.take(),
            announcement: self.announcement.take(),
            navigation_request: self.navigation.take(),
            structural_edit_here: true,
            dashboard_here: true,
            ..Default::default()
        }
    }

    fn fetch(&mut self) -> Vec<FfonElement> {
        if self.file.is_some() {
            let inner = self.inner.clone();
            return self.file_rows(&inner);
        }
        match Self::folder_rows(&self.dir) {
            Ok(rows) => rows,
            Err(e) => {
                self.fail(
                    "wordprocessor-folder-missing",
                    &[
                        ("path", self.dir.display().to_string()),
                        ("err", e.to_string()),
                    ],
                );
                Vec::new()
            }
        }
    }

    fn push_path(&mut self, segment: &str) {
        if self.file.is_some() {
            self.inner = self.child_path(segment);
        } else {
            let name = self.entry_name(segment);
            let candidate = self.dir.join(&name);
            if candidate.is_dir() {
                self.dir = candidate;
            } else if candidate.is_file() && files::is_document(&name) {
                self.open_file(&candidate);
            }
        }
        self.sync_path_str();
    }

    fn pop_path(&mut self) {
        if !self.inner.is_empty() {
            self.inner.pop();
        } else if self.file.is_some() {
            self.file = None;
        } else if self.dir != self.root {
            self.dir.pop();
        }
        self.sync_path_str();
    }

    fn current_path(&self) -> &str {
        &self.path_str
    }

    /// A path [`WordProcessor::current_path`] rendered. Anything outside the word
    /// processor's folder (`/`, which the app sends for the top) is the top.
    fn set_current_path(&mut self, path: &str) {
        self.dir = self.root.clone();
        self.file = None;
        self.inner.clear();
        let rel = Path::new(path)
            .strip_prefix(&self.root)
            .map(Path::to_owned)
            .unwrap_or_default();
        for part in rel.components() {
            let part = part.as_os_str().to_string_lossy();
            let part = part.as_ref();
            if self.file.is_some() {
                self.inner = self.child_path(part);
                continue;
            }
            let next = self.dir.join(part);
            if next.is_dir() {
                self.dir = next;
            } else if next.is_file() && files::is_document(part) {
                self.open_file(&next);
            } else {
                break;
            }
        }
        self.sync_path_str();
    }

    /// The row the list was on when it came to the current path, as the level
    /// above renders it.
    fn fetch_subtree_parent_key(&mut self) -> Option<String> {
        let (rows, pos) = match (&self.file, self.inner.split_last()) {
            (Some(_), Some((&last, _))) if is_radio(last) => {
                // The header's rows: the hash, then the radio groups.
                let row = 1 + RADIOS.iter().position(|(l, _, _)| *l == last).unwrap_or(0);
                (self.file_rows(&[HEADER]), row)
            }
            (Some(_), Some((&last, parent))) => {
                let parent = parent.to_vec();
                // The first row of a level is its header. At the top the header
                // is node 0, below it comes before the level's items.
                let row = if last == HEADER {
                    0
                } else if parent.is_empty() {
                    last
                } else {
                    last + 1
                };
                (self.file_rows(&parent), row)
            }
            (Some(d), None) => {
                let name = file_name(&d.path);
                let pos = files::list(&self.dir)
                    .ok()?
                    .iter()
                    .position(|e| e.name == name)?;
                (Self::folder_rows(&self.dir).ok()?, pos)
            }
            (None, _) if self.dir != self.root => {
                let parent = self.dir.parent()?.to_owned();
                let name = file_name(&self.dir);
                let pos = files::list(&parent)
                    .ok()?
                    .iter()
                    .position(|e| e.name == name)?;
                (Self::folder_rows(&parent).ok()?, pos)
            }
            (None, _) => return None,
        };
        rows.get(pos).map(|row| key_of(row).to_owned())
    }

    fn commit_edit(&mut self, old: &str, new: &str) -> bool {
        let old_inner = tags::extract_input(old).unwrap_or_else(|| old.to_owned());
        // The app sends what was typed as it was typed. Only an undo or redo
        // replays whole rows, as both `old` and `new`.
        let replayed = tags::extract_input(old).and_then(|_| tags::extract_input(new));
        let text = match &replayed {
            Some(inner) => tags::strip_display(inner),
            None => new.to_owned(),
        };
        if self.in_settings() {
            return self.edit_setting(&old_inner, &text);
        }
        if self.file.is_some() {
            let taken_out = replayed
                .as_deref()
                .and_then(tags::extract_src_insert)
                .is_some();
            return self.edit_file(&old_inner, &text, taken_out, replayed.is_none());
        }
        if old_inner.is_empty() {
            return !text.trim().is_empty() && self.create(&text);
        }
        self.rename(&old_inner, &text)
    }

    fn create_file(&mut self, name: &str) -> bool {
        self.file.is_none() && self.create(name)
    }

    fn create_directory(&mut self, name: &str) -> bool {
        self.file.is_none() && self.create(&format!("{name}:"))
    }

    fn delete_item(&mut self, name: &str) -> bool {
        if self.file.is_none() {
            return self.trash(name);
        }
        if self.in_settings() {
            // A setting of this version's is always there. One of another's goes.
            let text = tags::strip_display(&tags::extract_input(name).unwrap_or_default());
            let Some((key, _)) = actions::setting_of(&text) else {
                return false;
            };
            let key = key.to_owned();
            let Some(d) = &self.file else { return false };
            let mut settings = doc::settings(&d.doc.root);
            let before = settings.other.len();
            settings.other.retain(|(k, _)| *k != key);
            return settings.other.len() != before && self.set_settings(settings);
        }
        if !self.writable() || !self.in_nodes() {
            return false;
        }
        let Some(path) = self.paragraph_of_row(name) else {
            return false;
        };
        let Some(d) = self.file.as_mut() else {
            return false;
        };
        let file = d.path.clone();
        let (pos, parent) = path
            .split_last()
            .map(|(p, rest)| (*p, rest.to_vec()))
            .unwrap_or_default();
        let Some(node) = d.doc.remove(&parent, pos) else {
            return false;
        };
        if !self.save() {
            return false;
        }
        self.record_node(
            OP_DELETE,
            &file,
            &parent,
            pos,
            &node,
            "wordprocessor-op-delete",
        );
        true
    }

    /// Why nothing can be added or changed here.
    fn cannot_add_here(&mut self) -> Option<String> {
        match &self.file {
            Some(d) if d.read_only => Some(t(
                "wordprocessor-error-read-only",
                &[("file", file_name(&d.path))],
            )),
            Some(d) => {
                let err = may_write(&d.path, false).err()?;
                Some(t(
                    "wordprocessor-error-change-here",
                    &[("file", file_name(&d.path)), ("err", err.to_string())],
                ))
            }
            None => {
                let err = may_write(&self.dir, true).err()?;
                Some(t(
                    "wordprocessor-error-add-here",
                    &[
                        ("path", self.dir.display().to_string()),
                        ("err", err.to_string()),
                    ],
                ))
            }
        }
    }

    fn take_timeline_entries(&mut self) -> Vec<ProviderOp> {
        std::mem::take(&mut self.timeline)
    }

    fn undo(&mut self, entry: &ProviderOp) -> Result<(), String> {
        match entry.command.as_str() {
            OP_INSERT => self.replay(entry, false),
            OP_DELETE => self.replay(entry, true),
            OP_REPLACE => self.replay_replace(entry, true),
            OP_TRASH => self.untrash(entry),
            _ => Ok(()),
        }
    }

    fn redo(&mut self, entry: &ProviderOp) -> Result<(), String> {
        match entry.command.as_str() {
            OP_INSERT => self.replay(entry, true),
            OP_DELETE => self.replay(entry, false),
            OP_REPLACE => self.replay_replace(entry, false),
            OP_TRASH => self.retrash(entry),
            _ => Ok(()),
        }
    }

    /// The commands by their label, in the user's language: the app shows a
    /// command as it is named here. [`Plugin::handle_command`] takes the label
    /// back (or the id).
    fn commands(&self) -> Vec<String> {
        self.command_ids()
            .iter()
            .map(|id| self.command_label(id))
            .collect()
    }

    fn command_label(&self, cmd: &str) -> String {
        t(&format!("wordprocessor-cmd-{cmd}"), &[])
    }

    /// Always `None`: each command acts at once and says what it did.
    fn handle_command(
        &mut self,
        cmd: &str,
        elem_key: &str,
        _elem_type: i32,
    ) -> Result<Option<FfonElement>, String> {
        let id = command_ids(true)
            .into_iter()
            .find(|id| self.command_label(id) == cmd)
            .unwrap_or_else(|| cmd.to_owned());
        self.run_command(&id, elem_key);
        Ok(None)
    }

    /// The page size, orientation and font radios in the header.
    fn on_radio_change(&mut self, group: &str, value: &str) {
        if !self.in_radios() {
            return;
        }
        let Some(d) = &self.file else { return };
        let mut settings = doc::settings(&d.doc.root);
        let value = tags::strip_display(value);
        let set = if group == t("wordprocessor-setting-size", &[]) {
            settings.set(doc::KEY_SIZE, &value)
        } else if group == t("wordprocessor-setting-orientation", &[]) {
            let orientation = doc::ORIENTATIONS
                .iter()
                .find(|o| t(&format!("wordprocessor-orientation-{o}"), &[]) == value)
                .copied()
                .unwrap_or(value.as_str());
            settings.set(doc::KEY_ORIENTATION, orientation)
        } else if group == t("wordprocessor-setting-font", &[]) {
            settings.set(doc::KEY_FONT, &value)
        } else if group == t("wordprocessor-setting-heading-font", &[]) {
            let family = if value == t("wordprocessor-font-same", &[]) {
                ""
            } else {
                value.as_str()
            };
            settings.set(doc::KEY_HEADING_FONT, family)
        } else {
            false
        };
        if set && self.set_settings(settings) {
            self.say(t("wordprocessor-say-done", &[("what", value)]));
        }
        self.refresh = true;
    }

    // ---- Ctrl+: in a field ------------------------------------------------------

    fn field_actions(&mut self, field: &FieldContext) -> Vec<ListItem> {
        let Some(d) = &self.file else {
            return Vec::new();
        };
        if d.read_only || !self.in_nodes() || field.row.contains("class=\"picture") {
            return Vec::new();
        }
        let pictures = files::pictures(&d.base(), PICTURE_DEPTH);
        Self::action_items(actions::paragraph_actions(field, &pictures))
    }

    /// The field shows text only, so an action changes the paragraph itself and
    /// saves it, what was typed so far with it. The field stays as it was, the
    /// same text highlighted, and the list shows the change once Insert ends.
    fn apply_field_action(&mut self, data: &str, field: &FieldContext) -> Option<Edited> {
        let action = Action::from_data(data)?;
        let path = self.paragraph_of_row(&field.row)?;
        let done = match &action {
            Action::Format(format) => {
                let (from, to) = field.selection()?;
                let (from, to) = (
                    rich::char_offset(&field.text, from),
                    rich::char_offset(&field.text, to),
                );
                self.change_node(&path, "wordprocessor-op-format", |node| {
                    let mut block = Block::parse(&node.content);
                    if block.is_picture() {
                        return Err("wordprocessor-error-picture-style");
                    }
                    let mut text = rich::Rich::parse(&block.inline);
                    text.edit(&field.text);
                    text.format(from, to, format);
                    block.inline = text.to_markup();
                    node.content = block.to_content();
                    Ok(())
                })
            }
            Action::Picture(src) => self.picture_after(&path, src, &field.text),
        };
        if done {
            let what = action_label(&action);
            self.say(t("wordprocessor-say-done", &[("what", what)]));
            self.refresh = true;
        }
        Some(Edited {
            text: field.text.clone(),
            caret: field.caret,
            anchor: field.anchor,
        })
    }

    // ---- The page ---------------------------------------------------------------

    fn dashboard_render(&mut self, cols: u16, rows: u16) -> Frame {
        canvas::needs_newer_app(cols, rows, &t("wordprocessor-needs-newer-app", &[])).into()
    }

    fn set_dashboard_entry(&mut self, path: &[u32]) {
        self.entry_path = path.iter().map(|&i| i as usize).collect();
    }

    fn enter_dashboard(&mut self) {
        self.open_page();
    }

    fn leave_dashboard(&mut self) {
        self.page = None;
        self.page_file = None;
        self.refresh = true;
    }

    fn canvas_spec(&mut self) -> Option<CanvasSpec> {
        if self.page.is_none() {
            self.open_page();
        }
        // With no page there is still a canvas, whose first frame leaves it. With
        // none the app would ask for `dashboard_render`, which is what an app too
        // old for a canvas shows, and which nothing leaves.
        Some(match self.page.as_mut() {
            Some(page) => page.spec(),
            None => CanvasSpec {
                size: canvas::CanvasSize::Fill,
                sprites: Vec::new(),
                sounds: Vec::new(),
                smooth: true,
                description: t("wordprocessor-say-no-document", &[]),
            },
        })
    }

    fn canvas_frame(&mut self, input: CanvasInput) -> CanvasFrame {
        let Some(view) = self.page.as_mut() else {
            return CanvasFrame {
                leave: true,
                ..CanvasFrame::default()
            };
        };
        let (frame, asked) = view.frame(&input);
        if asked == page::Asked::Leave {
            self.leave_page();
        }
        frame
    }
}

#[cfg(test)]
mod tests;
