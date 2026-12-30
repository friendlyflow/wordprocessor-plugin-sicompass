//! The folder view: folders, and the documents the word processor opens.

use std::path::{Path, PathBuf};

/// The files the word processor opens: its own `.ff`, and the formats it reads
/// without writing them, Word's, OpenOffice's and PDF.
pub const OWN_EXTENSION: &str = "ff";
pub const READ_ONLY_EXTENSIONS: [&str; 3] = ["docx", "odt", "pdf"];

/// The pictures a document can hold.
pub const PICTURE_EXTENSIONS: [&str; 3] = ["png", "jpg", "jpeg"];

/// The folder a fresh install opens on: the home folder, as in the text
/// editor.
pub const DEFAULT_FOLDER: &str = "~";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
}

fn extension(name: &str) -> Option<String> {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
}

/// A `.ff` file, by its name.
pub fn is_own(name: &str) -> bool {
    extension(name).as_deref() == Some(OWN_EXTENSION)
}

/// A `.docx`, `.odt` or `.pdf` file, by its name.
pub fn is_read_only(name: &str) -> bool {
    extension(name).is_some_and(|e| READ_ONLY_EXTENSIONS.contains(&e.as_str()))
}

pub fn is_document(name: &str) -> bool {
    is_own(name) || is_read_only(name)
}

/// A picture the page can show, by its name.
pub fn is_picture(name: &str) -> bool {
    extension(name).is_some_and(|e| PICTURE_EXTENSIONS.contains(&e.as_str()))
}

/// The pictures in `dir` and its folders, `depth` deep, as paths relative to `dir`
/// with `/` between folders, in counting order. Hidden ones are left out. For the
/// pictures Ctrl+: offers to put in a document.
pub fn pictures(dir: &Path, depth: usize) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut names: Vec<(String, bool)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_dir = std::fs::metadata(e.path()).ok()?.is_dir();
            (!name.starts_with('.')).then_some((name, is_dir))
        })
        .collect();
    names.sort_by(|a, b| natord::compare_ignore_case(&a.0, &b.0));
    for (name, is_dir) in &names {
        if !is_dir && is_picture(name) {
            out.push(name.clone());
        }
    }
    if depth > 0 {
        for (name, is_dir) in names {
            if is_dir {
                out.extend(
                    pictures(&dir.join(&name), depth - 1)
                        .into_iter()
                        .map(|p| format!("{name}/{p}")),
                );
            }
        }
    }
    out
}

/// The folders and documents in `dir`: folders first, then files, each in
/// the order people count (`natord`), case ignored. Hidden entries are left
/// out, and a link counts as what it points to.
pub fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if meta.is_dir() {
            folders.push(name);
        } else if is_document(&name) {
            files.push(name);
        }
    }
    folders.sort_by(|a, b| natord::compare_ignore_case(a, b));
    files.sort_by(|a, b| natord::compare_ignore_case(a, b));
    Ok(folders
        .into_iter()
        .map(|name| Entry { name, is_dir: true })
        .chain(files.into_iter().map(|name| Entry {
            name,
            is_dir: false,
        }))
        .collect())
}

/// The folder a setting names: as written when absolute, under the home
/// folder otherwise (`~/` included). Blank is the default.
pub fn resolve_folder(setting: &str, home: Option<&Path>) -> PathBuf {
    let setting = setting.trim();
    let setting = if setting.is_empty() {
        DEFAULT_FOLDER
    } else {
        setting
    };
    let under_home = |rest: &str| match home {
        Some(home) => home.join(rest),
        None => PathBuf::from(rest),
    };
    if setting == "~" {
        return under_home("");
    }
    if let Some(rest) = setting.strip_prefix("~/") {
        under_home(rest)
    } else if Path::new(setting).is_absolute() {
        PathBuf::from(setting)
    } else {
        under_home(setting)
    }
}

/// The name a new document gets from what was typed: `.ff` added unless it
/// is already there. `None` for a name that is no name.
pub fn new_file_name(typed: &str) -> Option<String> {
    let name = typed.trim();
    if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
        return None;
    }
    Some(if is_own(name) {
        name.to_owned()
    } else {
        format!("{name}.{OWN_EXTENSION}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_folders_then_documents_in_counting_order() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        for f in [
            "b10.ff",
            "b9.FF",
            "a.docx",
            "notes.txt",
            ".hidden.ff",
            "c.odt",
            "d.xlsx",
            "e.PDF",
        ] {
            std::fs::write(p.join(f), b"").unwrap();
        }
        std::fs::create_dir(p.join("Zeta")).unwrap();
        std::fs::create_dir(p.join("alpha")).unwrap();
        std::fs::create_dir(p.join(".git")).unwrap();
        let names: Vec<(String, bool)> = list(p)
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.is_dir))
            .collect();
        assert_eq!(
            names,
            [
                ("alpha".into(), true),
                ("Zeta".into(), true),
                ("a.docx".into(), false),
                ("b9.FF".into(), false),
                ("b10.ff".into(), false),
                ("c.odt".into(), false),
                ("e.PDF".into(), false),
            ]
        );
    }

    #[test]
    fn pictures_are_found_below_a_folder_to_a_depth() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        std::fs::create_dir_all(p.join("pics/deeper/deepest")).unwrap();
        for f in [
            "b.PNG",
            "a.jpg",
            "doc.ff",
            ".hidden.png",
            "pics/c.jpeg",
            "pics/deeper/d.png",
            "pics/deeper/deepest/e.png",
        ] {
            std::fs::write(p.join(f), b"").unwrap();
        }
        assert_eq!(
            pictures(p, 2),
            ["a.jpg", "b.PNG", "pics/c.jpeg", "pics/deeper/d.png"]
        );
        assert_eq!(pictures(p, 0), ["a.jpg", "b.PNG"]);
    }

    #[test]
    fn the_folder_setting_is_under_home_unless_absolute() {
        let home = Path::new("/home/u");
        assert_eq!(
            resolve_folder("", Some(home)),
            home.join(""),
            "home, at first"
        );
        assert_eq!(resolve_folder("Letters", Some(home)), home.join("Letters"));
        assert_eq!(resolve_folder("~/a/b", Some(home)), home.join("a/b"));
        assert_eq!(resolve_folder("~", Some(home)), home.join(""));
        assert_eq!(
            resolve_folder("/srv/x", Some(home)),
            PathBuf::from("/srv/x")
        );
    }

    #[test]
    fn a_typed_name_becomes_a_ff_file() {
        assert_eq!(new_file_name("letter").as_deref(), Some("letter.ff"));
        assert_eq!(new_file_name(" letter.ff ").as_deref(), Some("letter.ff"));
        assert_eq!(new_file_name("2026.q1").as_deref(), Some("2026.q1.ff"));
        assert_eq!(new_file_name(""), None);
        assert_eq!(new_file_name("a/b"), None);
        assert_eq!(new_file_name(".."), None);
    }
}
