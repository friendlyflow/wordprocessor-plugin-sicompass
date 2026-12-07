//! A document as one HTML file: its paragraphs as HTML, lists as `<ul>` and `<ol>`,
//! with a style sheet made from [`crate::styles`] and the header's settings.
//!
//! A paragraph's content is nearly HTML already, but not quite: the app escapes a
//! bracket the user typed with a backslash, and a tag the app does not know is
//! text. So the content is read the way the page reads it
//! ([`sicompass_sdk::markup::parse`]) and written out again: the tags the word
//! processor knows as themselves, their attributes escaped, and everything else as
//! text, escaped for HTML.

use sicompass_sdk::ff::Node;
use sicompass_sdk::markup;

use crate::doc::{self, Block, Settings};
use crate::styles::{self, ListKind};

/// The HTML of the document at `root`, titled `title`. Pictures keep the `src` the
/// document gives them, so the file works beside the document.
pub fn write(root: &Node, title: &str) -> String {
    let settings = doc::settings(root);
    let mut body = String::new();
    let skip = usize::from(doc::has_header(root));
    for child in root.children.iter().skip(skip) {
        paragraph(child, 0, &mut body);
    }
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta name=\"generator\" content=\"sicompass word processor\">\n\
         <title>{}</title>\n<style>\n{}</style>\n</head>\n<body>\n{body}</body>\n</html>\n",
        escape(title),
        style_sheet(&settings),
    )
}

/// A paragraph and its items, `depth` lists deep.
fn paragraph(node: &Node, depth: usize, out: &mut String) {
    let block = Block::parse(&node.content);
    out.push_str(&open_tag(&block.tag, &block.classes));
    out.push_str(&inline(&block.inline));
    out.push_str(&format!("</{}>\n", block.tag));
    if node.children.is_empty() {
        return;
    }
    let (list, class) = match styles::list_kind(&block.classes) {
        ListKind::Numbers => ("ol", ["decimal", "lower-alpha", "lower-roman"][depth % 3]),
        ListKind::Bullets => ("ul", ["disc", "circle", "square"][depth % 3]),
    };
    out.push_str(&format!("<{list} class=\"{class}\">\n"));
    for child in &node.children {
        out.push_str("<li>");
        paragraph(child, depth + 1, out);
        out.push_str("</li>\n");
    }
    out.push_str(&format!("</{list}>\n"));
}

fn open_tag(tag: &str, classes: &[String]) -> String {
    if classes.is_empty() {
        format!("<{tag}>")
    } else {
        format!("<{tag} class=\"{}\">", escape(&classes.join(" ")))
    }
}

/// A paragraph's text with its inline markup, as HTML.
fn inline(text: &str) -> String {
    let mut out = String::new();
    nodes(&markup::parse(text), &mut out);
    out
}

fn nodes(list: &[markup::Node], out: &mut String) {
    for node in list {
        match node {
            // The older tags the app reads (`<input>` and the like) and its
            // backslash escapes go, as the page shows the text.
            markup::Node::Text(text) => {
                out.push_str(&escape(&sicompass_sdk::tags::strip_display(text)))
            }
            markup::Node::Element(e) => element(e, out),
        }
    }
}

fn element(e: &markup::Element, out: &mut String) {
    let attribute = |name: &str, value: &Option<String>| match value {
        Some(value) => format!(" {name}=\"{}\"", escape(value)),
        None => String::new(),
    };
    match e.tag {
        "img" => {
            out.push_str(&format!(
                "<img{}{} alt=\"{}\">",
                attribute("class", &classes(e)),
                attribute("src", &e.src),
                escape(e.alt.as_deref().unwrap_or_default()),
            ));
        }
        "video" => {
            out.push_str(&format!(
                "<video controls{}{}{}>",
                attribute("class", &classes(e)),
                attribute("src", &e.src),
                attribute("poster", &e.poster),
            ));
            nodes(&e.children, out);
            out.push_str("</video>");
        }
        "a" => {
            out.push_str(&format!(
                "<a{}{}>",
                attribute("class", &classes(e)),
                attribute("href", &e.href)
            ));
            nodes(&e.children, out);
            out.push_str("</a>");
        }
        tag => {
            out.push_str(&open_tag(tag, &e.classes));
            nodes(&e.children, out);
            out.push_str(&format!("</{tag}>"));
        }
    }
}

fn classes(e: &markup::Element) -> Option<String> {
    (!e.classes.is_empty()).then(|| e.classes.join(" "))
}

/// `text` as HTML text or a quoted attribute value.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// A font family as CSS: the name quoted, then the generic family it is nearest,
/// so a reader without the font gets the same kind of letters. An empty family is
/// the app's own font.
fn font_family(family: &str) -> String {
    let name: String = family
        .chars()
        .filter(|c| !matches!(c, '"' | '\\' | '<' | '>' | ';' | '{' | '}'))
        .collect();
    let name = name.trim();
    if name.is_empty() {
        return "\"DejaVu Sans Mono\", monospace".to_owned();
    }
    let lower = name.to_lowercase();
    let generic = if ["mono", "courier", "code", "consol"]
        .iter()
        .any(|w| lower.contains(w))
    {
        "monospace"
    } else if lower.contains("sans")
        || ["arial", "helvetica", "verdana"]
            .iter()
            .any(|w| lower.contains(w))
    {
        "sans-serif"
    } else {
        "serif"
    };
    format!("\"{name}\", {generic}")
}

fn css_color(rgba: u32) -> String {
    format!("#{:06x}", rgba >> 8)
}

fn number(n: f32) -> String {
    let s = format!("{n:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The style sheet: the page and font from the header, and every style the word
/// processor has, as the page on `d` lays them out.
fn style_sheet(settings: &Settings) -> String {
    let (w_mm, _) = settings.page_mm();
    let margin = settings.margin_mm;
    let mut css = String::new();
    css.push_str(&format!(
        "@page {{ size: {} {}; margin: {}mm }}\n",
        settings.size,
        if settings.landscape {
            "landscape"
        } else {
            "portrait"
        },
        number(margin),
    ));
    css.push_str(&format!(
        "html {{ font-size: {}pt }}\n",
        number(settings.font_size_pt)
    ));
    css.push_str(&format!(
        "body {{ font-family: {}; font-size: 1rem; line-height: {}; color: #000000; \
         max-width: {}mm; margin: 2em auto; padding: 0 1em }}\n",
        font_family(&settings.font),
        number(settings.line_height),
        number((w_mm - 2.0 * margin).max(10.0)),
    ));
    css.push_str("@media print { body { max-width: none; margin: 0; padding: 0 } }\n");
    for style in styles::BLOCK_STYLES {
        let selector = match style.class {
            Some(class) => format!("{}.{class}", style.tag),
            None => style.tag.to_owned(),
        };
        let mut rules = format!(
            "font-size: {}em; font-weight: {}; font-style: {}; margin: {}em {}rem {}em",
            number(style.size),
            if style.bold { "bold" } else { "normal" },
            if style.italic { "italic" } else { "normal" },
            number(style.before),
            number(style.indent),
            number(style.after),
        );
        if style.heading {
            rules.push_str(&format!(
                "; font-family: {}",
                font_family(settings.heading_family())
            ));
        }
        css.push_str(&format!("{selector} {{ {rules} }}\n"));
    }
    for (_, class, _) in styles::ALIGNMENTS {
        if let Some(class) = class {
            css.push_str(&format!(".{class} {{ text-align: {class} }}\n"));
        }
    }
    for span in styles::SPAN_CLASSES {
        let mut rules = Vec::new();
        if let Some(color) = span.color {
            rules.push(format!("color: {}", css_color(color)));
        }
        if let Some(back) = span.background {
            rules.push(format!("background: {}", css_color(back)));
        }
        css.push_str(&format!("span.{} {{ {} }}\n", span.id, rules.join("; ")));
    }
    css.push_str(&format!(
        "a {{ color: {} }}\n",
        css_color(styles::LINK_COLOR)
    ));
    css.push_str("img { max-width: 100% }\n");
    for (id, share) in styles::PICTURE_SIZES {
        css.push_str(&format!(
            ".picture.{id} img {{ width: {}% }}\n",
            number(share * 100.0)
        ));
    }
    // A picture with no size class is the default size, as on the page.
    if let Some((_, share)) = styles::PICTURE_SIZES
        .iter()
        .find(|(id, _)| *id == styles::DEFAULT_PICTURE_SIZE)
    {
        let others: Vec<String> = styles::PICTURE_SIZES
            .iter()
            .map(|(id, _)| format!(":not(.{id})"))
            .collect();
        css.push_str(&format!(
            ".picture{} img {{ width: {}% }}\n",
            others.concat(),
            number(share * 100.0)
        ));
    }
    css.push_str(&format!(
        ".{} {{ break-before: page }}\n",
        styles::PAGE_BREAK
    ));
    css.push_str("li > p, li > h1, li > h2, li > h3, li > div { margin: 0 0 0.3em }\n");
    for kind in [
        "decimal",
        "lower-alpha",
        "lower-roman",
        "disc",
        "circle",
        "square",
    ] {
        css.push_str(&format!(".{kind} {{ list-style-type: {kind} }}\n"));
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(paragraphs: Vec<Node>) -> Node {
        let mut root = doc::new_tree();
        root.children.truncate(1);
        root.children.extend(paragraphs);
        root
    }

    fn body(html: &str) -> &str {
        let start = html.find("<body>").unwrap();
        &html[start..]
    }

    #[test]
    fn a_document_is_a_whole_html_file_with_its_settings() {
        let mut root = doc(vec![Node::new("<p>Hi</p>")]);
        let mut settings = Settings {
            font: "Liberation Sans".to_owned(),
            heading_font: "Liberation Serif".to_owned(),
            font_size_pt: 12.0,
            margin_mm: 20.0,
            ..Settings::default()
        };
        settings.landscape = true;
        root.children[0] = settings.to_header();
        let html = write(&root, "Notes & <plans>");
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<meta charset=\"utf-8\">"));
        assert!(html.contains("<title>Notes &amp; &lt;plans&gt;</title>"));
        assert!(html.contains("@page { size: A4 landscape; margin: 20mm }"));
        assert!(html.contains("html { font-size: 12pt }"));
        assert!(html.contains("font-family: \"Liberation Sans\", sans-serif"));
        assert!(html.contains("h1 { font-size: 1.7em; font-weight: bold"));
        assert!(html.contains("font-family: \"Liberation Serif\", serif"));
        // 297 mm across, less two margins.
        assert!(html.contains("max-width: 257mm"));
        assert!(html.contains(".pagebreak { break-before: page }"));
        assert!(html.contains(".picture.small img { width: 25% }"));
        assert!(html.contains("span.red { color: #c62828 }"));
        // The header is settings, not a paragraph.
        assert!(!body(&html).contains("size:"));
        assert!(body(&html).contains("<p>Hi</p>"));
    }

    #[test]
    fn headings_and_styles_keep_their_tags_and_classes() {
        let root = doc(vec![
            Node::new("<p class=\"title center\">Title</p>"),
            Node::new("<h1>One</h1>"),
            Node::new("<h2>Two</h2>"),
            Node::new(
                "<p>a <b>bold</b>, <i>it</i>, <u>u</u> and <span class=\"red\">red</span></p>",
            ),
            Node::new("plain text another program wrote"),
        ]);
        let html = write(&root, "t");
        let body = body(&html);
        assert!(body.contains("<p class=\"title center\">Title</p>"));
        assert!(body.contains("<h1>One</h1>\n<h2>Two</h2>"));
        assert!(body.contains(
            "<p>a <b>bold</b>, <i>it</i>, <u>u</u> and <span class=\"red\">red</span></p>"
        ));
        assert!(body.contains("<p>plain text another program wrote</p>"));
    }

    #[test]
    fn a_numbered_list_is_an_ol_with_nested_items() {
        let mut steps = Node::new("<p class=\"numbers\">Steps</p>");
        let mut first = Node::new("<p class=\"numbers\">First</p>");
        first.children.push(Node::new("<p>Inner</p>"));
        steps.children.push(first);
        steps.children.push(Node::new("<p>Second</p>"));
        let mut bullets = Node::new("<p>Things</p>");
        bullets.children.push(Node::new("<p>thing</p>"));
        let html = write(&doc(vec![steps, bullets]), "t");
        let body = body(&html);
        assert!(
            body.contains(
                "<p class=\"numbers\">Steps</p>\n<ol class=\"decimal\">\n\
                 <li><p class=\"numbers\">First</p>\n<ol class=\"lower-alpha\">\n\
                 <li><p>Inner</p>\n</li>\n</ol>\n</li>\n\
                 <li><p>Second</p>\n</li>\n</ol>\n"
            ),
            "{body}"
        );
        assert!(
            body.contains("<p>Things</p>\n<ul class=\"disc\">\n<li><p>thing</p>\n</li>\n</ul>")
        );
    }

    #[test]
    fn typed_brackets_and_quotes_are_escaped() {
        let root = doc(vec![
            Node::new(format!(
                "<p>{} & co</p>",
                sicompass_sdk::tags::escape("<script>alert(1)</script>")
            )),
            Node::new("<p><span class='x\" onclick=\"bad'>s</span> <blink>old</blink></p>"),
            Node::new("<p><a href=\"https://example.com/?a=1&amp;b=&quot;2&quot;\">link</a></p>"),
        ]);
        let html = write(&root, "t");
        let body = body(&html);
        assert!(!body.contains("<script"), "{body}");
        assert!(
            body.contains("&lt;script&gt;alert(1)&lt;/script&gt; &amp; co"),
            "{body}"
        );
        assert!(!body.contains("onclick=\"bad"), "{body}");
        assert!(body.contains("&lt;blink&gt;old&lt;/blink&gt;"), "{body}");
        assert!(
            body.contains("<a href=\"https://example.com/?a=1&amp;b=&quot;2&quot;\">link</a>"),
            "{body}"
        );
    }

    #[test]
    fn a_picture_keeps_its_src_and_size() {
        let root = doc(vec![Node::new(
            Block::picture_of("pics/cat \"1\".jpg", "a <cat>").to_content(),
        )]);
        let html = write(&root, "t");
        let body = body(&html);
        assert!(
            body.contains(
                "<div class=\"picture medium\"><img src=\"pics/cat &quot;1&quot;.jpg\" alt=\"a &lt;cat&gt;\"></div>"
            ),
            "{body}"
        );
        assert!(html.contains(".picture.medium img { width: 50% }"));
    }

    #[test]
    fn the_app_font_and_odd_family_names_are_safe_css() {
        assert_eq!(font_family(""), "\"DejaVu Sans Mono\", monospace");
        assert_eq!(
            font_family("Evil\"; } body { x"),
            "\"Evil  body  x\", serif"
        );
        assert_eq!(font_family("Fira Code"), "\"Fira Code\", monospace");
    }
}
