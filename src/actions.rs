//! What Ctrl+: offers to do in a paragraph's field.
//!
//! With text highlighted: make it bold, italic or underlined, give it a colour or
//! a highlight, make it a link (when it is an address), or take its formatting
//! off. With nothing highlighted: put a picture in after the paragraph, from the
//! pictures in the document's folder.
//!
//! The field shows text only, never tags, so an action does not change the
//! field: it formats the paragraph itself, saved at once ([`crate::rich`]), and
//! the field stays in Insert mode with the same text highlighted.

use sicompass_sdk::input::FieldContext;

use crate::rich::Format;
use crate::styles;

/// One thing Ctrl+: can do in a paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Format the highlighted text.
    Format(Format),
    /// Put the picture at this path (relative to the document) in after the
    /// paragraph.
    Picture(String),
}

const MARKS: &[(&str, Format)] = &[
    ("bold", Format::Bold),
    ("italic", Format::Italic),
    ("underline", Format::Underline),
    ("plain", Format::Plain),
];

impl Action {
    /// What comes back when it is picked.
    pub fn data(&self) -> String {
        match self {
            Action::Format(Format::Class(class)) => format!("class:{class}"),
            Action::Format(Format::Link(href)) => format!("link:{href}"),
            Action::Format(format) => MARKS
                .iter()
                .find(|(_, f)| f == format)
                .map_or("plain", |(name, _)| name)
                .to_owned(),
            Action::Picture(path) => format!("picture:{path}"),
        }
    }

    /// The action `data` names.
    pub fn from_data(data: &str) -> Option<Action> {
        let (kind, rest) = data.split_once(':').unwrap_or((data, ""));
        Some(match kind {
            "class" => Action::Format(Format::Class(styles::span_class(rest)?.id)),
            "link" if !rest.is_empty() => Action::Format(Format::Link(rest.to_owned())),
            "picture" if !rest.is_empty() => Action::Picture(rest.to_owned()),
            _ => Action::Format(MARKS.iter().find(|(name, _)| *name == data)?.1.clone()),
        })
    }

    /// The key of its label, `wordprocessor-action-<name>`, with the argument
    /// the label takes.
    pub fn label_key(&self) -> (String, Option<(&'static str, String)>) {
        match self {
            Action::Format(Format::Class(class)) => (format!("wordprocessor-action-{class}"), None),
            Action::Format(Format::Link(href)) => (
                "wordprocessor-action-link".to_owned(),
                Some(("address", href.clone())),
            ),
            Action::Format(_) => (format!("wordprocessor-action-{}", self.data()), None),
            Action::Picture(path) => (
                "wordprocessor-action-picture".to_owned(),
                Some(("file", path.clone())),
            ),
        }
    }
}

/// The actions for a paragraph's field: what can be done to the highlighted
/// text, or with none, the pictures that can go in after it.
pub fn paragraph_actions(field: &FieldContext, pictures: &[String]) -> Vec<Action> {
    if field.selection().is_some() {
        let mut out: Vec<Action> = MARKS[..3]
            .iter()
            .map(|(_, f)| Action::Format(f.clone()))
            .collect();
        out.extend(
            styles::SPAN_CLASSES
                .iter()
                .map(|s| Action::Format(Format::Class(s.id))),
        );
        if let Some(href) = address(field.selected()) {
            out.push(Action::Format(Format::Link(href)));
        }
        out.push(Action::Format(Format::Plain));
        return out;
    }
    pictures.iter().cloned().map(Action::Picture).collect()
}

/// Where highlighted text links to, when it is an address: a web address
/// (`https://…`, or `www.…`) or an e-mail address. The field has no room for
/// an address apart from the text, so text that is none cannot be a link.
pub fn address(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if ["http://", "https://", "mailto:"]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        return Some(text.to_owned());
    }
    if lower.starts_with("www.") && text.len() > 4 {
        return Some(format!("https://{text}"));
    }
    let (user, host) = text.split_once('@')?;
    (!user.is_empty() && host.contains('.') && !host.starts_with('.') && !host.ends_with('.'))
        .then(|| format!("mailto:{text}"))
}

/// The key of a header field, `margin: 25mm`, and where its value starts.
pub fn setting_of(text: &str) -> Option<(&str, usize)> {
    let colon = text.find(':')?;
    let start = colon + 1 + (text[colon + 1..].len() - text[colon + 1..].trim_start().len());
    Some((text[..colon].trim(), start))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str, caret: usize, anchor: Option<usize>) -> FieldContext {
        FieldContext {
            text: text.to_owned(),
            caret,
            anchor,
            row: String::new(),
        }
    }

    #[test]
    fn a_selection_offers_formatting_and_none_offers_pictures() {
        let pics = vec!["a.png".to_owned()];
        let with = paragraph_actions(&field("word", 4, Some(0)), &pics);
        assert_eq!(with[0], Action::Format(Format::Bold));
        assert!(with.contains(&Action::Format(Format::Class("green"))));
        assert_eq!(with.last(), Some(&Action::Format(Format::Plain)));
        assert!(!with.iter().any(|a| matches!(a, Action::Picture(_))));
        assert!(
            !with
                .iter()
                .any(|a| matches!(a, Action::Format(Format::Link(_)))),
            "a word is no address"
        );
        let without = paragraph_actions(&field("word", 4, None), &pics);
        assert_eq!(without, [Action::Picture("a.png".into())]);
    }

    #[test]
    fn an_address_can_be_a_link() {
        let got = paragraph_actions(&field("see www.x.org now", 13, Some(4)), &[]);
        assert!(got.contains(&Action::Format(Format::Link("https://www.x.org".into()))));
        assert_eq!(address("a@b.be").as_deref(), Some("mailto:a@b.be"));
        assert_eq!(
            address("https://x.org/a?b").as_deref(),
            Some("https://x.org/a?b")
        );
        for not in ["two words", "@x.org", "a@b", "www.", ""] {
            assert_eq!(address(not), None, "{not}");
        }
    }

    #[test]
    fn every_action_round_trips_through_its_data() {
        for action in [
            Action::Format(Format::Bold),
            Action::Format(Format::Italic),
            Action::Format(Format::Underline),
            Action::Format(Format::Class("highlight")),
            Action::Format(Format::Link("https://x.org/a:b".into())),
            Action::Format(Format::Plain),
            Action::Picture("a b/c.png".into()),
        ] {
            assert_eq!(Action::from_data(&action.data()), Some(action));
        }
        assert_eq!(Action::from_data("class:blink"), None);
        assert_eq!(Action::from_data("picture:"), None);
        assert_eq!(Action::from_data("wrap:b"), None);
    }

    #[test]
    fn a_setting_is_a_key_and_a_value() {
        assert_eq!(setting_of("margin:  2cm"), Some(("margin", 9)));
        assert_eq!(setting_of("no colon"), None);
    }
}
