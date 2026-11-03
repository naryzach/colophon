//! Opening files the operating system hands to the app: a double-click in the file explorer,
//! "Open with", a Finder open event, or a path on the command line.
//!
//! The desktop shell collects the paths (command line on Windows and Linux, open events on
//! macOS, and the command line of a second launch while the app is already running) and calls
//! [`Editor::open_external`]; everything that decides *what* to do with a file lives here so it
//! can be tested without a window.

use crate::Editor;
use serde_json::json;
use std::path::{Path, PathBuf};

/// How a file handed over by the OS is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A `.colophon` project folder.
    Project,
    /// A book that is edited in place (`.pubcoder`, `.epub`, `.iba`, `.ibooks`).
    InPlace,
    /// A document another tool made, imported into a new project (`.idml`, `.key`, `.pages`,
    /// `.pptx`, `.pdf`, ...).
    Import,
    Unsupported,
}

const IN_PLACE: &[&str] = &["pubcoder", "epub", "iba", "ibooks"];
const IMPORTABLE: &[&str] = &["idml", "indd", "indt", "designcraft", "key", "pages", "pptx", "pdf"];

fn extension_of(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn classify(path: &Path) -> Kind {
    if path.is_dir() {
        return Kind::Project;
    }
    let ext = extension_of(path);
    if IN_PLACE.contains(&ext.as_str()) {
        Kind::InPlace
    } else if IMPORTABLE.contains(&ext.as_str()) {
        Kind::Import
    } else {
        Kind::Unsupported
    }
}

/// `file:///C:/books/My%20Book.epub` -> `C:/books/My Book.epub` (also `file:///home/me/a.epub`).
pub fn path_from_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let mut bytes = Vec::with_capacity(rest.len());
    let raw = rest.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            let hex = std::str::from_utf8(&raw[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(v) = hex {
                bytes.push(v);
                i += 3;
                continue;
            }
        }
        bytes.push(raw[i]);
        i += 1;
    }
    let mut s = String::from_utf8_lossy(&bytes).into_owned();
    // "/C:/dir/file" is how a URL spells a Windows drive path
    let b = s.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        s.remove(0);
    }
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

/// The files named on a command line: skips the program name and flags (`--x`, macOS
/// `-psn_...`), understands `file:` URLs, and keeps only paths that exist.
pub fn paths_from_args<I, S>(args: I) -> Vec<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter()
        .skip(1)
        .filter_map(|a| {
            let a = a.as_ref().trim();
            if a.is_empty() || a.starts_with('-') {
                return None;
            }
            let p = if a.starts_with("file:") { path_from_url(a)? } else { PathBuf::from(a) };
            p.exists().then_some(p)
        })
        .collect()
}

impl Editor {
    /// True when the open book has changes that opening something else would discard.
    pub fn has_unsaved_changes(&self) -> bool {
        let s = self.lock();
        s.status().open && s.status().dirty
    }

    /// Opens a file handed over by the OS and returns the title of the book that is now open.
    /// Replaces the open book, so callers ask first when [`has_unsaved_changes`](Self::has_unsaved_changes).
    pub fn open_external(&self, path: &Path) -> Result<String, String> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.set_opening(Some(name));
        struct ClearOnDrop<'a>(&'a Editor);
        impl<'a> Drop for ClearOnDrop<'a> {
            fn drop(&mut self) {
                self.0.set_opening(None);
            }
        }
        let _guard = ClearOnDrop(self);

        let status = match classify(path) {
            Kind::Project | Kind::InPlace => self.call("open_project", json!({ "path": path }))?,
            Kind::Import => self.call("import_book", json!({ "file": path, "dest_dir": null }))?["status"].clone(),
            Kind::Unsupported => {
                let ext = extension_of(path);
                return Err(format!(
                    "Colophon cannot open {} files. It opens .pubcoder, .epub, .iba and .ibooks books and .colophon project folders, and imports .idml, .key, .pages, .pptx and .pdf documents.",
                    if ext.is_empty() { "these".to_string() } else { format!(".{ext}") }
                ));
            }
        };
        Ok(status["title"].as_str().unwrap_or("").to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"x").unwrap();
        p
    }

    #[test]
    fn files_are_classified_by_what_colophon_does_with_them() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(classify(d.path()), Kind::Project, "a folder is a project");
        for (name, kind) in [
            ("a.pubcoder", Kind::InPlace),
            ("b.EPUB", Kind::InPlace),
            ("c.Iba", Kind::InPlace),
            ("d.ibooks", Kind::InPlace),
            ("e.idml", Kind::Import),
            ("indd.indd", Kind::Import),
            ("indt.indt", Kind::Import),
            ("f.pptx", Kind::Import),
            ("g.pdf", Kind::Import),
            ("h.txt", Kind::Unsupported),
            ("noextension", Kind::Unsupported),
        ] {
            assert_eq!(classify(&touch(d.path(), name)), kind, "{name}");
        }
    }

    #[test]
    fn file_urls_are_decoded() {
        assert_eq!(path_from_url("file:///home/me/My%20Book.epub"), Some(PathBuf::from("/home/me/My Book.epub")));
        assert_eq!(path_from_url("file:///C:/Books/a%20b.pubcoder"), Some(PathBuf::from("C:/Books/a b.pubcoder")));
        assert_eq!(path_from_url("file://localhost/tmp/x.iba"), Some(PathBuf::from("/tmp/x.iba")));
        assert_eq!(path_from_url("file:///tmp/%C3%A9t%C3%A9.epub"), Some(PathBuf::from("/tmp/\u{e9}t\u{e9}.epub")));
        assert_eq!(path_from_url("file:///tmp/100%.epub"), Some(PathBuf::from("/tmp/100%.epub")), "a stray % is kept");
        assert_eq!(path_from_url("https://example.com/a.epub"), None);
        assert_eq!(path_from_url("file://"), None);
    }

    #[test]
    fn command_line_paths_skip_flags_and_missing_files() {
        let d = tempfile::tempdir().unwrap();
        let book = touch(d.path(), "My Book.epub");
        let url = format!("file:///{}", book.to_string_lossy().replace('\\', "/").trim_start_matches('/').replace(' ', "%20"));
        let got = paths_from_args(["colophon-app", "--dev", "-psn_0_12345", "", book.to_str().unwrap(), "missing.epub"]);
        assert_eq!(got, vec![book.clone()]);
        // the program name is never treated as a file, even though it is the first argument
        assert!(paths_from_args([book.to_str().unwrap()]).is_empty());
        // a folder (a project) counts, and so does a URL
        let folder = d.path().to_path_buf();
        assert_eq!(paths_from_args(["app", folder.to_str().unwrap()]), vec![folder]);
        let from_url = paths_from_args(["app", url.as_str()]);
        assert_eq!(from_url.len(), 1, "{url}");
        assert!(from_url[0].ends_with("My Book.epub"));
    }

    #[test]
    fn opening_a_project_and_an_epub_through_the_os_path() {
        let d = tempfile::tempdir().unwrap();
        let project = d.path().join("Demo.colophon");
        let epub = d.path().join("demo.epub");

        let e = Editor::new();
        e.call("new_demo", json!({ "path": project })).unwrap();
        e.call("export_epub", json!({ "out": epub })).unwrap();
        assert!(epub.is_file());

        // a fresh editor, like a freshly started app, opens each of them
        let e = Editor::new();
        assert!(!e.has_unsaved_changes());
        let title = e.open_external(&project).unwrap();
        assert!(!title.is_empty());
        assert_eq!(e.call("status", json!(null)).unwrap()["open"], true);

        let title_epub = e.open_external(&epub).unwrap();
        assert!(!title_epub.is_empty());
        let status = e.call("status", json!(null)).unwrap();
        assert_eq!(status["backing_file"].as_str().map(PathBuf::from), Some(epub.clone()), "an epub is edited in place");
        assert!(!e.has_unsaved_changes(), "a freshly opened book is clean");
    }

    #[test]
    fn unsupported_and_broken_files_give_plain_messages() {
        let d = tempfile::tempdir().unwrap();
        let e = Editor::new();
        let err = e.open_external(&touch(d.path(), "notes.txt")).unwrap_err();
        assert!(err.contains(".txt") && err.contains(".pubcoder"), "{err}");
        let err = e.open_external(&touch(d.path(), "noext")).unwrap_err();
        assert!(err.starts_with("Colophon cannot open these files"), "{err}");
        // a corrupt book is an error, not a panic, and leaves nothing open
        let err = e.open_external(&touch(d.path(), "broken.pubcoder")).unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(e.call("status", json!(null)).unwrap()["open"], false);
    }
}
