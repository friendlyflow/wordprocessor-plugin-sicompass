//! The faces a document is laid out in, found the way the app finds them.
//!
//! The page on `d` is drawn by the app ([`sicompass_sdk::canvas::CanvasOp::StyledText`])
//! and the lines are broken here, so both must measure with the same font. Both ask
//! [`sicompass_sdk::fonts::face`] for the family. When it finds nothing (an empty
//! family, one not installed with no stand-in) the app draws in its own font,
//! DejaVu Sans Mono, bold for bold and never italic, and so does this, from a copy
//! of the same files (`fonts/`), which the PDF embeds too.

use std::collections::HashMap;

use sicompass_sdk::fonts::Face;

const MONO: &[u8] = include_bytes!("../fonts/DejaVuSansMono.ttf");
const MONO_BOLD: &[u8] = include_bytes!("../fonts/DejaVuSansMono-Bold.ttf");

/// The app's own font, as a face: what stands in for a family that is not there.
pub fn app_face(bold: bool) -> Face {
    let bytes = if bold { MONO_BOLD } else { MONO };
    Face::from_bytes(bytes, 0).expect("the bundled DejaVu Sans Mono is a font")
}

/// The kinds of letters a family can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mono,
    Sans,
    Serif,
}

impl Kind {
    /// The families to stand in for one of this kind, the likeliest there first. None
    /// for letters all as wide as each other: the app's own font is that.
    fn families(self) -> &'static [&'static str] {
        match self {
            Kind::Mono => &[],
            Kind::Sans => &["Liberation Sans", "Noto Sans", "DejaVu Sans", "Helvetica"],
            Kind::Serif => &["Liberation Serif", "Noto Serif", "DejaVu Serif", "Times"],
        }
    }
}

/// The kind `family` is, by its name. Most have no word for it, and most of those
/// are sans.
pub fn kind_of(family: &str) -> Kind {
    let name = family.trim().to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if name.is_empty() || any(&["mono", "courier", "code", "consol", "typewriter"]) {
        Kind::Mono
    } else if any(&["sans"]) {
        Kind::Sans
    } else if any(&[
        "serif",
        "times",
        "roman",
        "cambria",
        "georgia",
        "garamond",
        "palatino",
        "book antiqua",
        "bookman",
        "century",
        "baskerville",
        "caslon",
        "bodoni",
        "didot",
        "minion",
        "constantia",
    ]) {
        Kind::Serif
    } else {
        Kind::Sans
    }
}

/// The faces looked up so far, by family, bold and italic.
#[derive(Default)]
pub struct FontSet {
    faces: HashMap<(String, bool, bool), (Face, bool)>,
    /// Look nothing up on the computer: every family is the app's font. For tests
    /// that must not depend on what is installed.
    pub app_only: bool,
}

impl FontSet {
    /// Fonts as the app finds them.
    pub fn new() -> FontSet {
        FontSet::default()
    }

    /// Only the app's font, whatever is installed.
    pub fn app_only() -> FontSet {
        FontSet {
            app_only: true,
            ..FontSet::default()
        }
    }

    /// The face `family` is drawn in, bold and italic as near as it has.
    pub fn face(&mut self, family: &str, bold: bool, italic: bool) -> Face {
        self.entry(family, bold, italic).0
    }

    /// Whether `family` was found, itself or a stand-in. `false` for an empty
    /// family, which is the app's font by choice.
    pub fn found(&mut self, family: &str) -> bool {
        !family.trim().is_empty() && self.entry(family, false, false).1
    }

    /// The family that stands in for `family`, when it is not itself installed:
    /// `None` when it is there, or for an empty one.
    pub fn stand_in(&mut self, family: &str) -> Option<String> {
        if family.trim().is_empty() {
            return None;
        }
        let (face, found) = self.entry(family, false, false);
        if !found {
            return Some("DejaVu Sans Mono".to_owned());
        }
        (!face.family().eq_ignore_ascii_case(family.trim())).then(|| face.family().to_owned())
    }

    /// The family to draw `family` in: itself where the computer finds it, else the
    /// one of its kind that stands in. The app looks a family up by name and knows
    /// nothing of kinds, so this is what an item on a page names.
    pub fn drawn_in(&mut self, family: &str) -> String {
        if family.trim().is_empty() || self.app_only {
            return family.to_owned();
        }
        let (face, found) = self.entry(family, false, false);
        if found && sicompass_sdk::fonts::face(family, false, false).is_none() {
            face.family().to_owned()
        } else {
            family.to_owned()
        }
    }

    fn entry(&mut self, family: &str, bold: bool, italic: bool) -> (Face, bool) {
        let key = (family.trim().to_lowercase(), bold, italic);
        if let Some(found) = self.faces.get(&key) {
            return found.clone();
        }
        let system = if self.app_only {
            None
        } else {
            sicompass_sdk::fonts::face(family, bold, italic)
        };
        let system = system.or_else(|| {
            let kind = if self.app_only {
                Kind::Mono
            } else {
                kind_of(family)
            };
            kind.families()
                .iter()
                .find_map(|f| sicompass_sdk::fonts::face(f, bold, italic))
        });
        let found = match system {
            Some(face) => (face, true),
            None => (app_face(bold), false),
        };
        self.faces.insert(key, found.clone());
        found
    }

    /// Every family installed, for the header's font fields.
    pub fn families(&self) -> Vec<String> {
        if self.app_only {
            return Vec::new();
        }
        sicompass_sdk::fonts::families()
    }
}

/// How wide `text` is at `size` in `face`: what the app's font takes for what the
/// face lacks, as the app draws it.
pub fn width(face: &Face, text: &str, size: f32) -> f32 {
    face.width(text, size, size * sicompass_sdk::fonts::APP_FONT_ADVANCE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_font_is_monospace_at_its_known_advance() {
        let face = app_face(false);
        let w = width(&face, "iiii", 10.0);
        assert!((w - 40.0 * sicompass_sdk::fonts::APP_FONT_ADVANCE).abs() < 1e-3);
        assert!((width(&app_face(true), "MMMM", 10.0) - w).abs() < 1e-3);
    }

    #[test]
    fn app_only_finds_nothing_and_names_the_stand_in() {
        let mut fonts = FontSet::app_only();
        assert!(!fonts.found("Liberation Serif"));
        assert!(!fonts.found(""));
        assert_eq!(
            fonts.stand_in("Liberation Serif").as_deref(),
            Some("DejaVu Sans Mono")
        );
        assert_eq!(fonts.stand_in(""), None);
        assert!(fonts.families().is_empty());
        let bold = fonts.face("Anything", true, true);
        assert_eq!(bold.family(), app_face(true).family());
    }
}
