//! The plugin as the app drives it: rows, paths, edits, the header's settings,
//! commands, Ctrl+: in a field, undo, the page and saving as, on documents in a
//! temporary folder. Laid out in the app's font only, so nothing depends on the
//! fonts installed.

use std::cell::RefCell;
use std::path::PathBuf;

use super::*;
use sicompass_sdk::DashboardKeysym;
use sicompass_sdk::canvas::{CanvasEvent, CanvasOp, CanvasSize};

/// A trash that keeps each item in a folder of its own, so no test ever puts a
/// fixture in the developer's real trash.
#[derive(Default)]
struct FakeDesktop(RefCell<Vec<(PathBuf, PathBuf, tempfile::TempDir)>>);

impl Desktop for FakeDesktop {
    fn trash(&self, path: &Path) -> Result<(), String> {
        std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("item");
        std::fs::rename(path, &kept).map_err(|e| e.to_string())?;
        self.0.borrow_mut().push((path.to_path_buf(), kept, dir));
        Ok(())
    }

    fn restore(&self, path: &Path) -> Result<(), String> {
        let mut items = self.0.borrow_mut();
        let at = items
            .iter()
            .rposition(|(orig, _, _)| orig == path)
            .ok_or("not in the trash")?;
        let (orig, kept, _dir) = items.remove(at);
        std::fs::rename(kept, orig).map_err(|e| e.to_string())
    }
}

fn open_at(root: &Path) -> WordProcessor {
    WordProcessor::new_at(root.to_owned(), Box::new(FakeDesktop::default())).with_app_font_only()
}

fn key_of(e: &FfonElement) -> String {
    match e {
        FfonElement::Str(s) => s.clone(),
        FfonElement::Obj(o) => o.key.clone(),
    }
}

/// The rows as the app keeps them: the style sheet is taken out as it arrives.
fn rows(w: &mut WordProcessor) -> Vec<String> {
    w.fetch()
        .iter()
        .map(key_of)
        .filter(|r| !r.starts_with("<style>"))
        .collect()
}

/// A row as it reads in a list of markup: its tags and markup left out.
fn read(row: &str) -> String {
    sicompass_sdk::markup::plain(&tags::strip_display(row))
}

/// The rows as they read.
fn shown(w: &mut WordProcessor) -> Vec<String> {
    rows(w).iter().map(|r| read(r)).collect()
}

/// The row whose text (tags left out) is `text`.
fn row(w: &mut WordProcessor, text: &str) -> String {
    rows(w)
        .into_iter()
        .find(|r| read(r) == text)
        .unwrap_or_else(|| panic!("no row {text:?} in {:?}", shown(w)))
}

/// Right on the row reading `text`: the app pushes the inside of its input.
fn right(w: &mut WordProcessor, text: &str) {
    let r = row(w, text);
    w.push_path(&tags::extract_input(&r).unwrap_or_else(|| tags::strip_display(&r)));
}

/// What the app hands `commit_edit` as `old` for the row reading `text`.
fn old_of(w: &mut WordProcessor, text: &str) -> String {
    tags::extract_input(&row(w, text)).expect("an input")
}

fn tree(w: &WordProcessor) -> Node {
    let path = w.file.as_ref().expect("a document").path.clone();
    ff::decode(&std::fs::read(path).unwrap()).unwrap()
}

/// The open document's tree, as it is in memory.
fn tree_of(w: &WordProcessor) -> Node {
    w.file.as_ref().expect("a document").doc.root.clone()
}

/// A document `a.ff`: the header, a title, a numbered list of two items, and a
/// paragraph. In pre-order: header 0 and its 7 settings 1 to 7, the title 8,
/// Steps 9, its items 10 and 11, Last 12.
fn sample() -> Node {
    Node::branch(
        "",
        vec![
            Settings::default().to_header(),
            Node::new(r#"<p class="title">Notes</p>"#),
            Node::branch(
                r#"<p class="numbers">Steps</p>"#,
                vec![Node::new("<p>Open it</p>"), Node::new("<p>Read it</p>")],
            ),
            Node::new("<p>Last</p>"),
        ],
    )
}

/// A folder with `a.ff`, a picture, a folder `sub` and a text file the plugin
/// leaves out. The word processor opens on it.
fn setup() -> (tempfile::TempDir, WordProcessor) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ff"), ff::encode(&sample()).unwrap()).unwrap();
    std::fs::write(dir.path().join("notes.txt"), b"x").unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    image::RgbaImage::from_pixel(4, 2, image::Rgba([200, 0, 0, 255]))
        .save(dir.path().join("cat.png"))
        .unwrap();
    let w = open_at(dir.path());
    (dir, w)
}

/// Inside `a.ff`.
fn in_document() -> (tempfile::TempDir, WordProcessor) {
    let (dir, mut w) = setup();
    right(&mut w, "a.ff");
    (dir, w)
}

fn field(text: &str, caret: usize, anchor: Option<usize>, row: &str) -> FieldContext {
    FieldContext {
        text: text.to_owned(),
        caret,
        anchor,
        row: row.to_owned(),
    }
}

// ---- Folders -------------------------------------------------------------------------------

#[test]
fn a_folder_lists_its_folders_and_documents_only() {
    let (dir, mut w) = setup();
    std::fs::write(dir.path().join("b.docx"), b"").unwrap();
    std::fs::write(dir.path().join("c.odt"), b"").unwrap();
    assert_eq!(shown(&mut w), ["sub", "a.ff", "b.docx", "c.odt"]);
}

#[test]
fn a_new_document_has_a_header_and_a_paragraph_to_type_into() {
    let (dir, mut w) = setup();
    assert!(w.commit_edit("", "letter"));
    let made = ff::decode(&std::fs::read(dir.path().join("letter.ff")).unwrap()).unwrap();
    assert!(doc::has_header(&made));
    assert_eq!(made.children[1].content, "<p></p>");
    assert!(w.commit_edit("", "drafts:"));
    assert!(dir.path().join("drafts").is_dir());
}

#[test]
fn a_file_goes_to_the_trash_and_comes_back_with_undo() {
    let (dir, mut w) = setup();
    let r = row(&mut w, "a.ff");
    assert!(w.delete_item(&r));
    assert!(!dir.path().join("a.ff").exists());
    let op = w.take_timeline_entries().pop().unwrap();
    w.undo(&op).unwrap();
    assert!(dir.path().join("a.ff").exists());
}

// ---- Rows ----------------------------------------------------------------------------------

#[test]
fn a_document_shows_its_header_then_its_paragraphs_in_their_blocks() {
    let (_dir, mut w) = in_document();
    let all = w.fetch();
    let sheet = key_of(all.last().unwrap());
    // Last, so taking it out moves no row: the app's cursor counts without it.
    assert!(sheet.starts_with("<style>"), "the style sheet comes last");
    assert!(sheet.contains("p.title"));
    assert_eq!(shown(&mut w), ["header", "Notes", "Steps", "Last"]);
    let r = rows(&mut w);
    assert_eq!(r[1], r#"<p class="title"><input><src=8>Notes</input></p>"#);
    assert!(
        matches!(all[2], FfonElement::Obj(_)),
        "a paragraph with items opens"
    );
    assert!(matches!(all[4], FfonElement::Str(_)));
}

#[test]
fn list_items_are_a_level_of_their_own_with_their_markers() {
    let (_dir, mut w) = in_document();
    right(&mut w, "Steps");
    assert_eq!(w.current_path().rsplit(['/', '\\']).next(), Some("@2"));
    assert_eq!(shown(&mut w), ["header", "1. Open it", "2. Read it"]);
    assert_eq!(rows(&mut w)[1], "<p>1. <input><src=10>Open it</input></p>");
    right(&mut w, "header");
    assert!(shown(&mut w)[0].starts_with("sha256: "));
    assert_eq!(
        rows(&mut w).len(),
        1,
        "below the top a header is only its hash"
    );
}

#[test]
fn a_restored_tab_walks_back_to_where_it_was() {
    let (_dir, mut w) = in_document();
    right(&mut w, "Steps");
    let path = w.current_path().to_owned();
    let key = w.fetch_subtree_parent_key();
    let mut again = open_at(&w.root.clone());
    again.set_current_path(&path);
    assert_eq!(again.current_path(), path);
    assert_eq!(again.fetch_subtree_parent_key(), key);
    assert_eq!(read(&key.unwrap()), "Steps");
}

#[test]
fn a_restored_tab_finds_the_header_and_a_list_inside_a_list() {
    let (dir, _) = setup();
    let mut nested = sample();
    nested.children[2].children[1]
        .children
        .push(Node::new("<p>Twice</p>"));
    std::fs::write(dir.path().join("a.ff"), ff::encode(&nested).unwrap()).unwrap();
    for walk in [&["header"][..], &["Steps", "2. Read it"][..]] {
        let mut w = open_at(dir.path());
        right(&mut w, "a.ff");
        for step in walk {
            right(&mut w, step);
        }
        let key = w.fetch_subtree_parent_key().unwrap();
        assert!(read(&key).ends_with(walk.last().unwrap()), "{key}");
    }
}

// ---- Editing -------------------------------------------------------------------------------

/// The field shows text and no tags, so what comes back is text: a typed `<b>` is
/// three characters.
#[test]
fn editing_a_paragraph_keeps_its_block_round_the_new_text() {
    let (_dir, mut w) = in_document();
    let old = old_of(&mut w, "Notes");
    assert!(w.commit_edit(&old, "My <b>notes"));
    assert_eq!(
        tree(&w).children[1].content,
        r#"<p class="title">My \<b\>notes</p>"#
    );
    let r = rows(&mut w);
    let field = tags::extract_input(&r[1]).unwrap();
    assert_eq!(sicompass_sdk::markup::field_text(&field), "My <b>notes");
}

/// Formatting stays where the text round it is typed, and typing at the end of
/// a bold word goes on in bold.
#[test]
fn typing_keeps_the_formatting_round_it() {
    let (_dir, mut w) = in_document();
    let r = row(&mut w, "Last");
    let f = field("Last word", 9, Some(5), &r);
    w.apply_field_action("bold", &f).unwrap();
    assert_eq!(tree(&w).children[3].content, "<p>Last <b>word</b></p>");
    // Typed at three places before Enter.
    let old = old_of(&mut w, "Last word");
    assert!(w.commit_edit(&old, "The Last big word!"));
    assert_eq!(
        tree(&w).children[3].content,
        "<p>The Last big <b>word!</b></p>"
    );
}

#[test]
fn a_new_paragraph_goes_where_ctrl_a_says_and_never_above_the_header() {
    let (_dir, mut w) = in_document();
    // Ctrl+A on Last (node 12): `<srcins=13>`.
    assert!(w.commit_edit("<srcins=13>", "After"));
    assert_eq!(tree(&w).children[4].content, "<p>After</p>");
    // Ctrl+I on the first paragraph would be before the header: it goes after it.
    assert!(w.commit_edit("<srcins=0>", "Top"));
    let t = tree(&w);
    assert!(doc::has_header(&t));
    assert_eq!(t.children[1].content, "<p>Top</p>");
    // Undo takes it out again.
    let op = w.take_timeline_entries().pop().unwrap();
    w.undo(&op).unwrap();
    assert_eq!(
        tree(&w).children[1].content,
        r#"<p class="title">Notes</p>"#
    );
}

#[test]
fn a_deleted_paragraph_comes_back_with_its_items() {
    let (_dir, mut w) = in_document();
    let r = row(&mut w, "Steps");
    assert!(w.delete_item(&r));
    assert_eq!(tree(&w).children.len(), 3);
    let op = w.take_timeline_entries().pop().unwrap();
    w.undo(&op).unwrap();
    assert_eq!(tree(&w).children[2].children.len(), 2);
    w.redo(&op).unwrap();
    assert_eq!(tree(&w).children.len(), 3);
}

/// Last emptied, then made the picture cat.png with Ctrl+:.
fn last_a_picture(w: &mut WordProcessor) {
    let old = old_of(w, "Last");
    assert!(w.commit_edit(&old, ""));
    let r = rows(w).pop().unwrap();
    let f = field("", 0, None, &r);
    let items = w.field_actions(&f);
    assert_eq!(items[0].label, "picture: cat.png");
    w.apply_field_action(&items[0].data, &f).unwrap();
}

#[test]
fn a_picture_is_kept_relative_and_shown_where_it_is() {
    let (dir, mut w) = in_document();
    let abs = dir.path().join("cat.png").display().to_string();
    last_a_picture(&mut w);
    assert_eq!(
        tree(&w).children[3].content,
        r#"<div class="picture medium"><img src="cat.png" alt="cat"></div>"#
    );
    let r = rows(&mut w).pop().unwrap();
    assert!(r.contains(&format!(r#"src="{abs}""#)), "{r}");
    // Its field is its description.
    assert_eq!(
        tags::strip_display(&tags::extract_input(&r).unwrap()),
        "cat"
    );
    let old = tags::extract_input(&r).unwrap();
    assert!(w.commit_edit(&old, "a red cat"));
    assert_eq!(
        tree(&w).children[3].content,
        r#"<div class="picture medium"><img src="cat.png" alt="a red cat"></div>"#
    );
}

#[test]
fn pictures_in_text_are_shown_absolute_and_kept_relative() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let abs = base.join("p").join("c.png").display().to_string();
    let shown = rewrite_pictures(r#"a <img src="p/c.png" alt="c"> b"#, |s| absolute(base, s));
    assert_eq!(shown, format!(r#"a <img src="{abs}" alt="c"> b"#));
    let kept = rewrite_pictures(&shown, |s| relative(base, s));
    assert_eq!(kept, r#"a <img src="p/c.png" alt="c"> b"#);
    assert_eq!(relative(base, "https://x/y.png"), "https://x/y.png");
    let elsewhere = std::env::temp_dir()
        .join("elsewhere.png")
        .display()
        .to_string();
    assert_eq!(relative(base, &elsewhere), elsewhere);
}

// ---- The header ------------------------------------------------------------------------------

#[test]
fn the_header_holds_the_hash_and_the_settings() {
    let (_dir, mut w) = in_document();
    right(&mut w, "header");
    assert!(w.in_settings());
    let r = rows(&mut w);
    assert!(tags::strip_display(&r[0]).starts_with("sha256: "));
    let all = w.fetch();
    let FfonElement::Obj(size) = &all[1] else {
        panic!("page size is a radio group")
    };
    assert_eq!(size.key, "<radio>page size");
    assert_eq!(key_of(&size.children[0]), tags::format_checked("A4"));
    let FfonElement::Obj(orientation) = &all[2] else {
        panic!()
    };
    assert_eq!(
        key_of(&orientation.children[0]),
        tags::format_checked("portrait")
    );
    assert!(r.contains(&"<input>margin: 25mm</input>".to_owned()));
    // The fonts are radio groups of the computer's fonts.
    let FfonElement::Obj(font) = &all[3] else {
        panic!("the font is a radio group")
    };
    assert_eq!(font.key, "<radio>font");
    assert_eq!(
        key_of(&font.children[0]),
        tags::format_checked("Liberation Serif"),
        "the document's font, though not installed, stays the one chosen"
    );
    let FfonElement::Obj(heading) = &all[4] else {
        panic!("the heading font is a radio group")
    };
    assert_eq!(heading.key, "<radio>heading font");
    assert_eq!(
        key_of(&heading.children[0]),
        tags::format_checked("same as the text")
    );
    assert!(!r.iter().any(|row| row.contains("font: ")));
    // With no fonts looked up, Liberation Serif stands in as the app's own.
    assert!(
        shown(&mut w)
            .iter()
            .any(|s| s.starts_with("Liberation Serif is not installed"))
    );
}

#[test]
fn a_setting_is_edited_as_a_name_and_a_value_and_undone() {
    let (_dir, mut w) = in_document();
    right(&mut w, "header");
    assert!(w.commit_edit("margin: 25mm", "margin: 20mm"));
    assert_eq!(doc::settings(&tree(&w)).margin_mm, 20.0);
    // A value that does not read changes nothing and says why.
    assert!(!w.commit_edit("margin: 20mm", "margin: wide"));
    assert!(w.poll().error.unwrap().contains("wide"));
    // A setting this version does not know is kept.
    assert!(w.commit_edit("<srcins=8>", "columns: 2"));
    assert_eq!(
        doc::settings(&tree(&w)).other,
        [("columns".to_owned(), "2".to_owned())]
    );
    assert!(rows(&mut w).contains(&"<input>columns: 2</input>".to_owned()));
    let ops = w.take_timeline_entries();
    for op in ops.iter().rev() {
        w.undo(op).unwrap();
    }
    let s = doc::settings(&tree(&w));
    assert_eq!((s.margin_mm, s.other.len()), (25.0, 0));
}

#[test]
fn the_page_size_and_orientation_are_radios() {
    let (_dir, mut w) = in_document();
    right(&mut w, "header");
    w.on_radio_change("page size", "Letter");
    w.on_radio_change("orientation", "landscape");
    let s = doc::settings(&tree(&w));
    assert_eq!((s.size.as_str(), s.landscape), ("Letter", true));
    assert_eq!(w.take_timeline_entries().len(), 2, "each undoable");
}

#[test]
fn a_radio_group_is_a_level_of_its_choices() {
    let (_dir, mut w) = in_document();
    right(&mut w, "header");
    // Right on the group, as the app pushes it.
    w.push_path("<radio>page size");
    assert!(w.current_path().ends_with("@size"));
    let choices = rows(&mut w);
    assert_eq!(choices[0], tags::format_checked("A4"));
    assert_eq!(choices.len(), doc::PAGE_SIZES.len());
    w.on_radio_change("page size", "Legal");
    assert_eq!(doc::settings(&tree(&w)).size, "Legal");
    assert_eq!(rows(&mut w)[3], tags::format_checked("Legal"));
    // A restored tab finds the group again.
    let path = w.current_path().to_owned();
    let key = w.fetch_subtree_parent_key();
    assert_eq!(key.as_deref(), Some("<radio>page size"));
    let mut again = open_at(&w.root.clone());
    again.set_current_path(&path);
    assert_eq!(rows(&mut again).len(), doc::PAGE_SIZES.len());
    // Nothing is typed into a choice.
    assert!(!w.commit_edit("A4", "A3"));
    w.pop_path();
    assert!(w.in_settings());
}

#[test]
fn a_font_is_picked_from_the_computers_fonts() {
    let (_dir, mut w) = in_document();
    w.families = Some(vec!["DejaVu Serif".into(), "Liberation Sans".into()]);
    right(&mut w, "header");
    right(&mut w, "font");
    assert_eq!(
        shown(&mut w),
        ["Liberation Serif", "DejaVu Serif", "Liberation Sans"]
    );
    w.on_radio_change("font", "Liberation Sans");
    assert_eq!(doc::settings(&tree(&w)).font, "Liberation Sans");
    assert_eq!(
        rows(&mut w)[1],
        tags::format_checked("Liberation Sans"),
        "only installed fonts once the document's is one"
    );
    w.pop_path();
    right(&mut w, "heading font");
    w.on_radio_change("heading font", "DejaVu Serif");
    assert_eq!(doc::settings(&tree(&w)).heading_font, "DejaVu Serif");
    w.on_radio_change("heading font", "same as the text");
    assert_eq!(doc::settings(&tree(&w)).heading_font, "");
    // A restored tab finds the group again.
    let path = w.current_path().to_owned();
    assert!(path.ends_with("@heading-font"), "{path}");
    assert_eq!(
        w.fetch_subtree_parent_key().as_deref(),
        Some("<radio>heading font")
    );
    // Nothing to do with Ctrl+: in the header.
    w.pop_path();
    assert!(w.field_actions(&field("margin: 2", 9, None, "")).is_empty());
}

// ---- Ctrl+: in a paragraph ---------------------------------------------------------------------

/// Every action formats the paragraph, saved at once with what was typed, and
/// leaves the field as it was, the same text highlighted.
#[test]
fn ctrl_colon_on_highlighted_text_formats_the_paragraph() {
    let (_dir, mut w) = in_document();
    let r = row(&mut w, "Last");
    // "Last word" typed, "word" highlighted.
    let f = field("Last word", 9, Some(5), &r);
    let items = w.field_actions(&f);
    let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "bold",
            "italic",
            "underline",
            "highlight",
            "red",
            "blue",
            "green",
            "remove formatting"
        ]
    );
    let expect = [
        ("bold", "<b>word</b>"),
        ("italic", "<i>word</i>"),
        ("underline", "<u>word</u>"),
        ("highlight", r#"<span class="highlight">word</span>"#),
        ("red", r#"<span class="red">word</span>"#),
        ("blue", r#"<span class="blue">word</span>"#),
        ("green", r#"<span class="green">word</span>"#),
    ];
    for (label, inline) in expect {
        let item = items.iter().find(|i| i.label == label).unwrap();
        let e = w.apply_field_action(&item.data, &f).unwrap();
        assert_eq!(
            (e.text.as_str(), e.caret, e.anchor),
            ("Last word", 9, Some(5))
        );
        assert_eq!(
            tree(&w).children[3].content,
            format!("<p>Last {inline}</p>"),
            "{label}"
        );
        assert_eq!(w.poll().announcement.as_deref(), Some(label));
        let plain = items.last().unwrap();
        w.apply_field_action(&plain.data, &f).unwrap();
        assert_eq!(tree(&w).children[3].content, "<p>Last word</p>");
    }
    // Several at once, and a colour replaces a colour.
    for label in ["bold", "red", "highlight", "green"] {
        let item = items.iter().find(|i| i.label == label).unwrap();
        w.apply_field_action(&item.data, &f).unwrap();
    }
    assert_eq!(
        tree(&w).children[3].content,
        r#"<p>Last <span class="green highlight"><b>word</b></span></p>"#
    );
    // The row shows it, and the field it is edited in shows the text.
    let shown_row = row(&mut w, "Last word");
    assert!(shown_row.contains("<b>word</b>"), "{shown_row}");
    assert_eq!(
        sicompass_sdk::markup::field_text(&tags::extract_input(&shown_row).unwrap()),
        "Last word"
    );
    // Each is one undo.
    let ops = w.take_timeline_entries();
    w.undo(ops.last().unwrap()).unwrap();
    assert_eq!(
        tree(&w).children[3].content,
        r#"<p>Last <span class="highlight red"><b>word</b></span></p>"#
    );
}

#[test]
fn an_address_becomes_a_link() {
    let (_dir, mut w) = in_document();
    let r = row(&mut w, "Last");
    let f = field("see www.x.org", 13, Some(4), &r);
    let items = w.field_actions(&f);
    let link = items
        .iter()
        .find(|i| i.label == "link to https://www.x.org")
        .unwrap();
    w.apply_field_action(&link.data, &f).unwrap();
    assert_eq!(
        tree(&w).children[3].content,
        r#"<p>see <a href="https://www.x.org">www.x.org</a></p>"#
    );
}

#[test]
fn nothing_is_formatted_in_a_picture_or_a_read_only_row() {
    let (_dir, mut w) = in_document();
    last_a_picture(&mut w);
    let r = rows(&mut w).pop().unwrap();
    assert!(w.field_actions(&field("cat", 3, Some(0), &r)).is_empty());
}

/// A picture goes in after the paragraph, with what was typed saved first.
#[test]
fn ctrl_colon_with_nothing_highlighted_offers_the_pictures() {
    let (_dir, mut w) = in_document();
    let r = row(&mut w, "Last");
    let f = field("Last one", 8, None, &r);
    let items = w.field_actions(&f);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "picture: cat.png");
    let e = w.apply_field_action(&items[0].data, &f).unwrap();
    assert_eq!(e.text, "Last one");
    let t = tree(&w);
    assert_eq!(t.children[3].content, "<p>Last one</p>");
    assert_eq!(
        t.children[4].content,
        r#"<div class="picture medium"><img src="cat.png" alt="cat"></div>"#
    );
}

// ---- Commands ----------------------------------------------------------------------------------

#[test]
fn every_command_has_its_own_label_in_every_language() {
    // A label is how the app calls a command back, so two may not share one.
    for file in ["en-US", "nl-BE", "fr-BE", "de-BE"] {
        let text = std::fs::read_to_string(format!("locales/{file}.ftl")).unwrap();
        let mut labels: Vec<&str> = text
            .lines()
            .filter(|l| l.starts_with("wordprocessor-cmd-"))
            .filter_map(|l| l.split_once(" = ").map(|(_, v)| v.trim()))
            .collect();
        let all = labels.len();
        assert_eq!(all, command_ids(true).len(), "{file}");
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), all, "two commands share a label in {file}");
    }
}

#[test]
fn commands_style_and_align_the_paragraph_and_are_undone() {
    let (_dir, mut w) = in_document();
    // The app lists a command, and calls it back, by its label.
    assert!(w.command_ids().contains(&"style-heading1".to_owned()));
    assert!(w.commands().contains(&"heading 1".to_owned()));
    assert!(!w.commands().iter().any(|c| c.starts_with("style-")));
    let r = row(&mut w, "Last");
    w.handle_command("heading 1", &r, 0).unwrap();
    assert_eq!(tree(&w).children[3].content, "<h1>Last</h1>");
    let r = row(&mut w, "Last");
    w.handle_command("align-center", &r, 0).unwrap();
    assert_eq!(
        tree(&w).children[3].content,
        r#"<h1 class="center">Last</h1>"#
    );
    assert_eq!(w.poll().announcement.as_deref(), Some("center"));
    for op in w.take_timeline_entries().iter().rev() {
        w.undo(op).unwrap();
    }
    assert_eq!(tree(&w).children[3].content, "<p>Last</p>");
}

#[test]
fn a_list_gets_its_first_item_and_the_list_goes_to_it() {
    let (dir, mut w) = in_document();
    let r = row(&mut w, "Last");
    w.handle_command(CMD_BULLETS, &r, 0).unwrap();
    let t = tree(&w);
    assert_eq!(t.children[3].content, r#"<p class="bullets">Last</p>"#);
    assert_eq!(t.children[3].children[0].content, "<p></p>");
    // a.ff is the second row of the folder (after sub), Last the fourth of the
    // file, its item the second of its level.
    let _ = dir;
    assert_eq!(
        w.poll().navigation_request,
        Some(NavigationRequest::SelectPath(vec![1, 3, 1]))
    );
    // Numbers on a list that has items keeps them.
    let r = row(&mut w, "Steps");
    w.handle_command(CMD_NUMBERS, &r, 0).unwrap();
    assert_eq!(tree(&w).children[2].children.len(), 2);
}

#[test]
fn a_picture_has_sizes_and_no_style() {
    let (_dir, mut w) = in_document();
    last_a_picture(&mut w);
    let r = rows(&mut w).pop().unwrap();
    w.handle_command("picture-small", &r, 0).unwrap();
    assert_eq!(
        tree(&w).children[3].content,
        r#"<div class="picture small"><img src="cat.png" alt="cat"></div>"#
    );
    let r = rows(&mut w).pop().unwrap();
    w.handle_command("style-title", &r, 0).unwrap();
    assert!(w.poll().error.unwrap().contains("size"));
    let r = row(&mut w, "Notes");
    w.handle_command("picture-large", &r, 0).unwrap();
    assert!(w.poll().error.unwrap().contains("not a picture"));
}

#[test]
fn a_page_break_is_turned_on_and_off() {
    let (_dir, mut w) = in_document();
    let r = row(&mut w, "Last");
    w.handle_command(CMD_PAGE_BREAK, &r, 0).unwrap();
    assert_eq!(
        tree(&w).children[3].content,
        r#"<p class="pagebreak">Last</p>"#
    );
    let r = row(&mut w, "Last");
    w.handle_command(CMD_PAGE_BREAK, &r, 0).unwrap();
    assert_eq!(tree(&w).children[3].content, "<p>Last</p>");
}

// ---- Saving as -----------------------------------------------------------------------------------

#[test]
fn save_as_pdf_and_html_write_beside_the_document() {
    let (dir, mut w) = in_document();
    w.handle_command(CMD_SAVE_PDF, "", 0).unwrap();
    let pdf = std::fs::read(dir.path().join("a.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    assert_eq!(w.poll().announcement.as_deref(), Some("saved as a.pdf"));
    w.handle_command(CMD_SAVE_HTML, "", 0).unwrap();
    let html = std::fs::read_to_string(dir.path().join("a.html")).unwrap();
    assert!(html.contains("Notes") && html.contains("<ol"), "{html}");
    // From the folder, on the document's row.
    w.pop_path();
    std::fs::remove_file(dir.path().join("a.pdf")).unwrap();
    let r = row(&mut w, "a.ff");
    w.handle_command(CMD_SAVE_PDF, &r, 0).unwrap();
    assert!(dir.path().join("a.pdf").exists());
}

/// A PDF opens like a Word file: with Right, read-only, a paragraph per row.
#[test]
fn a_pdf_is_listed_and_read() {
    let (dir, mut w) = in_document();
    w.handle_command(CMD_SAVE_PDF, "", 0).unwrap();
    w.pop_path();
    assert_eq!(shown(&mut w), ["sub", "a.ff", "a.pdf"]);
    right(&mut w, "a.pdf");
    assert_eq!(
        shown(&mut w),
        ["header", "Notes", "Steps", "Last"],
        "{:?}",
        w.poll().error
    );
    assert!(w.file.as_ref().unwrap().read_only);
    let old = old_of(&mut w, "Last");
    assert!(!w.commit_edit(&old, "Changed"));
    assert!(w.poll().error.unwrap().contains("read-only"));

    // Its text is never written over it.
    let before = std::fs::read(dir.path().join("a.pdf")).unwrap();
    w.handle_command(CMD_SAVE_PDF, "", 0).unwrap();
    assert!(w.poll().error.unwrap().contains("a.pdf is there already"));
    assert_eq!(std::fs::read(dir.path().join("a.pdf")).unwrap(), before);

    // A copy to edit.
    std::fs::rename(dir.path().join("a.pdf"), dir.path().join("b.pdf")).unwrap();
    w.pop_path();
    let r = row(&mut w, "b.pdf");
    w.handle_command(CMD_SAVE_FF, &r, 0).unwrap();
    let copy = ff::decode(&std::fs::read(dir.path().join("b.ff")).unwrap()).unwrap();
    assert_eq!(copy.children[1].content, r#"<p class="title">Notes</p>"#);
}

#[test]
fn a_broken_pdf_says_so() {
    let (dir, mut w) = setup();
    std::fs::write(dir.path().join("x.pdf"), b"not a pdf").unwrap();
    // Right goes into it, where the only row says why.
    right(&mut w, "x.pdf");
    let said = shown(&mut w);
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("x.pdf could not be opened"), "{said:?}");
    // Nothing is made of that text.
    w.handle_command(CMD_SAVE_HTML, "", 0).unwrap();
    w.handle_command(CMD_SAVE_FF, "", 0).unwrap();
    assert!(w.poll().error.unwrap().contains("could not be opened"));
    assert!(!dir.path().join("x.html").exists() && !dir.path().join("x.ff").exists());
    // And Left comes out again.
    w.pop_path();
    assert_eq!(shown(&mut w), ["sub", "a.ff", "x.pdf"]);
}

/// `d` on a folder has no page. The canvas is there all the same and leaves at
/// once: with none, the app shows that it is too old, and Escape does nothing.
#[test]
fn d_with_no_page_goes_straight_back() {
    let (_dir, mut w) = setup();
    w.set_dashboard_entry(&[0]);
    w.enter_dashboard();
    assert_eq!(
        w.poll().announcement.as_deref(),
        Some("stand on a document first")
    );
    assert!(w.canvas_spec().is_some());
    assert!(w.canvas_frame(canvas_input(vec![])).leave);
}

/// A scan: pages with a picture and no text, shown as pictures of the pages.
#[test]
fn a_scanned_pdf_shows_its_pages() {
    let (dir, mut w) = setup();
    let root = Node::branch(
        "",
        vec![
            Settings::default().to_header(),
            Node::new(Block::picture_of("cat.png", "").to_content()),
        ],
    );
    let mut fonts = FontSet::app_only();
    let layout = layout::lay_out(&root, dir.path(), &mut fonts, &layout::picture_size);
    let bytes = pdf::write(&layout, &mut fonts, "scan").unwrap();
    std::fs::write(dir.path().join("scan.pdf"), bytes).unwrap();
    right(&mut w, "scan.pdf");
    let page = tree_of(&w).children[1].content.clone();
    let (src, alt) = Block::parse(&page).picture().expect("a picture");
    assert_eq!(alt, "page 1 as a picture");
    let picture = image::open(&src).unwrap().to_rgb8();
    assert_eq!(picture.width().max(picture.height()), 1600);
    assert!(picture.pixels().any(|p| p.0 == [200, 0, 0]), "the cat");
    // The copy has them beside it.
    w.handle_command(CMD_SAVE_FF, "", 0).unwrap();
    assert!(dir.path().join("scan-pictures/page-1.png").exists());
}

/// `d` on a PDF shows its pages as they look, one picture each, open on the page of
/// the paragraph, and Escape leaves onto the first paragraph of the page shown.
#[test]
fn d_on_a_pdf_shows_its_own_pages() {
    let (dir, mut w) = setup();
    let mut children = vec![Settings::default().to_header()];
    children.extend((1..=90).map(|n| Node::new(format!("<p>Paragraph {n}.</p>"))));
    let root = Node::branch("", children);
    let mut fonts = FontSet::app_only();
    let laid = layout::lay_out(&root, dir.path(), &mut fonts, &layout::picture_size);
    let count = laid.pages.len();
    assert!(count >= 2);
    let bytes = pdf::write(&laid, &mut fonts, "x").unwrap();
    std::fs::write(dir.path().join("x.pdf"), bytes).unwrap();
    right(&mut w, "x.pdf");
    let depth = w.indices_to(&dir.path().join("x.pdf")).unwrap();
    let mut entry = depth.clone();
    entry.push(90);
    w.set_dashboard_entry(&entry);
    w.enter_dashboard();
    let spec = w.canvas_spec().unwrap();
    assert_eq!(spec.sprites.len(), count);
    let page = w.page.as_ref().unwrap();
    assert_eq!(page.page, count - 1, "the page the paragraph is on");
    assert!(page.description().contains("Paragraph 90."));
    let shown = &page.layout.pages[count - 1];
    assert!(matches!(shown.items[..], [layout::Item::Image { .. }]));
    let first = shown.first.clone().unwrap();
    assert!(first[0] > 1 && first[0] < 90);
    w.canvas_frame(canvas_input(vec![CanvasEvent::KeyDown {
        key: DashboardKeysym::Escape,
        ctrl: false,
        shift: false,
        alt: false,
        repeat: false,
    }]));
    let Some(NavigationRequest::SelectPath(to)) = w.poll().navigation_request else {
        panic!("it leaves onto a paragraph");
    };
    assert_eq!(to.last(), Some(&(first[0] as u32)));
}

/// The app takes a view's pictures all at once, so a long PDF has only the pages
/// near the one it opens on. The others show their text in its place.
#[test]
fn a_long_pdf_draws_the_pages_near() {
    let (dir, mut w) = setup();
    let mut children = vec![Settings::default().to_header()];
    children.extend((1..=1500).map(|n| Node::new(format!("<p>Paragraph {n}.</p>"))));
    let root = Node::branch("", children);
    let mut fonts = FontSet::app_only();
    let laid = layout::lay_out(&root, dir.path(), &mut fonts, &layout::picture_size);
    let bytes = pdf::write(&laid, &mut fonts, "x").unwrap();
    std::fs::write(dir.path().join("x.pdf"), bytes).unwrap();
    right(&mut w, "x.pdf");
    w.enter_dashboard();
    let spec = w.canvas_spec().unwrap();
    assert!(
        (12..20).contains(&spec.sprites.len()),
        "{}",
        spec.sprites.len()
    );
    let pages = &w.page.as_ref().unwrap().layout.pages;
    assert_eq!(pages.len(), laid.pages.len());
    let (theirs, ours) = (&laid.pages[pages.len() - 1], &pages[pages.len() - 1]);
    let place = |page: &layout::Page| {
        page.items
            .iter()
            .find_map(|i| match i {
                layout::Item::Text { x, y, text, .. } => Some((*x, *y, text.clone())),
                _ => None,
            })
            .expect("text")
    };
    let ((x, y, text), (at_x, at_y, same)) = (place(theirs), place(ours));
    assert_eq!(text, same);
    assert!(
        (x - at_x).abs() < 1.0 && (y - at_y).abs() < 1.0,
        "{y} {at_y}"
    );
}

#[test]
fn save_as_ff_is_for_office_files() {
    let (_dir, mut w) = in_document();
    w.handle_command(CMD_SAVE_FF, "", 0).unwrap();
    assert!(w.poll().error.unwrap().contains("Word or OpenOffice"));
}

// ---- The page ------------------------------------------------------------------------------------

fn canvas_input(events: Vec<CanvasEvent>) -> CanvasInput {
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

#[test]
fn d_shows_the_page_and_escape_goes_back_to_its_first_paragraph() {
    let (_dir, mut w) = in_document();
    // On Steps: a.ff is row 1 of the folder, Steps row 2 of the file.
    w.set_dashboard_entry(&[1, 2]);
    w.enter_dashboard();
    let spec = w.canvas_spec().unwrap();
    let CanvasSize::Fit { width, height } = spec.size else {
        panic!("the page keeps its shape")
    };
    assert_eq!((width.round(), height.round()), (595.0, 842.0));
    let frame = w.canvas_frame(canvas_input(Vec::new()));
    assert!(frame.ops.iter().any(|op| matches!(op,
        CanvasOp::StyledText { text, .. } if text.contains("Notes"))));
    assert!(frame.description.unwrap().starts_with("page 1 of 1"));
    let frame = w.canvas_frame(canvas_input(vec![CanvasEvent::KeyDown {
        key: DashboardKeysym::Escape,
        ctrl: false,
        shift: false,
        alt: false,
        repeat: false,
    }]));
    assert!(frame.leave);
    assert_eq!(
        w.poll().navigation_request,
        Some(NavigationRequest::SelectPath(vec![1, 1])),
        "the first paragraph, Notes, under the header"
    );
    w.leave_dashboard();
    assert!(w.page.is_none());
}

#[test]
fn escape_leaves_a_page_opened_from_the_header() {
    let (_dir, mut w) = in_document();
    right(&mut w, "header");
    // On the header's third row.
    w.set_dashboard_entry(&[1, 0, 2]);
    w.enter_dashboard();
    w.canvas_spec().unwrap();
    w.canvas_frame(canvas_input(Vec::new()));
    let frame = w.canvas_frame(canvas_input(vec![CanvasEvent::KeyDown {
        key: DashboardKeysym::Escape,
        ctrl: false,
        shift: false,
        alt: false,
        repeat: false,
    }]));
    assert!(frame.leave);
}

#[test]
fn rows_and_paragraphs_map_both_ways() {
    for path in [vec![1], vec![2, 0], vec![2, 1, 3]] {
        let rows: Vec<usize> = rows_of(&path).iter().map(|&r| r as usize).collect();
        assert_eq!(paragraph_of_rows(&rows), path);
    }
    assert_eq!(
        paragraph_of_rows(&[0, 3]),
        Vec::<usize>::new(),
        "the header"
    );
}

// ---- Strings ------------------------------------------------------------------------------

const LOCALES: [(&str, &str); 4] = [
    ("en-US", include_str!("../locales/en-US.ftl")),
    ("nl-BE", include_str!("../locales/nl-BE.ftl")),
    ("fr-BE", include_str!("../locales/fr-BE.ftl")),
    ("de-BE", include_str!("../locales/de-BE.ftl")),
];

fn ids(ftl: &str) -> Vec<&str> {
    ftl.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once(" = ").map(|(id, _)| id.trim()))
        .collect()
}

#[test]
fn every_language_has_the_same_strings() {
    let en = ids(LOCALES[0].1);
    for (locale, ftl) in &LOCALES[1..] {
        assert_eq!(ids(ftl), en, "{locale} has drifted from en-US");
    }
    for id in &en {
        assert!(id.starts_with("wordprocessor-"), "{id}");
    }
}

#[test]
fn the_tutorial_has_five_paragraphs_in_every_language() {
    for (locale, ftl) in &LOCALES {
        let tutorial: Vec<&str> = ids(ftl)
            .into_iter()
            .filter(|id| id.starts_with("wordprocessor-tutorial"))
            .collect();
        assert_eq!(
            tutorial,
            [
                "wordprocessor-tutorial",
                "wordprocessor-tutorial-2",
                "wordprocessor-tutorial-3",
                "wordprocessor-tutorial-4",
                "wordprocessor-tutorial-5"
            ],
            "{locale}"
        );
    }
}

#[test]
fn no_string_has_an_em_dash_or_a_semicolon() {
    for (locale, ftl) in &LOCALES {
        for line in ftl.lines().filter(|l| !l.starts_with('#')) {
            if let Some((id, text)) = line.split_once(" = ") {
                assert!(
                    !text.contains('—') && !text.contains(';'),
                    "{locale} {id}: {text}"
                );
            }
        }
    }
}

#[test]
fn every_string_the_code_asks_for_is_there() {
    let en = ids(LOCALES[0].1);
    for source in [
        include_str!("lib.rs"),
        include_str!("page.rs"),
        include_str!("actions.rs"),
        include_str!("import/pdf.rs"),
        include_str!("import/pdf/pages.rs"),
    ] {
        let mut rest = source;
        while let Some(at) = rest.find("\"wordprocessor-") {
            let tail = &rest[at + 1..];
            let end = tail.find('"').unwrap();
            let id = &tail[..end];
            // A built id is checked below, from what it is built of.
            if !id.contains('{') && !id.ends_with('-') {
                assert!(en.contains(&id), "{id} is missing from en-US.ftl");
            }
            rest = &tail[end..];
        }
    }
    let w = open_at(Path::new("/"));
    for cmd in w.command_ids().iter().chain(
        // The commands only listed inside a document.
        styles::BLOCK_STYLES
            .iter()
            .map(|s| format!("style-{}", s.id))
            .collect::<Vec<_>>()
            .iter(),
    ) {
        let id = format!("wordprocessor-cmd-{cmd}");
        assert!(en.contains(&id.as_str()), "{id}");
    }
    let mut built: Vec<String> = Vec::new();
    built.extend(
        styles::ALIGNMENTS
            .iter()
            .map(|(_, _, c)| format!("wordprocessor-cmd-{c}")),
    );
    built.extend(
        styles::PICTURE_SIZES
            .iter()
            .map(|(s, _)| format!("wordprocessor-cmd-picture-{s}")),
    );
    built.extend(
        doc::ORIENTATIONS
            .iter()
            .map(|o| format!("wordprocessor-orientation-{o}")),
    );
    built.extend([styles::BULLETS, styles::NUMBERS].map(|c| format!("wordprocessor-say-{c}")));
    built.extend(
        [
            CMD_BULLETS,
            CMD_NUMBERS,
            CMD_PAGE_BREAK,
            CMD_SAVE_PDF,
            CMD_SAVE_HTML,
            CMD_SAVE_FF,
        ]
        .map(|c| format!("wordprocessor-cmd-{c}")),
    );
    for action in actions::paragraph_actions(&field("ab", 2, Some(0), ""), &[]) {
        built.push(action.label_key().0);
    }
    for id in built {
        assert!(en.contains(&id.as_str()), "{id} is missing from en-US.ftl");
    }
}

// ---- Tables, and the top and bottom of the pages -------------------------------------------

/// A document `t.ff`: a header, a footer, a table of two rows that read the same, one
/// with a list in a cell, and a paragraph.
fn table_document() -> (tempfile::TempDir, WordProcessor) {
    let row = || {
        Node::branch(
            r#"<div class="row cols-30-70"></div>"#,
            vec![
                Node::new(r#"<p class="fill-112233">one <a href="https://a.be">two</a></p>"#),
                Node::branch(
                    r#"<div class="cell"></div>"#,
                    vec![Node::branch(
                        r#"<p class="numbers start-4">Steps</p>"#,
                        vec![Node::new("<p>go</p>")],
                    )],
                ),
            ],
        )
    };
    let root = Node::branch(
        "",
        vec![
            Settings::default().to_header(),
            Node::branch(
                r#"<div class="page-footer"></div>"#,
                vec![Node::new("<p>page {page}</p>")],
            ),
            row(),
            row(),
            Node::new("<p>Last</p>"),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("t.ff"), ff::encode(&root).unwrap()).unwrap();
    let mut w = open_at(dir.path());
    right(&mut w, "t.ff");
    (dir, w)
}

/// A row as the app reads it: words of two cells apart.
fn said(row: &str) -> String {
    let text = tags::strip_display(&sicompass_sdk::markup::plain(row));
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn a_table_row_shows_its_cells_and_reads_them_apart() {
    let (_dir, mut w) = table_document();
    let all = rows(&mut w);
    let read: Vec<String> = all.iter().map(|r| said(r)).collect();
    assert_eq!(
        read,
        [
            "header",
            "page footer: page {page}",
            "one two Steps 4. go",
            "one two Steps 4. go",
            "Last"
        ]
    );
    let row = &all[2];
    assert!(row.starts_with(r#"<div class="row cols-30-70">"#), "{row}");
    assert!(
        row.contains(r#"<div class="cell fill-112233"><p>one two</p></div> "#),
        "{row}"
    );
    // No field, and nothing Right or Enter would go to instead of the level below.
    assert!(!row.contains("<input>"));
    assert_eq!(sicompass_sdk::markup::target_counts(row).total(), 0);
    let fetched = w.fetch();
    assert!(matches!(fetched[2], FfonElement::Obj(_)));
    let FfonElement::Str(css) = fetched.last().unwrap() else {
        panic!("a style sheet")
    };
    assert!(css.contains(".cols-30-70 { grid-template-columns: 30fr 70fr }"));
    assert!(css.contains(".fill-112233 { background: #112233; color: #ffffff }"));
}

#[test]
fn right_goes_into_the_row_the_cursor_is_on_and_into_its_cells() {
    let (_dir, mut w) = table_document();
    let all = rows(&mut w);
    // As the app does where two rows read the same: the row whole, id and all.
    let id = |row: &str| tags::extract_id(row).expect("an id");
    assert_ne!(id(&all[2]), id(&all[3]));
    for (row, pos) in [(2, 2), (3, 3)] {
        w.push_path(&all[row]);
        assert_eq!(w.inner, [pos]);
        assert_eq!(id(&w.fetch_subtree_parent_key().unwrap()), id(&all[row]));
        w.pop_path();
    }
    // By its text alone, the first that reads so.
    w.push_path(&tags::strip_display(&all[2]));
    assert_eq!(w.inner, [2]);
    let cells = rows(&mut w);
    assert!(said(&cells[1]).starts_with("one two"));
    // A cell of one paragraph is that paragraph, to edit.
    assert!(cells[1].contains("<input>"), "{}", cells[1]);
    assert!(!said(&cells[1]).contains('•'), "a cell is no list item");
    w.push_path(&cells[2]);
    let inside = rows(&mut w);
    assert_eq!(said(&inside[1]), "Steps");
    w.push_path(&tags::extract_input(&inside[1]).unwrap());
    assert_eq!(said(&rows(&mut w)[1]), "4. go");
}

#[test]
fn a_cell_is_edited_and_a_row_deleted_and_brought_back() {
    let (_dir, mut w) = table_document();
    let all = rows(&mut w);
    w.push_path(&all[3]);
    let old = tags::extract_input(&rows(&mut w)[1]).unwrap();
    assert!(w.commit_edit(&old, "one three"));
    let content =
        |w: &WordProcessor, at: &[usize]| doc::node_at(&tree(w), at).map(|n| n.content.clone());
    let cell = content(&w, &[3, 0]).unwrap();
    assert!(cell.starts_with(r#"<p class="fill-112233">one "#), "{cell}");
    assert!(Block::parse(&cell).plain().contains("three"));
    w.pop_path();
    let before = tree(&w);
    w.take_timeline_entries();
    let row = rows(&mut w)[2].clone();
    assert!(w.delete_item(&row));
    assert_eq!(tree(&w).children.len(), before.children.len() - 1);
    let op = w.take_timeline_entries().remove(0);
    w.undo(&op).unwrap();
    assert_eq!(tree(&w), before);
}

#[test]
fn a_row_with_no_text_of_its_own_refuses_a_style_and_a_list() {
    let (_dir, mut w) = table_document();
    let before = tree(&w);
    let all = rows(&mut w);
    for cmd in ["style-heading1", CMD_BULLETS] {
        w.handle_command(cmd, &all[2], 0).unwrap();
        assert_eq!(
            w.poll().error.as_deref(),
            Some(t("wordprocessor-error-no-text", &[]).as_str()),
            "{cmd}"
        );
    }
    w.handle_command("align-center", &all[1], 0).unwrap();
    assert!(w.poll().error.is_some());
    assert_eq!(tree(&w), before);
    // A table can stand in the middle, and start a page.
    w.handle_command("align-center", &all[2], 0).unwrap();
    let all = rows(&mut w);
    w.handle_command(CMD_PAGE_BREAK, &all[2], 0).unwrap();
    assert_eq!(w.poll().error, None);
    assert_eq!(
        tree(&w).children[2].content,
        r#"<div class="row cols-30-70 center pagebreak"></div>"#
    );
}
