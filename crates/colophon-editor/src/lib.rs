//! The editor backend: one document session behind a JSON command interface.
//!
//! Front ends (the Tauri desktop app, the browser editor served by [`server`]) never touch the
//! book directly; they send commands such as `edit`, `undo`, `render_page`, `export_epub`.

pub mod external;
pub mod import;
pub mod inplace;
pub mod recent;
pub mod server;
pub mod session;

use colophon_core::factory::{self, AssetRef};
use colophon_core::*;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use session::Session;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Native file dialogs. The desktop shell and the CLI server each provide an implementation.
pub trait Dialogs: Send + Sync {
    fn pick_folder(&self, title: &str) -> Option<PathBuf>;
    fn pick_files(&self, title: &str, filter: &Filter, multiple: bool) -> Vec<PathBuf>;
    fn save_file(&self, title: &str, name: &str, ext: &str) -> Option<PathBuf>;
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    Images,
    Media,
    Fonts,
    /// Books made by other tools that Colophon imports.
    Books,
    /// Formats that can be edited in place.
    #[serde(alias = "inplace")]
    InPlace,
    Any,
}

impl Filter {
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Filter::Images => &["png", "jpg", "jpeg", "gif", "webp", "svg", "avif"],
            Filter::Media => &["mp4", "m4v", "webm", "mov", "mp3", "m4a", "aac", "wav", "ogg"],
            Filter::Fonts => &["ttf", "otf", "woff", "woff2"],
            Filter::Books => &["pubcoder", "epub", "ibooks", "iba", "idml", "indd", "indt", "designcraft", "key", "pages", "pptx", "pdf"],
            Filter::InPlace => &["pubcoder", "epub", "iba", "ibooks"],
            Filter::Any => &[],
        }
    }

    /// The name a file dialog shows for this group of extensions.
    pub fn label(self) -> &'static str {
        match self {
            Filter::Images => "Images",
            Filter::Media => "Video and audio",
            Filter::Fonts => "Fonts",
            Filter::Books => "Books and documents",
            Filter::InPlace => "Editable books (.pubcoder, .epub, .iba, .ibooks)",
            Filter::Any => "Files",
        }
    }
}

/// Dialogs backed by the operating system (via `rfd`).
pub struct NativeDialogs;

impl Dialogs for NativeDialogs {
    fn pick_folder(&self, title: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(title).pick_folder()
    }

    fn pick_files(&self, title: &str, filter: &Filter, multiple: bool) -> Vec<PathBuf> {
        let mut d = rfd::FileDialog::new().set_title(title);
        if !filter.extensions().is_empty() {
            d = d.add_filter(filter.label(), filter.extensions());
        }
        if multiple { d.pick_files().unwrap_or_default() } else { d.pick_file().into_iter().collect() }
    }

    fn save_file(&self, title: &str, name: &str, ext: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(title).set_file_name(name).add_filter(ext, &[ext]).save_file()
    }
}

pub struct Editor {
    pub session: Mutex<Session>,
    dialogs: Option<std::sync::Arc<dyn Dialogs>>,
    opening: Mutex<Option<String>>,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

fn args<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| format!("bad arguments: {e}"))
}

fn to<T: serde::Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

#[derive(Deserialize)]
struct PathArgs {
    path: PathBuf,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Deserialize)]
struct IdArgs {
    id: String,
}

#[derive(Deserialize)]
struct EditArgs {
    label: String,
    ops: Vec<Op>,
}

#[derive(Deserialize)]
struct NewObjectArgs {
    kind: String,
    #[serde(default)]
    assets: Vec<String>,
}

#[derive(Deserialize)]
struct CloneArgs {
    objects: Vec<Object>,
}

#[derive(Deserialize)]
struct OutArgs {
    out: PathBuf,
}

#[derive(Debug, serde::Serialize)]
pub struct AssetInfo {
    pub path: String,
    pub kind: String,
    pub bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

fn walk_assets(dir: &Path, root: &Path, out: &mut Vec<AssetInfo>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if p.is_dir() {
            walk_assets(&p, root, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            let rel = rel.to_string_lossy().replace('\\', "/");
            let size = colophon_core::assets::image_size(&p);
            let kind = match colophon_core::assets::kind_of(&rel) {
                assets::AssetKind::Image => "image",
                assets::AssetKind::Video => "video",
                assets::AssetKind::Audio => "audio",
                assets::AssetKind::Font => "font",
                assets::AssetKind::Other => "other",
            };
            out.push(AssetInfo {
                path: rel,
                kind: kind.into(),
                bytes: e.metadata().map(|m| m.len()).unwrap_or(0),
                width: size.map(|s| s.0),
                height: size.map(|s| s.1),
            });
        }
    }
}

impl Editor {
    pub fn new() -> Self {
        Editor { session: Mutex::new(Session::new()), dialogs: None, opening: Mutex::new(None) }
    }

    pub fn with_dialogs(dialogs: std::sync::Arc<dyn Dialogs>) -> Self {
        Editor { session: Mutex::new(Session::new()), dialogs: Some(dialogs), opening: Mutex::new(None) }
    }

    pub fn set_opening(&self, name: Option<String>) {
        *self.opening.lock().unwrap_or_else(|e| e.into_inner()) = name;
    }

    pub fn get_opening(&self) -> Option<String> {
        self.opening.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Dialog commands run without the session lock so a slow dialog never freezes the editor.
    fn dialog(&self, cmd: &str, a: &Value) -> Option<Result<Value, String>> {
        let name = cmd.strip_prefix("pick_")?;
        let Some(d) = &self.dialogs else {
            return Some(Err("native dialogs are not available here; type the path instead".into()));
        };
        let title = a.get("title").and_then(Value::as_str).unwrap_or("Choose").to_string();
        Some(match name {
            "folder" => Ok(json!(d.pick_folder(&title))),
            "files" => {
                let filter = a.get("filter").cloned().and_then(|f| serde_json::from_value(f).ok()).unwrap_or(Filter::Any);
                let multiple = a.get("multiple").and_then(Value::as_bool).unwrap_or(false);
                Ok(json!(d.pick_files(&title, &filter, multiple)))
            }
            "save" => {
                let file = a.get("name").and_then(Value::as_str).unwrap_or("book.epub").to_string();
                let ext = a.get("ext").and_then(Value::as_str).unwrap_or("epub").to_string();
                Ok(json!(d.save_file(&title, &file, &ext)))
            }
            _ => Err(format!("unknown command {cmd:?}")),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Session> {
        // A panic inside a command must not brick the editor for the rest of the session.
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs one command. `args` is the command's JSON arguments (or `null`).
    pub fn call(&self, cmd: &str, a: Value) -> Result<Value, String> {
        if let Some(r) = self.dialog(cmd, &a) {
            return r;
        }
        match cmd {
            "import_defaults" => return Ok(import::defaults()),
            // Takes the session lock only to open the finished project; the import itself can run for seconds.
            "import_book" => return self.import_book(a),
            _ => {}
        }
        let mut s = self.lock();
        match cmd {
            "status" => {
                let mut st = s.status();
                st.opening = self.get_opening();
                to(st)
            }
            "configure" => {
                if let Some(p) = a.get("asset_prefix").and_then(Value::as_str) {
                    s.asset_prefix = p.to_string();
                }
                if let Some(h) = a.get("show_hidden").and_then(Value::as_bool) {
                    s.show_hidden = h;
                }
                let mut st = s.status();
                st.opening = self.get_opening();
                to(st)
            }
            "recent" => to(recent::list()),
            "new_project" => {
                let a: PathArgs = args(a)?;
                s.create(&a.path, a.title.as_deref().unwrap_or("Untitled Book"))?;
                recent::record(&a.path, &s.status().title);
                to(s.status())
            }
            "open_project" => {
                let a: PathArgs = args(a)?;
                s.open(&a.path)?;
                recent::record(&a.path, &s.status().title);
                to(s.status())
            }
            "new_demo" => {
                let a: PathArgs = args(a)?;
                s.create_demo(&a.path)?;
                recent::record(&a.path, &s.status().title);
                to(s.status())
            }
            "close_project" => {
                s.close();
                to(s.status())
            }
            "get_book" => to(s.book()?),
            "render_page" => {
                let a: IdArgs = args(a)?;
                to(s.render(&a.id)?)
            }
            "render_master" => {
                let a: IdArgs = args(a)?;
                to(s.render_master(&a.id)?)
            }
            "styles" => {
                // CSS for the canvas: fonts and the book's own CSS (the UI scopes it to the page area).
                let book = s.book()?;
                let prefix = s.asset_prefix.clone();
                let mut used = std::collections::BTreeSet::new();
                Ok(json!({
                    "fonts": colophon_epub::package::font_faces(book, &prefix, &mut used),
                    "widgets": colophon_epub::package::WIDGET_CSS,
                    "book": colophon_epub::package::rewrite_css_assets(&book.css, &prefix, &mut used),
                }))
            }
            "edit" => {
                let a: EditArgs = args(a)?;
                to(s.edit(&a.label, a.ops)?)
            }
            "undo" => to(s.undo()?),
            "redo" => to(s.redo()?),
            "save" => {
                s.save()?;
                to(s.status())
            }
            "validate" => {
                let p = s.project()?;
                to(validate(&p.book, Some(&p.assets_dir())))
            }
            "new_object" => {
                let a: NewObjectArgs = args(a)?;
                let root = s.project()?.assets_dir();
                let refs: Vec<AssetRef> = a
                    .assets
                    .iter()
                    .map(|p| AssetRef { path: p.clone(), size: colophon_core::assets::image_size(&root.join(p)) })
                    .collect();
                let o = factory::new_object(s.book_mut()?, &a.kind, &refs)?;
                to(o)
            }
            "clone_objects" => {
                let a: CloneArgs = args(a)?;
                to(s.book_mut()?.clone_objects(&a.objects))
            }
            "new_page" => {
                let title = a.get("title").and_then(Value::as_str).unwrap_or("").to_string();
                to(s.book_mut()?.blank_page(&title))
            }
            "duplicate_page" => {
                let a: IdArgs = args(a)?;
                to(s.book_mut()?.duplicate_page(&a.id).map_err(|e| e.to_string())?)
            }
            "new_master" => {
                let name = a.get("name").and_then(Value::as_str).unwrap_or("Master").to_string();
                let id = s.book_mut()?.new_id("m");
                to(Master { id, name, background: None, below: vec![], above: vec![] })
            }
            "list_assets" => {
                let root = s.project()?.assets_dir();
                let mut out = vec![];
                walk_assets(&root, &root, &mut out);
                to(out)
            }
            "import_asset" => {
                let a: PathArgs = args(a)?;
                let rel = s.project()?.add_asset(&a.path).map_err(|e| e.to_string())?;
                Ok(json!(rel))
            }
            "export_epub" => {
                let a: OutArgs = args(a)?;
                let p = s.project()?;
                let rep = colophon_epub::export_epub(&p.book, &p.assets_dir(), &a.out, &Default::default()).map_err(|e| e.to_string())?;
                Ok(json!({"pages": rep.pages, "assets": rep.assets, "asset_bytes": rep.asset_bytes, "warnings": rep.warnings, "out": a.out}))
            }
            "export_pubcoder" => {
                let a: OutArgs = args(a)?;
                let p = s.project()?;
                colophon_export::export_pubcoder(&p.book, &p.assets_dir(), &a.out).map_err(|e| e.to_string())?;
                Ok(json!({"out": a.out}))
            }
            "export_web" => {
                let a: OutArgs = args(a)?;
                let p = s.project()?;
                let rep = colophon_export::export_web(&p.book, &p.assets_dir(), &a.out).map_err(|e| e.to_string())?;
                Ok(json!({"pages": rep.pages, "assets": rep.assets, "asset_bytes": rep.asset_bytes, "warnings": rep.warnings, "out": a.out}))
            }
            "export_pdf" => {
                let a: OutArgs = args(a)?;
                let p = s.project()?;
                colophon_export::export_pdf(&p.book, &p.assets_dir(), &a.out).map_err(|e| e.to_string())?;
                Ok(json!({"out": a.out}))
            }
            "export_ibooks" | "export_iba" => {
                let a: OutArgs = args(a)?;
                let p = s.project()?;
                let rep = colophon_export::export_ibooks(&p.book, &p.assets_dir(), &a.out).map_err(|e| e.to_string())?;
                Ok(json!({"pages": rep.pages, "assets": rep.assets, "asset_bytes": rep.asset_bytes, "warnings": rep.warnings, "out": a.out}))
            }
            "preview_build" => {
                let dir = std::env::temp_dir().join(format!("colophon-preview-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                let p = s.project()?;
                colophon_epub::export_dir(&p.book, &p.assets_dir(), &dir, &Default::default()).map_err(|e| e.to_string())?;
                let pages: Vec<String> = p.book.pages.iter().map(|pg| pg.id.clone()).collect();
                s.preview_dir = Some(dir);
                Ok(json!({"base": "/preview/EPUB/pages/", "pages": pages}))
            }
            other => Err(format!("unknown command {other:?}")),
        }
    }

    /// Stores uploaded bytes (e.g. a picture chosen in the browser) as a project asset.
    pub fn upload(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
        let s = self.lock();
        s.project()?.add_asset_bytes(name, bytes).map_err(|e| e.to_string())
    }

    pub fn assets_dir(&self) -> Option<PathBuf> {
        self.lock().project.as_ref().map(|p| p.assets_dir())
    }

    pub fn preview_dir(&self) -> Option<PathBuf> {
        self.lock().preview_dir.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> (tempfile::TempDir, Editor) {
        let dir = tempfile::tempdir().unwrap();
        let e = Editor::new();
        e.call("new_demo", json!({"path": dir.path().join("d.colophon")})).unwrap();
        (dir, e)
    }

    #[test]
    fn json_command_flow() {
        let (_d, e) = editor();
        let st = e.call("status", Value::Null).unwrap();
        assert_eq!(st["open"], true);
        assert_eq!(st["pages"].as_array().unwrap().len(), 6);

        // Insert a text object on page 1 through the same calls the UI makes.
        let obj = e.call("new_object", json!({"kind": "text"})).unwrap();
        let book = e.call("get_book", Value::Null).unwrap();
        let mut page = book["pages"][0].clone();
        page["objects"].as_array_mut().unwrap().push(obj.clone());
        let out = e.call("edit", json!({"label": "Insert text", "ops": [{"op": "set_page", "page": page}]})).unwrap();
        assert!(out["rendered"][0]["html"].as_str().unwrap().contains(obj["id"].as_str().unwrap()));
        assert_eq!(out["status"]["undo_label"], "Insert text");

        let out = e.call("undo", Value::Null).unwrap();
        assert!(!out["rendered"][0]["html"].as_str().unwrap().contains(obj["id"].as_str().unwrap()));
    }

    #[test]
    fn errors_are_strings_not_panics() {
        let e = Editor::new();
        assert!(e.call("get_book", Value::Null).unwrap_err().contains("no project"));
        assert!(e.call("nonsense", Value::Null).unwrap_err().contains("unknown command"));
        assert!(e.call("edit", json!({"label": 1})).unwrap_err().contains("bad arguments"));
    }

    #[test]
    fn assets_and_objects_that_need_files() {
        let (d, e) = editor();
        assert!(e.call("new_object", json!({"kind": "image"})).is_err());
        let assets = e.call("list_assets", Value::Null).unwrap();
        assert_eq!(assets.as_array().unwrap().len(), 4);
        let src = d.path().join("pic.svg");
        std::fs::write(&src, "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100'/>").unwrap();
        let rel = e.call("import_asset", json!({"path": src})).unwrap();
        assert_eq!(rel, "images/pic.svg");
        let o = e.call("new_object", json!({"kind": "image", "assets": [rel]})).unwrap();
        assert_eq!(o["kind"]["type"], "image");
        assert_eq!(o["frame"]["w"], 200.0);
    }

    #[test]
    fn clone_and_duplicate_use_fresh_ids() {
        let (_d, e) = editor();
        let book = e.call("get_book", Value::Null).unwrap();
        let objs = book["pages"][0]["objects"].clone();
        let copies = e.call("clone_objects", json!({"objects": objs})).unwrap();
        assert_ne!(copies[0]["id"], objs[0]["id"]);
        let dup = e.call("duplicate_page", json!({"id": "reveal"})).unwrap();
        assert_ne!(dup["id"], "reveal");
    }

    #[test]
    fn export_and_preview() {
        let (d, e) = editor();
        let out = d.path().join("out.epub");
        let rep = e.call("export_epub", json!({"out": out})).unwrap();
        assert_eq!(rep["pages"], 6);
        assert!(out.is_file());
        let pv = e.call("preview_build", Value::Null).unwrap();
        assert_eq!(pv["pages"].as_array().unwrap().len(), 6);
        assert!(e.preview_dir().unwrap().join("EPUB/pages/quiz.xhtml").is_file());
        std::fs::remove_dir_all(e.preview_dir().unwrap()).ok();
    }
}
