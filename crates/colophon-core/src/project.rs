//! Reading and writing a Colophon project folder.
//!
//! ```text
//! my-book.colophon/
//!   book.json          metadata, page size, fonts, css, page/master order
//!   pages/<id>.json    one file per page (small, diff-friendly, merge-friendly)
//!   masters/<id>.json  one file per master
//!   assets/            images/, media/, fonts/, files/
//! ```

use crate::assets::{AssetKind, kind_of, sanitize_file_name};
use crate::model::{Book, FORMAT_VERSION};
use serde_json::{Map, Value};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{}: {source}", path.display())]
    Json { path: PathBuf, source: serde_json::Error },
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io { path: path.to_path_buf(), source }
}

fn json_err(path: &Path) -> impl FnOnce(serde_json::Error) -> Error + '_ {
    move |source| Error::Json { path: path.to_path_buf(), source }
}

/// A book together with the folder it lives in.
#[derive(Debug, Clone)]
pub struct Project {
    pub root: PathBuf,
    pub book: Book,
}

impl Project {
    /// Creates a new project folder with one blank page.
    pub fn create(root: impl Into<PathBuf>, title: &str) -> Result<Project> {
        let root = root.into();
        if root.join("book.json").exists() {
            return Err(Error::Invalid(format!("{} already contains a project", root.display())));
        }
        let mut p = Project { root, book: Book::new(title) };
        p.save()?;
        Ok(p)
    }

    pub fn open(root: impl Into<PathBuf>) -> Result<Project> {
        let root = root.into();
        let book_path = root.join("book.json");
        let text = fs::read_to_string(&book_path).map_err(io_err(&book_path))?;
        let mut head: Map<String, Value> = serde_json::from_str(&text).map_err(json_err(&book_path))?;

        let version = head.get("format_version").and_then(Value::as_u64).unwrap_or(0) as u32;
        if version == 0 || version > FORMAT_VERSION {
            return Err(Error::Invalid(format!(
                "{}: unsupported format_version {version} (this build reads up to {FORMAT_VERSION})",
                book_path.display()
            )));
        }

        let read_all = |key: &str, dir: &str| -> Result<Vec<Value>> {
            let ids = head.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
            ids.iter()
                .map(|id| {
                    let id = id.as_str().ok_or_else(|| Error::Invalid(format!("{key} must be a list of ids")))?;
                    check_id(id)?;
                    let path = root.join(dir).join(format!("{id}.json"));
                    let text = fs::read_to_string(&path).map_err(io_err(&path))?;
                    serde_json::from_str::<Value>(&text).map_err(json_err(&path))
                })
                .collect()
        };
        let pages = read_all("pages", "pages")?;
        let masters = read_all("masters", "masters")?;
        head.insert("pages".into(), Value::Array(pages));
        head.insert("masters".into(), Value::Array(masters));

        let mut book: Book = serde_json::from_value(Value::Object(head)).map_err(json_err(&book_path))?;
        book.sync_next_id();
        Ok(Project { root, book })
    }

    pub fn save(&mut self) -> Result<()> {
        if self.book.meta.identifier.is_empty() {
            self.book.meta.identifier = new_uuid();
        }
        self.book.format_version = FORMAT_VERSION;
        self.book.sync_next_id();

        for p in &self.book.pages {
            check_id(&p.id)?;
        }
        for m in &self.book.masters {
            check_id(&m.id)?;
        }

        fs::create_dir_all(self.root.join("pages")).map_err(io_err(&self.root))?;
        fs::create_dir_all(self.root.join("masters")).map_err(io_err(&self.root))?;
        fs::create_dir_all(self.root.join("assets")).map_err(io_err(&self.root))?;

        for p in &self.book.pages {
            write_json(&self.root.join("pages").join(format!("{}.json", p.id)), p)?;
        }
        for m in &self.book.masters {
            write_json(&self.root.join("masters").join(format!("{}.json", m.id)), m)?;
        }
        prune(&self.root.join("pages"), self.book.pages.iter().map(|p| p.id.as_str()))?;
        prune(&self.root.join("masters"), self.book.masters.iter().map(|m| m.id.as_str()))?;

        // book.json carries only the id lists, not the page contents.
        let mut head = match serde_json::to_value(&self.book).map_err(json_err(&self.root))? {
            Value::Object(m) => m,
            _ => unreachable!("Book serializes to an object"),
        };
        let ids = |v: Vec<&str>| Value::Array(v.into_iter().map(|s| Value::String(s.to_string())).collect());
        head.insert("pages".into(), ids(self.book.pages.iter().map(|p| p.id.as_str()).collect()));
        if self.book.masters.is_empty() {
            head.remove("masters");
        } else {
            head.insert("masters".into(), ids(self.book.masters.iter().map(|m| m.id.as_str()).collect()));
        }
        write_json(&self.root.join("book.json"), &Value::Object(head))
    }

    pub fn assets_dir(&self) -> PathBuf {
        self.root.join("assets")
    }

    /// Resolves an asset path like `images/brain.png` to a file on disk.
    pub fn asset_path(&self, rel: &str) -> PathBuf {
        self.root.join("assets").join(rel)
    }

    /// Writes in-memory bytes (a generated or pasted image) as a new asset and returns its asset path.
    pub fn add_asset_bytes(&self, name: &str, bytes: &[u8]) -> Result<String> {
        let name = sanitize_file_name(name);
        let kind = kind_of(&name);
        let dir = self.assets_dir().join(kind.dir());
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let target = dir.join(&name);
        fs::write(&target, bytes).map_err(io_err(&target))?;
        Ok(format!("{}/{name}", kind.dir()))
    }

    /// Copies a file into the project's assets and returns its asset path.
    /// Identical re-imports (same name, same size) reuse the existing file.
    pub fn add_asset(&self, src: &Path) -> Result<String> {
        let name = sanitize_file_name(src.file_name().and_then(|n| n.to_str()).unwrap_or("file"));
        let kind: AssetKind = kind_of(&name);
        let dir = self.assets_dir().join(kind.dir());
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let src_len = fs::metadata(src).map_err(io_err(src))?.len();

        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (name.clone(), String::new()),
        };
        let mut candidate = name.clone();
        let mut n = 1;
        loop {
            let target = dir.join(&candidate);
            match fs::metadata(&target) {
                Ok(m) if m.len() == src_len && same_bytes(src, &target) => break,
                Ok(_) => {
                    n += 1;
                    candidate = format!("{stem}-{n}{ext}");
                }
                Err(_) => {
                    fs::copy(src, &target).map_err(io_err(&target))?;
                    break;
                }
            }
        }
        Ok(format!("{}/{candidate}", kind.dir()))
    }
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    matches!((fs::read(a), fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

/// Page and master ids become file names, so they must be safe ones.
fn check_id(id: &str) -> Result<()> {
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        Ok(())
    } else {
        Err(Error::Invalid(format!("invalid id {id:?}: use letters, digits, '-' and '_' only")))
    }
}

fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut text = serde_json::to_string_pretty(value).map_err(json_err(path))?;
    text.push('\n');
    // Write-then-rename so a crash never leaves a half-written page behind.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(io_err(&tmp))?;
    fs::rename(&tmp, path).map_err(io_err(path))
}

/// Deletes `<id>.json` files whose id is no longer in the book.
fn prune<'a>(dir: &Path, keep: impl Iterator<Item = &'a str>) -> Result<()> {
    let keep: std::collections::HashSet<String> = keep.map(|id| format!("{id}.json")).collect();
    for entry in fs::read_dir(dir).map_err(io_err(dir))? {
        let entry = entry.map_err(io_err(dir))?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".json") && !keep.contains(&name) {
            fs::remove_file(entry.path()).map_err(io_err(&entry.path()))?;
        }
    }
    Ok(())
}

/// A random RFC 4122 version-4 UUID, without pulling in a dependency.
pub fn new_uuid() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut bytes = [0u8; 16];
    for chunk in bytes.chunks_mut(8) {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        chunk.copy_from_slice(&h.finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::model::{Kind, Object, TextBox};

    #[test]
    fn create_save_open_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("b.colophon");
        let mut p = Project::create(&root, "Test Book").unwrap();
        let oid = p.book.new_id("o");
        p.book.pages[0].objects.push(Object::new(
            oid,
            "Title",
            Rect::new(10.0, 20.0, 300.0, 60.0),
            Kind::Text(TextBox::new("<h1>Hello</h1>")),
        ));
        let extra = p.book.blank_page("Second");
        p.book.pages.push(extra);
        p.save().unwrap();

        let reopened = Project::open(&root).unwrap();
        assert_eq!(reopened.book.meta.title, "Test Book");
        assert_eq!(reopened.book.pages.len(), 2);
        assert_eq!(reopened.book.pages[0], p.book.pages[0]);
        assert!(!reopened.book.meta.identifier.is_empty());

        // Removing a page removes its file.
        let removed = p.book.pages.remove(1).id;
        p.save().unwrap();
        assert!(!root.join("pages").join(format!("{removed}.json")).exists());
    }

    #[test]
    fn rejects_unsafe_ids_and_new_versions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("b.colophon");
        let mut p = Project::create(&root, "T").unwrap();
        p.book.pages[0].id = "../evil".into();
        assert!(p.save().is_err());

        let mut p = Project::open(&root).unwrap();
        p.book.format_version = 1;
        p.save().unwrap();
        let text = fs::read_to_string(root.join("book.json")).unwrap().replace("\"format_version\": 1", "\"format_version\": 99");
        fs::write(root.join("book.json"), text).unwrap();
        assert!(Project::open(&root).is_err());
    }

    #[test]
    fn add_asset_dedupes_identical_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = Project::create(dir.path().join("b.colophon"), "T").unwrap();
        let src = dir.path().join("My Pic.png");
        fs::write(&src, b"not really a png").unwrap();
        let a = p.add_asset(&src).unwrap();
        let b = p.add_asset(&src).unwrap();
        assert_eq!(a, "images/My-Pic.png");
        assert_eq!(a, b);
        fs::write(&src, b"different bytes!!!").unwrap();
        assert_eq!(p.add_asset(&src).unwrap(), "images/My-Pic-2.png");
    }

    #[test]
    fn uuid_shape() {
        let u = new_uuid();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
    }
}
