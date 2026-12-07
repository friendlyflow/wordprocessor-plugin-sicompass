//! The readers, on documents built here from their XML.

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use sicompass_sdk::ff::Node;
use zip::write::SimpleFileOptions;

use super::*;
use crate::doc::{self, Block};

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// A small real PNG.
fn png_of(color: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(3, 2, image::Rgb(color));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// The paragraphs below the root, the header left out.
fn body(root: &Node) -> &[Node] {
    assert_eq!(root.children[0].content, doc::HEADER);
    &root.children[1..]
}

fn contents(nodes: &[Node]) -> Vec<&str> {
    nodes.iter().map(|n| n.content.as_str()).collect()
}

/// The text the page shows for inline markup: its text nodes, unescaped.
fn shown(inline: &str) -> String {
    fn walk(nodes: &[sicompass_sdk::markup::Node], out: &mut String) {
        for node in nodes {
            match node {
                sicompass_sdk::markup::Node::Text(t) => {
                    out.push_str(&sicompass_sdk::tags::strip_display(t));
                }
                sicompass_sdk::markup::Node::Element(e) => walk(&e.children, out),
            }
        }
    }
    let mut out = String::new();
    walk(&sicompass_sdk::markup::parse(inline), &mut out);
    out
}

// ---------------------------------------------------------------- docx

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;

const ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

const DOC_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>
<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>
<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/a?b=1&amp;c=2" TargetMode="External"/>
</Relationships>"#;

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi"/><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="berschrift1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/><w:b/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:basedOn w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="ListBullet"><w:name w:val="List Bullet"/><w:basedOn w:val="Normal"/><w:pPr><w:numPr><w:numId w:val="2"/></w:numPr></w:pPr></w:style>
<w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>
</w:styles>"#;

const NUMBERING: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:abstractNum w:abstractNumId="10"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/></w:lvl><w:lvl w:ilvl="2"><w:numFmt w:val="lowerLetter"/></w:lvl></w:abstractNum>
<w:abstractNum w:abstractNumId="20"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>
<w:num w:numId="1"><w:abstractNumId w:val="10"/></w:num>
<w:num w:numId="2"><w:abstractNumId w:val="20"/></w:num>
</w:numbering>"#;

const THEME: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Office"><a:themeElements><a:fontScheme name="Office">
<a:majorFont><a:latin typeface="Georgia"/></a:majorFont><a:minorFont><a:latin typeface="Carlito"/></a:minorFont>
</a:fontScheme></a:themeElements></a:theme>"#;

/// Letter landscape, one-inch margins.
const SECTION: &str = r#"<w:sectPr><w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#;

fn docx(body: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W_NS}><w:body>{body}{SECTION}</w:body></w:document>"#
    );
    let mut files: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", b"<Types/>"),
        ("_rels/.rels", ROOT_RELS.as_bytes()),
        ("word/document.xml", document.as_bytes()),
        ("word/_rels/document.xml.rels", DOC_RELS.as_bytes()),
        ("word/styles.xml", STYLES.as_bytes()),
        ("word/numbering.xml", NUMBERING.as_bytes()),
        ("word/theme/theme1.xml", THEME.as_bytes()),
    ];
    files.extend_from_slice(extra);
    zip_of(&files)
}

fn para(style: &str, runs: &str) -> String {
    if style.is_empty() {
        format!("<w:p>{runs}</w:p>")
    } else {
        format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{runs}</w:p>"#)
    }
}

fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn item(num: u32, level: u32, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num}"/></w:numPr></w:pPr>{}</w:p>"#,
        run(text)
    )
}

fn read_docx(body: &str) -> Node {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.docx", &docx(body, &[]));
    read(&path, &dir.path().join("pictures")).unwrap()
}

#[test]
fn docx_block_styles() {
    let body = [
        para("Title", &run("The title")),
        para("berschrift1", &run("One")),
        para("Heading2", &run("Two")),
        para("Heading4", &run("Four")),
        para("Quote", &run("Said")),
        para("", &run("Plain")),
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>Middle</w:t></w:r></w:p>"#
            .to_owned(),
        r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>Edge</w:t></w:r></w:p>"#.to_owned(),
    ]
    .concat();
    let root = read_docx(&body);
    assert_eq!(
        contents(body_of(&root)),
        [
            r#"<p class="title">The title</p>"#,
            "<h1>One</h1>",
            "<h2>Two</h2>",
            "<h3>Four</h3>",
            r#"<p class="quote">Said</p>"#,
            "<p>Plain</p>",
            r#"<p class="center">Middle</p>"#,
            r#"<p class="right">Edge</p>"#,
        ]
    );
}

fn body_of(root: &Node) -> &[Node] {
    body(root)
}

#[test]
fn docx_inline_formatting() {
    let runs = [
        r#"<w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r>"#,
        r#"<w:r><w:t xml:space="preserve"> </w:t></w:r>"#,
        r#"<w:r><w:rPr><w:i/><w:u w:val="single"/></w:rPr><w:t>both</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:b w:val="0"/><w:u w:val="none"/></w:rPr><w:t xml:space="preserve"> off </w:t></w:r>"#,
        r#"<w:r><w:rPr><w:highlight w:val="yellow"/></w:rPr><w:t>lit</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:color w:val="C00000"/></w:rPr><w:t>red</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:color w:val="595959"/></w:rPr><w:t>grey</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:rStyle w:val="Strong"/></w:rPr><w:t>strong</w:t></w:r>"#,
    ]
    .concat();
    let root = read_docx(&para("", &runs));
    assert_eq!(
        body(&root)[0].content,
        concat!(
            "<p><b>bold</b> <i><u>both</u></i> off ",
            r#"<span class="highlight">lit</span><span class="red">red</span>grey<b>strong</b></p>"#
        )
    );
}

#[test]
fn docx_links_breaks_tabs_and_escaping() {
    let runs = [
        run("see "),
        r#"<w:hyperlink r:id="rId5"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>this</w:t></w:r><w:r><w:rPr><w:rStyle w:val="Hyperlink"/><w:b/></w:rPr><w:t>!</w:t></w:r></w:hyperlink>"#.to_owned(),
        r#"<w:r><w:br/><w:t>next</w:t><w:tab/><w:t>&lt;b&gt;not bold&lt;/b&gt; &amp; &#169;</w:t></w:r>"#.to_owned(),
        r#"<w:del><w:r><w:delText>gone</w:delText></w:r></w:del>"#.to_owned(),
        r#"<w:ins><w:r><w:t>.</w:t></w:r></w:ins>"#.to_owned(),
    ]
    .concat();
    let root = read_docx(&para("", &runs));
    let content = &body(&root)[0].content;
    assert_eq!(
        content,
        concat!(
            r#"<p>see <a href="https://example.org/a?b=1&amp;c=2">this<b>!</b></a>"#,
            "\nnext    \\<b\\>not bold\\</b\\> & ©.</p>"
        )
    );
    // What the page shows: the escaped text is text.
    let block = Block::parse(content);
    assert_eq!(
        shown(&block.inline),
        "see this!\nnext    <b>not bold</b> & ©."
    );
    let nodes = sicompass_sdk::markup::parse(&block.inline);
    let href = nodes.iter().find_map(|n| match n {
        sicompass_sdk::markup::Node::Element(e) if e.tag == "a" => e.href.clone(),
        _ => None,
    });
    assert_eq!(href.as_deref(), Some("https://example.org/a?b=1&c=2"));
}

#[test]
fn docx_lists_become_children() {
    let body = [
        para("", &run("Intro")),
        item(1, 0, "first"),
        item(1, 0, "second"),
        item(1, 1, "dot"),
        item(1, 2, "deep"),
        item(1, 0, "third"),
        para("", &run("After")),
        para("ListBullet", &run("styled bullet")),
    ]
    .concat();
    let root = read_docx(&body);
    let top = body_of(&root);
    assert_eq!(
        contents(top),
        [r#"<p class="numbers">Intro</p>"#, "<p>After</p>"]
    );
    let intro = &top[0];
    assert_eq!(
        contents(&intro.children),
        ["<p>first</p>", "<p>second</p>", "<p>third</p>"]
    );
    // The bullet is the second item's child; the lettered level is numbered.
    let second = &intro.children[1];
    assert_eq!(
        contents(&second.children),
        [r#"<p class="numbers">dot</p>"#]
    );
    assert_eq!(contents(&second.children[0].children), ["<p>deep</p>"]);
    // A list style's numbering, bulleted: no class on its parent.
    assert_eq!(contents(&top[1].children), ["<p>styled bullet</p>"]);
}

#[test]
fn docx_list_with_nothing_before_gets_an_empty_paragraph() {
    let root = read_docx(&[item(2, 1, "a"), item(2, 0, "b")].concat());
    let top = body(&root);
    assert_eq!(contents(top), ["<p></p>"]);
    assert_eq!(contents(&top[0].children), ["<p>a</p>", "<p>b</p>"]);
}

#[test]
fn docx_headings_keep_their_numbering_out_of_lists() {
    let heading = r#"<w:p><w:pPr><w:pStyle w:val="Heading2"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>H</w:t></w:r></w:p>"#;
    let root = read_docx(heading);
    assert_eq!(contents(body(&root)), ["<h2>H</h2>"]);
}

#[test]
fn docx_page_settings() {
    let root = read_docx(&para("", &run("x")));
    let settings = doc::settings(&root);
    assert_eq!(settings.size, "Letter");
    assert!(settings.landscape);
    assert!((settings.margin_mm - 25.4).abs() < 0.01);
    assert_eq!(settings.font, "Carlito");
    assert_eq!(settings.heading_font, "Georgia");
    assert_eq!(settings.font_size_pt, 12.0);
}

#[test]
fn docx_page_breaks() {
    let body = [
        para("", &run("one")),
        r#"<w:p><w:r><w:t>two</w:t><w:br w:type="page"/><w:t>three</w:t></w:r></w:p>"#.to_owned(),
        r#"<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>four</w:t></w:r></w:p>"#.to_owned(),
        r#"<w:p><w:r><w:t>five</w:t><w:br w:type="page"/></w:r></w:p>"#.to_owned(),
        para("", &run("six")),
    ]
    .concat();
    let root = read_docx(&body);
    assert_eq!(
        contents(body_of(&root)),
        [
            "<p>one</p>",
            "<p>two</p>",
            r#"<p class="pagebreak">three</p>"#,
            r#"<p class="pagebreak">four</p>"#,
            "<p>five</p>",
            r#"<p class="pagebreak">six</p>"#,
        ]
    );
}

#[test]
fn docx_tables_and_text_boxes() {
    let body = r#"<w:tbl><w:tblPr/><w:tr><w:tc><w:p><w:r><w:t>cell 1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>cell 2</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
<w:p><w:r><w:t>around</w:t><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml"><v:textbox><w:txbxContent><w:p><w:r><w:t>boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#;
    let root = read_docx(body);
    assert_eq!(
        contents(body_of(&root)),
        ["<p>cell 1</p>", "<p>cell 2</p>", "<p>around</p>"]
    );
}

fn drawing(cx: u64) -> String {
    format!(
        r#"<w:r><w:drawing><wp:inline><wp:extent cx="{cx}" cy="100"/><wp:docPr id="1" name="Picture 1" descr="A &quot;red&quot; square"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rId4"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

#[test]
fn docx_pictures_are_written_and_named_relative() {
    // Letter landscape with one-inch margins: 9 inches of text, 8229600 EMU.
    let text_width = 9 * 914_400;
    let body = [
        para("", &drawing(text_width / 2)),
        format!(
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr>{}{}{}</w:p>"#,
            run("before"),
            drawing(text_width),
            run("after")
        ),
    ]
    .concat();
    let png = png_of([200, 0, 0]);
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(
        dir.path(),
        "a.docx",
        &docx(&body, &[("word/media/image1.png", &png)]),
    );
    let pictures = dir.path().join("a pictures");
    let root = read(&path, &pictures).unwrap();
    assert_eq!(std::fs::read(pictures.join("image1.png")).unwrap(), png);
    let top = body_of(&root);
    assert_eq!(
        contents(top),
        [
            r#"<div class="picture medium"><img src="a pictures/image1.png" alt="A &quot;red&quot; square"></div>"#,
            r#"<p class="center">before</p>"#,
            r#"<div class="picture full center"><img src="a pictures/image1.png" alt="A &quot;red&quot; square"></div>"#,
            r#"<p class="center">after</p>"#,
        ]
    );
    let block = Block::parse(&top[0].content);
    assert!(block.is_picture());
    assert_eq!(
        block.picture(),
        Some((
            "a pictures/image1.png".to_owned(),
            "A \"red\" square".to_owned()
        ))
    );
}

#[test]
fn pictures_outside_the_documents_folder_are_absolute() {
    let png = png_of([0, 0, 200]);
    let docs = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = write_file(
        docs.path(),
        "a.docx",
        &docx(&para("", &drawing(100)), &[("word/media/image1.png", &png)]),
    );
    let root = read(&path, elsewhere.path()).unwrap();
    let block = Block::parse(&body(&root)[0].content);
    let (src, _) = block.picture().unwrap();
    assert!(Path::new(&src).is_absolute(), "{src}");
    assert_eq!(std::fs::read(&src).unwrap(), png);
    assert!(block.has_class("small"));
}

#[test]
fn a_picture_never_overwrites_another_file() {
    let dir = tempfile::tempdir().unwrap();
    let pictures = dir.path().join("pictures");
    std::fs::create_dir_all(&pictures).unwrap();
    std::fs::write(pictures.join("image1.png"), b"someone else's").unwrap();
    let png = png_of([0, 150, 0]);
    let path = write_file(
        dir.path(),
        "a.docx",
        &docx(&para("", &drawing(100)), &[("word/media/image1.png", &png)]),
    );
    let root = read(&path, &pictures).unwrap();
    let (src, _) = Block::parse(&body(&root)[0].content).picture().unwrap();
    assert_eq!(src, "pictures/image1-2.png");
    assert_eq!(
        std::fs::read(pictures.join("image1.png")).unwrap(),
        b"someone else's"
    );
    // Reading it again finds the same picture where it put it.
    let again = read(&path, &pictures).unwrap();
    assert_eq!(
        Block::parse(&body(&again)[0].content).picture().unwrap().0,
        "pictures/image1-2.png"
    );
}

#[test]
fn not_an_office_document() {
    let dir = tempfile::tempdir().unwrap();
    let text = write_file(dir.path(), "a.docx", b"plain text");
    assert!(read(&text, dir.path()).is_err());
    let other = write_file(dir.path(), "b.docx", &zip_of(&[("x.txt", b"x")]));
    assert!(read(&other, dir.path()).is_err());
    assert!(read(&dir.path().join("missing.odt"), dir.path()).is_err());
}

// ---------------------------------------------------------------- odt

const ODT_NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0""#;

fn odt_styles() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-styles {ODT_NS}>
<office:font-face-decls><style:font-face style:name="Liberation Sans1" svg:font-family="'Liberation Sans'"/><style:font-face style:name="DejaVu Serif" svg:font-family="'DejaVu Serif'"/></office:font-face-decls>
<office:styles>
<style:default-style style:family="paragraph"><style:text-properties style:font-name="Liberation Sans1" fo:font-size="12pt"/></style:default-style>
<style:style style:name="Standard" style:family="paragraph"/>
<style:style style:name="Heading" style:family="paragraph" style:parent-style-name="Standard"><style:text-properties style:font-name="DejaVu Serif" fo:font-weight="bold"/></style:style>
<style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="Heading"/>
<style:style style:name="Heading_20_2" style:display-name="Heading 2" style:family="paragraph" style:parent-style-name="Heading"/>
<style:style style:name="Title" style:family="paragraph" style:parent-style-name="Heading"/>
<style:style style:name="Quotations" style:family="paragraph" style:parent-style-name="Standard"/>
<style:style style:name="Strong_20_Emphasis" style:display-name="Strong Emphasis" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
</office:styles>
<office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="27.94cm" fo:page-height="21.59cm" style:print-orientation="landscape" fo:margin-left="2cm" fo:margin-right="2cm"/></style:page-layout></office:automatic-styles>
<office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles>
</office:document-styles>"#
    )
}

const ODT_AUTOMATIC: &str = r##"<office:automatic-styles>
<style:style style:name="P1" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center"/></style:style>
<style:style style:name="P2" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:break-before="page"/></style:style>
<style:style style:name="P3" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="end"/><style:text-properties fo:font-style="italic"/></style:style>
<style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
<style:style style:name="T2" style:family="text"><style:text-properties fo:font-style="italic" style:text-underline-style="solid"/></style:style>
<style:style style:name="T3" style:family="text"><style:text-properties fo:background-color="#ffff00"/></style:style>
<style:style style:name="T4" style:family="text"><style:text-properties fo:color="#2a6099"/></style:style>
<text:list-style style:name="L1"><text:list-level-style-number text:level="1" style:num-format="1"/><text:list-level-style-bullet text:level="2" text:bullet-char="•"/></text:list-style>
<text:list-style style:name="L2"><text:list-level-style-bullet text:level="1" text:bullet-char="•"/></text:list-style>
</office:automatic-styles>"##;

fn odt(text: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content {ODT_NS}>{ODT_AUTOMATIC}<office:body><office:text><text:sequence-decls/>{text}</office:text></office:body></office:document-content>"#
    );
    let styles = odt_styles();
    let mut files: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
    ];
    files.extend_from_slice(extra);
    zip_of(&files)
}

fn read_odt(text: &str) -> Node {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "a.odt", &odt(text, &[]));
    read(&path, &dir.path().join("pictures")).unwrap()
}

#[test]
fn odt_blocks_and_formatting() {
    let text = r#"<text:p text:style-name="Title">The title</text:p>
<text:h text:style-name="Heading_20_1" text:outline-level="1">One</text:h>
<text:h text:style-name="Heading_20_2" text:outline-level="2">Two</text:h>
<text:h text:outline-level="5">Five</text:h>
<text:p text:style-name="Heading_20_2">Styled two</text:p>
<text:p text:style-name="Quotations">Said</text:p>
<text:p text:style-name="P1">Middle</text:p>
<text:p text:style-name="P3">all italic</text:p>
<text:p text:style-name="Standard"><text:span text:style-name="T1">bold</text:span> <text:span text:style-name="T2">both</text:span>  and   <text:span text:style-name="T3">lit</text:span><text:span text:style-name="T4">blue</text:span><text:span text:style-name="Strong_20_Emphasis">strong</text:span></text:p>
<text:p>see <text:a xlink:type="simple" xlink:href="https://example.org/?a=1&amp;b=2"><text:span text:style-name="T1">this</text:span></text:a><text:line-break/>next<text:tab/>x<text:s text:c="3"/>y<text:soft-page-break/> &lt;b&gt;no&lt;/b&gt;<text:note><text:note-body><text:p>footnote</text:p></text:note-body></text:note></text:p>"#;
    let root = read_odt(text);
    assert_eq!(
        contents(body(&root)),
        [
            r#"<p class="title">The title</p>"#,
            "<h1>One</h1>",
            "<h2>Two</h2>",
            "<h3>Five</h3>",
            "<h2>Styled two</h2>",
            r#"<p class="quote">Said</p>"#,
            r#"<p class="center">Middle</p>"#,
            r#"<p class="right"><i>all italic</i></p>"#,
            concat!(
                r#"<p><b>bold</b> <i><u>both</u></i> and "#,
                r#"<span class="highlight">lit</span><span class="blue">blue</span><b>strong</b></p>"#
            ),
            "<p>see <a href=\"https://example.org/?a=1&amp;b=2\"><b>this</b></a>\nnext    x   y \\<b\\>no\\</b\\></p>",
        ]
    );
}

#[test]
fn odt_lists_become_children() {
    let text = r#"<text:p>Intro</text:p>
<text:list text:style-name="L1">
  <text:list-item><text:p>first</text:p></text:list-item>
  <text:list-item><text:p>second</text:p>
    <text:list><text:list-item><text:p>dot</text:p></text:list-item></text:list>
  </text:list-item>
  <text:list-item><text:p>third</text:p></text:list-item>
</text:list>
<text:p>After</text:p>
<text:list text:style-name="L2"><text:list-item><text:p>bullet</text:p></text:list-item></text:list>
<text:p text:style-name="P2">New page</text:p>"#;
    let root = read_odt(text);
    let top = body(&root);
    assert_eq!(
        contents(top),
        [
            r#"<p class="numbers">Intro</p>"#,
            "<p>After</p>",
            r#"<p class="pagebreak">New page</p>"#
        ]
    );
    assert_eq!(
        contents(&top[0].children),
        ["<p>first</p>", "<p>second</p>", "<p>third</p>"]
    );
    assert_eq!(contents(&top[0].children[1].children), ["<p>dot</p>"]);
    assert_eq!(contents(&top[1].children), ["<p>bullet</p>"]);
}

#[test]
fn odt_page_settings() {
    let root = read_odt("<text:p>x</text:p>");
    let settings = doc::settings(&root);
    assert_eq!(settings.size, "Letter");
    assert!(settings.landscape);
    assert_eq!(settings.margin_mm, 20.0);
    assert_eq!(settings.font, "Liberation Sans");
    assert_eq!(settings.heading_font, "DejaVu Serif");
    assert_eq!(settings.font_size_pt, 12.0);
}

#[test]
fn odt_pictures_and_tables() {
    let text = r#"<text:p text:style-name="P1"><draw:frame draw:name="Image1" svg:width="6cm" svg:height="2cm"><draw:image xlink:href="Pictures/100000.png" xlink:type="simple"/><svg:title>A square</svg:title></draw:frame></text:p>
<table:table><table:table-row><table:table-cell><text:p>cell</text:p></table:table-cell></table:table-row></table:table>"#;
    let png = png_of([10, 20, 30]);
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(
        dir.path(),
        "a.odt",
        &odt(text, &[("Pictures/100000.png", &png)]),
    );
    let root = read(&path, &dir.path().join("pics")).unwrap();
    assert_eq!(
        std::fs::read(dir.path().join("pics/100000.png")).unwrap(),
        png
    );
    assert_eq!(
        contents(body(&root)),
        [
            // 6 cm of 23.94 cm of text: a quarter.
            r#"<div class="picture small center"><img src="pics/100000.png" alt="A square"></div>"#,
            "<p>cell</p>",
        ]
    );
}

// ---------------------------------------------------------------- parts

#[test]
fn page_sizes_by_nearest() {
    assert_eq!(page_size(210.0, 297.0), ("A4".to_owned(), false));
    assert_eq!(page_size(297.0, 210.0), ("A4".to_owned(), true));
    assert_eq!(page_size(215.9, 279.4), ("Letter".to_owned(), false));
    assert_eq!(page_size(216.0, 356.0), ("Legal".to_owned(), false));
    assert_eq!(page_size(148.5, 210.2), ("A5".to_owned(), false));
}

#[test]
fn hues_and_sizes() {
    assert_eq!(hue_class("FF0000"), Some("red"));
    assert_eq!(hue_class("#1565C0"), Some("blue"));
    assert_eq!(hue_class("00B050"), Some("green"));
    assert_eq!(hue_class("000000"), None);
    assert_eq!(hue_class("808080"), None);
    assert_eq!(hue_class("auto"), None);
    assert_eq!(hue_class("FFC000"), None);
    assert_eq!(size_class(0.2), "small");
    assert_eq!(size_class(0.5), "medium");
    assert_eq!(size_class(0.8), "large");
    assert_eq!(size_class(1.2), "full");
    assert_eq!(length_mm("2.54cm"), Some(25.4));
    assert_eq!(length_mm("1in"), Some(25.4));
    assert_eq!(length_mm("72pt"), Some(25.4));
    assert_eq!(length_mm("50%"), None);
}

#[test]
fn zip_names_and_file_names() {
    assert_eq!(
        zip_join("word", "media/image1.png"),
        "word/media/image1.png"
    );
    assert_eq!(zip_join("word", "../media/a.png"), "media/a.png");
    assert_eq!(zip_join("word", "/word/media/a.png"), "word/media/a.png");
    assert_eq!(safe_file_name("word/media/image 1.png"), "image_1.png");
    assert_eq!(safe_file_name("../../.bashrc"), "bashrc");
    assert_eq!(safe_file_name("a/.."), "picture");
}

// ---------------------------------------------------------------- real files

/// Read a fixture that pandoc wrote from `tests/fixtures/in.md` (in that folder:
/// `pandoc in.md -o sample.docx`, and the same for `sample.odt`).
fn read_fixture(name: &str) -> (Node, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::copy(fixtures.join(name), &path).unwrap();
    let root = read(&path, &dir.path().join("pictures")).unwrap();
    (root, dir)
}

fn assert_pandoc_sample(root: &Node, dir: &Path, picture: &str, quote: &str) {
    let top = body(root);
    assert_eq!(
        contents(top),
        [
            r#"<p class="title center">Sample document</p>"#,
            "<h1>First heading</h1>",
            r#"<p class="numbers">Some <b>bold</b>, <i>italic</i> and a <a href="https://example.org/">link</a> here.</p>"#,
            "<h2>Second heading</h2>",
            picture,
            r#"<p class="small">A small square</p>"#,
            quote,
            "<p>Done.</p>",
        ]
    );
    let list = &top[2];
    assert_eq!(
        contents(&list.children),
        ["<p>one</p>", "<p>two</p>", "<p>three</p>"]
    );
    assert_eq!(
        contents(&list.children[1].children),
        ["<p>nested bullet</p>"]
    );
    let (src, _) = Block::parse(&top[4].content).picture().unwrap();
    let written = std::fs::read(dir.join(&src)).unwrap();
    assert!(written.starts_with(b"\x89PNG"));
}

#[test]
fn pandoc_docx() {
    let (root, dir) = read_fixture("sample.docx");
    assert_pandoc_sample(
        &root,
        dir.path(),
        r#"<div class="picture small"><img src="pictures/rId10.png" alt="A small square"></div>"#,
        r#"<p class="quote">A quoted line.</p>"#,
    );
    let settings = doc::settings(&root);
    assert_eq!(settings.size, "A4");
    assert!(!settings.landscape);
}

#[test]
fn pandoc_odt() {
    let (root, dir) = read_fixture("sample.odt");
    assert_pandoc_sample(
        &root,
        dir.path(),
        r#"<div class="picture small"><img src="pictures/0.png" alt=""></div>"#,
        r#"<p class="quote">A quoted line.</p>"#,
    );
    let settings = doc::settings(&root);
    assert_eq!(settings.size, "Letter");
    assert_eq!(settings.font, "Times New Roman");
}
