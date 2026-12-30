//! An open document: its `.ff` tree, and whether it may be written.
//!
//! A `.ff` file is read and written as it is. A Word, OpenOffice or PDF file is read
//! once into the same kind of tree ([`crate::import`]), its pictures written to a
//! folder of the plugin's own while it is open, and is never written:
//! [`Document::read_only`]. Its copy as `.ff` is what the user edits.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sicompass_sdk::ff::{self, FfDoc, Node};

use crate::{doc, files, import};

pub struct Document {
    pub path: PathBuf,
    pub doc: FfDoc,
    pub read_only: bool,
    /// Why it could not be opened. It then holds that text and nothing else, for
    /// the list and the page to show, and is never written.
    pub failed: Option<String>,
    /// The pages of a PDF, for the page on `d` to show as they look.
    pub(crate) pages: Option<Arc<import::PdfPages>>,
}

impl Document {
    pub fn new(path: PathBuf, root: Node, read_only: bool) -> Document {
        let mut root = root;
        // Every document shows a header, so its settings can be changed. It is
        // written only with the next change.
        if !doc::has_header(&root) {
            root.children
                .insert(0, doc::Settings::default().to_header());
            root.rehash();
        }
        Document {
            path,
            doc: FfDoc::new(root),
            read_only,
            failed: None,
            pages: None,
        }
    }

    /// What stands in for a document that could not be opened: `why`.
    pub fn failed(path: PathBuf, why: String) -> Document {
        let block = doc::Block {
            inline: sicompass_sdk::tags::escape(&why),
            ..doc::Block::default()
        };
        let root = Node::branch("", vec![Node::new(block.to_content())]);
        Document {
            failed: Some(why),
            ..Document::new(path, root, true)
        }
    }

    /// Open `path`: a `.ff` file as it is, an office file or a PDF
    /// read-only, its pictures written under `pictures_to`.
    pub fn open(path: &Path, pictures_to: &Path) -> Result<Document, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if crate::is_pdf(path) {
            let (root, pages) = import::read_pdf(path, pictures_to)?;
            return Ok(Document {
                pages: Some(Arc::new(pages)),
                ..Document::new(path.to_owned(), root, true)
            });
        }
        if files::is_read_only(&name) {
            let root = import::read(path, pictures_to)?;
            return Ok(Document::new(path.to_owned(), root, true));
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let root = ff::decode(&bytes).map_err(|e| format!("{e:?}"))?;
        Ok(Document::new(path.to_owned(), root, false))
    }

    /// The same document, as one of its own: what the page shows.
    pub fn copy(&self) -> Document {
        Document {
            path: self.path.clone(),
            doc: FfDoc::new(self.doc.root.clone()),
            read_only: self.read_only,
            failed: self.failed.clone(),
            pages: self.pages.clone(),
        }
    }

    /// The folder its pictures are found from.
    pub fn base(&self) -> PathBuf {
        self.path.parent().map(Path::to_owned).unwrap_or_default()
    }

    /// The file's name without its extension, for what is saved beside it.
    pub fn stem(&self) -> String {
        self.path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    /// Where a picture folder for a copy of an office document goes:
    /// `<name>-pictures` beside it.
    pub fn pictures_folder(&self) -> PathBuf {
        self.base().join(format!("{}-pictures", self.stem()))
    }

    /// Write the tree to its file, through a file beside it that then replaces it,
    /// so a crash mid-write never leaves half a document.
    pub fn save(&self) -> std::io::Result<()> {
        if self.read_only {
            return Err(std::io::Error::other("read-only"));
        }
        write_atomic(&self.path, &encode(&self.doc.root)?)
    }
}

pub fn encode(root: &Node) -> std::io::Result<Vec<u8>> {
    ff::encode(root).map_err(|e| std::io::Error::other(format!("{e:?}")))
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(path.file_name().unwrap_or_default());
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    if std::fs::write(&tmp, bytes).is_err() {
        return std::fs::write(path, bytes);
    }
    if let Ok(meta) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_without_a_header_is_given_one_and_saves_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.ff");
        let root = Node::branch("", vec![Node::new("<p>hi</p>")]);
        std::fs::write(&path, ff::encode(&root).unwrap()).unwrap();
        let d = Document::open(&path, dir.path()).unwrap();
        assert!(doc::has_header(&d.doc.root));
        assert_eq!(d.doc.root.children[1].content, "<p>hi</p>");
        d.save().unwrap();
        let back = ff::decode(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(back.children.len(), 2);
        assert_eq!(d.pictures_folder(), dir.path().join("a-pictures"));
    }

    #[test]
    fn an_office_document_is_never_written() {
        let d = Document::new("/x/a.docx".into(), doc::new_tree(), true);
        assert!(d.save().is_err());
        assert_eq!(d.stem(), "a");
    }
}
