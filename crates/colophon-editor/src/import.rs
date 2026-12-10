//! "Import a book": turns a file made by another tool into a new Colophon project and opens it.
//!
//! The importer is chosen by file extension ([`importer_for`]). It runs without the session lock
//! (a large book takes seconds, and the editor must stay responsive), into a staging folder that
//! is renamed to `<book title>.colophon` once the title is known and removed if anything fails.

use crate::{Editor, recent};
use colophon_import::ImportReport;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

type ImportFn = fn(&Path, &Path) -> Result<ImportReport, String>;

/// The importer for a file extension (lowercase, no dot). Supporting another format is one arm here
/// (and the extension must be listed in [`crate::Filter::Books`]).
fn importer_for(ext: &str) -> Option<ImportFn> {
    match ext {
        "pubcoder" => Some(|src, dest| colophon_import::import_pubcoder(src, dest).map_err(|e| e.to_string())),
        "epub" => Some(|src, dest| colophon_import::import_epub(src, dest).map_err(|e| e.to_string())),
        "ibooks" | "iba" => Some(|src, dest| colophon_import::import_ibooks(src, dest).map_err(|e| e.to_string())),
        "idml" => Some(|src, dest| colophon_import::import_idml(src, dest).map_err(|e| e.to_string())),
        "indd" | "indt" => Some(|src, dest| colophon_import::import_indd(src, dest).map_err(|e| e.to_string())),
        "designcraft" => Some(|src, dest| colophon_import::import_designcraft(src, dest).map_err(|e| e.to_string())),
        "key" => Some(|src, dest| colophon_import::import_keynote(src, dest).map_err(|e| e.to_string())),
        "pages" => Some(|src, dest| colophon_import::import_pages(src, dest).map_err(|e| e.to_string())),
        "pptx" => Some(|src, dest| colophon_import::import_pptx(src, dest).map_err(|e| e.to_string())),
        "pdf" => Some(|src, dest| colophon_import::import_pdf(src, dest).map_err(|e| e.to_string())),
        _ => None,
    }
}

/// Extensions with an importer, as `.pubcoder, .ibooks` (for messages).
fn supported() -> String {
    let all = crate::Filter::Books.extensions();
    let list: Vec<String> = all.iter().filter(|e| importer_for(e).is_some()).map(|e| format!(".{e}")).collect();
    list.join(", ")
}

/// A folder-name-safe version of a book title: no characters Windows or Unix reject, no reserved
/// device names, no trailing dots or spaces, at most 80 characters.
pub fn sanitize_title(title: &str) -> String {
    let cleaned: String = title.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let mut name: String = words.join(" ").chars().take(80).collect();
    name = name.trim_end_matches(['.', ' ']).trim_start_matches('.').to_string();
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if name.is_empty() {
        "Imported book".into()
    } else if reserved {
        format!("{name} book")
    } else {
        name
    }
}

/// `<dir>/<stem>.colophon`, or `<stem>-2`, `<stem>-3`… when that already exists.
pub fn unique_project_path(dir: &Path, stem: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.colophon"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem}-{n}.colophon")))
        .find(|p| !p.exists())
        .expect("an unused name exists")
}

/// Where imported books go when the caller names no folder: Documents/Colophon in the home folder.
/// (Never next to the source file: that is often a synced folder, and a book can be hundreds of MB.)
pub fn default_dest_dir() -> Option<PathBuf> {
    dest_dir_under(std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from))
}

fn dest_dir_under(home: Option<PathBuf>) -> Option<PathBuf> {
    home.filter(|h| !h.as_os_str().is_empty()).map(|h| h.join("Documents").join("Colophon"))
}

#[derive(Deserialize)]
struct ImportArgs {
    file: PathBuf,
    #[serde(default)]
    dest_dir: Option<PathBuf>,
}

/// Removes the staging folder unless the import finished (also on a panic).
struct Staging {
    path: PathBuf,
    keep: bool,
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// A path pasted from Explorer ("Copy as path") has quotes around it.
fn clean_path(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().trim().trim_matches('"').trim())
}

fn report_json(r: &ImportReport, project: &Path, source: &Path) -> Value {
    json!({
        "title": r.title,
        "pages": r.pages,
        "objects": r.objects,
        "assets": r.assets,
        "asset_bytes": r.asset_bytes,
        "unsupported": r.unsupported,
        "warnings": r.warnings,
        "path": project,
        "source": source,
    })
}

/// `import_defaults`: where imports go when no folder is named, and which file types can be imported.
pub(crate) fn defaults() -> Value {
    let extensions: Vec<&str> = crate::Filter::Books.extensions().iter().copied().filter(|e| importer_for(e).is_some()).collect();
    json!({"dest_dir": default_dest_dir(), "extensions": extensions})
}

impl Editor {
    /// `import_book {file, dest_dir?}`: imports, opens the new project, returns `{status, report}`.
    pub(crate) fn import_book(&self, a: Value) -> Result<Value, String> {
        let a: ImportArgs = crate::args(a)?;
        let file = clean_path(&a.file);
        if file.as_os_str().is_empty() {
            return Err("choose a book to import".into());
        }
        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let Some(import) = importer_for(&ext) else {
            let what = if ext.is_empty() { "this file".to_string() } else { format!(".{ext} files") };
            return Err(format!("Colophon cannot import {what} yet; it can import {}", supported()));
        };
        if !file.exists() {
            return Err(format!("{} does not exist", file.display()));
        }

        let dir = match a.dest_dir.map(|d| clean_path(&d)).filter(|d| !d.as_os_str().is_empty()) {
            Some(d) => d,
            None => default_dest_dir().ok_or("cannot find your home folder; choose a destination folder")?,
        };
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;

        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let mut staging = Staging { path: dir.join(format!(".importing-{}-{nanos}", std::process::id())), keep: false };
        let report = import(&file, &staging.path).map_err(|e| format!("could not import {}: {e}", file.display()))?;

        // The folder gets its final name now that the title is known. A name taken in the
        // meantime (another import finishing at the same moment) makes the rename fail; try the next.
        let stem = sanitize_title(&report.title);
        let mut project = unique_project_path(&dir, &stem);
        let mut tries = 0;
        while let Err(e) = std::fs::rename(&staging.path, &project) {
            tries += 1;
            if !project.exists() || tries > 20 {
                return Err(format!("cannot move the imported book to {}: {e}", project.display()));
            }
            project = unique_project_path(&dir, &stem);
        }
        staging.keep = true;

        let mut s = self.lock();
        s.open(&project)?;
        recent::record(&project, &s.status().title);
        let status = serde_json::to_value(s.status()).map_err(|e| e.to_string())?;
        Ok(json!({"status": status, "report": report_json(&report, &project, &file)}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn titles_become_safe_folder_names() {
        assert_eq!(sanitize_title("Block 5: Study Guide?"), "Block 5 Study Guide");
        assert_eq!(sanitize_title("AC/DC \\ live"), "AC DC live");
        assert_eq!(sanitize_title("  Neuroanatomy   Lab\tManual  "), "Neuroanatomy Lab Manual");
        assert_eq!(sanitize_title("Ends with dots..."), "Ends with dots");
        assert_eq!(sanitize_title(".hidden"), "hidden");
        assert_eq!(sanitize_title("Café – 日本語"), "Café – 日本語");
        assert_eq!(sanitize_title(""), "Imported book");
        assert_eq!(sanitize_title("???"), "Imported book");
        assert_eq!(sanitize_title("con"), "con book");
        assert_eq!(sanitize_title("LPT1"), "LPT1 book");
        assert_eq!(sanitize_title("com10"), "com10");
        assert_eq!(sanitize_title(&"x".repeat(200)).chars().count(), 80);
    }

    #[test]
    fn colliding_names_get_a_number() {
        let d = tempfile::tempdir().unwrap();
        let first = unique_project_path(d.path(), "Book");
        assert_eq!(first, d.path().join("Book.colophon"));
        std::fs::create_dir(&first).unwrap();
        let second = unique_project_path(d.path(), "Book");
        assert_eq!(second, d.path().join("Book-2.colophon"));
        std::fs::create_dir(&second).unwrap();
        assert_eq!(unique_project_path(d.path(), "Book"), d.path().join("Book-3.colophon"));
        assert_eq!(unique_project_path(d.path(), "Other"), d.path().join("Other.colophon"));
    }

    #[test]
    fn default_destination_is_documents_colophon_never_next_to_the_source() {
        let home = PathBuf::from("home").join("ada");
        assert_eq!(dest_dir_under(Some(home.clone())), Some(home.join("Documents").join("Colophon")));
        assert_eq!(dest_dir_under(Some(PathBuf::new())), None);
        assert_eq!(dest_dir_under(None), None);
    }

    #[test]
    fn defaults_list_only_formats_with_an_importer() {
        let d = defaults();
        assert_eq!(d["extensions"], json!(["pubcoder", "epub", "ibooks", "iba", "idml", "indd", "indt", "designcraft", "key", "pages", "pptx", "pdf"]));
        let e = Editor::new();
        assert_eq!(e.call("import_defaults", Value::Null).unwrap()["extensions"], d["extensions"]);
    }

    #[test]
    fn the_books_filter_reaches_the_file_dialog() {
        use crate::{Dialogs, Filter};
        use std::sync::{Arc, Mutex};

        #[derive(Default)]
        struct Stub(Mutex<Vec<(Filter, bool)>>);
        impl Dialogs for Stub {
            fn pick_folder(&self, _: &str) -> Option<PathBuf> {
                None
            }
            fn pick_files(&self, _: &str, filter: &Filter, multiple: bool) -> Vec<PathBuf> {
                self.0.lock().unwrap().push((*filter, multiple));
                vec![PathBuf::from("a.pubcoder")]
            }
            fn save_file(&self, _: &str, _: &str, _: &str) -> Option<PathBuf> {
                None
            }
        }

        let stub = Arc::new(Stub::default());
        let e = Editor::with_dialogs(stub.clone());
        let picked = e.call("pick_files", json!({"filter": "books", "multiple": false, "title": "Choose a book"})).unwrap();
        assert_eq!(picked, json!(["a.pubcoder"]));
        assert_eq!(*stub.0.lock().unwrap(), vec![(Filter::Books, false)]);
        for ext in ["pubcoder", "ibooks", "iba", "idml", "indd", "indt", "designcraft", "key", "pages", "pptx", "pdf"] {
            assert!(Filter::Books.extensions().contains(&ext));
        }
        // Without native dialogs the UI falls back to a typed path and recognizes this message.
        let err = Editor::new().call("pick_files", json!({"filter": "books"})).unwrap_err();
        assert!(err.contains("dialogs"), "{err}");
    }

    #[test]
    fn pasted_paths_lose_their_quotes() {
        assert_eq!(clean_path(Path::new("  \"C:\\Books\\a b.pubcoder\" ")), PathBuf::from("C:\\Books\\a b.pubcoder"));
    }

    /// A tiny `.pubcoder`: one text box, one picture, one widget Colophon cannot convert.
    fn tiny_pubcoder(path: &Path, title: &str) {
        let xml = format!(
            r#"<SCProject>
  <SCProperties>
    <SCProperty name="bookTitle" type="string"><val>{title}</val></SCProperty>
    <SCProperty name="bookAuthor" type="string"><val>Ada Author</val></SCProperty>
  </SCProperties>
  <pages>
    <SCPage objectID="2">
      <properties><name>Page 1</name></properties>
      <SCProperties><SCProperty name="pageTitle" type="string"><val>Welcome</val></SCProperty></SCProperties>
      <objects>
        <SCText objectID="10">
          <SCProperties>
            <SCProperty name="x" type="n"><val>10@1</val></SCProperty>
            <SCProperty name="y" type="n"><val>20@1</val></SCProperty>
            <SCProperty name="w" type="n"><val>300@1</val></SCProperty>
            <SCProperty name="h" type="n"><val>80@1</val></SCProperty>
            <SCProperty name="htmlText" type="s"><val>Hello</val></SCProperty>
          </SCProperties>
        </SCText>
        <SCImage objectID="11">
          <SCProperties>
            <SCProperty name="image" type="s"><val>a1</val></SCProperty>
            <SCProperty name="w" type="n"><val>64@1</val></SCProperty>
            <SCProperty name="h" type="n"><val>64@1</val></SCProperty>
          </SCProperties>
        </SCImage>
        <SCFillInTheGaps objectID="12"><SCProperties></SCProperties></SCFillInTheGaps>
      </objects>
    </SCPage>
  </pages>
</SCProject>"#
        );

        let db = path.with_extension("sqlite");
        {
            let c = rusqlite::Connection::open(&db).unwrap();
            c.execute("create table asset (assetid text, name text, category text, path text, includeInPackage integer)", []).unwrap();
            c.execute("insert into asset values ('a1', 'pic.png', 'image', 'images/pic.png', 1)", []).unwrap();
        }

        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("Contents/project.xml", opts).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
        zip.start_file("Contents/assets.sqlite", opts).unwrap();
        zip.write_all(&std::fs::read(&db).unwrap()).unwrap();
        zip.start_file("Contents/Resources/images/pic.png", opts).unwrap();
        zip.write_all(b"not really a png").unwrap();
        zip.finish().unwrap();
        std::fs::remove_file(db).unwrap();
    }

    #[test]
    fn import_book_creates_opens_and_reports() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("source.pubcoder");
        tiny_pubcoder(&src, "Tiny: Book?");
        let out = d.path().join("library");
        let e = Editor::new();

        let r = e.call("import_book", json!({"file": src, "dest_dir": out})).unwrap();
        let project = out.join("Tiny Book.colophon");
        assert!(project.join("book.json").is_file());
        assert_eq!(r["status"]["open"], true);
        assert_eq!(r["status"]["title"], "Tiny: Book?");
        assert_eq!(r["status"]["pages"].as_array().unwrap().len(), 1);
        assert_eq!(Path::new(r["report"]["path"].as_str().unwrap()), project);
        assert_eq!(r["report"]["title"], "Tiny: Book?");
        assert_eq!(r["report"]["pages"], 1);
        assert_eq!(r["report"]["objects"], 3, "the widget Colophon cannot convert is imported as a placeholder text box");
        assert_eq!(r["report"]["assets"], 1);
        assert_eq!(r["report"]["asset_bytes"], 16);
        assert_eq!(r["report"]["unsupported"]["SCFillInTheGaps"], 1);
        assert_eq!(r["report"]["warnings"].as_array().unwrap().len(), 1, "one warning for the placeholder");

        // The book is open in the session and its picture was copied in.
        assert_eq!(e.call("get_book", Value::Null).unwrap()["pages"][0]["title"], "Welcome");
        let assets = e.call("list_assets", Value::Null).unwrap();
        assert_eq!(assets.as_array().unwrap().len(), 1);
        // No staging folder is left behind.
        let left: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().map(|f| f.file_name().to_string_lossy().to_string()).collect();
        assert_eq!(left, vec!["Tiny Book.colophon"]);

        // Importing the same book again does not overwrite the first copy.
        let again = e.call("import_book", json!({"file": format!("\"{}\"", src.display()), "dest_dir": out})).unwrap();
        assert_eq!(Path::new(again["report"]["path"].as_str().unwrap()), out.join("Tiny Book-2.colophon"));
        assert_eq!(e.call("status", Value::Null).unwrap()["root"], again["report"]["path"]);
    }

    #[test]
    fn the_import_runs_without_the_session_lock() {
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("source.pubcoder");
        tiny_pubcoder(&src, "Locked");
        let out = d.path().join("library");
        let e = Arc::new(Editor::new());

        // Hold the session lock the whole time: an import that needed it could not get as far as
        // finishing its project folder.
        let guard = e.session.lock().unwrap();
        let worker = {
            let (e, out) = (e.clone(), out.clone());
            std::thread::spawn(move || e.call("import_book", json!({"file": src, "dest_dir": out})))
        };
        let done = out.join("Locked.colophon").join("book.json");
        let start = Instant::now();
        while !done.is_file() {
            assert!(start.elapsed() < Duration::from_secs(20), "the import is waiting for the session lock");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!worker.is_finished(), "opening the project is the only step that needs the lock");
        drop(guard);
        let r = worker.join().unwrap().unwrap();
        assert_eq!(r["status"]["title"], "Locked");
    }

    #[test]
    fn import_book_errors_are_plain_messages_and_leave_nothing_behind() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("library");
        let e = Editor::new();

        let err = e.call("import_book", json!({"file": d.path().join("nope.pubcoder"), "dest_dir": out})).unwrap_err();
        assert!(err.contains("does not exist"), "{err}");

        let txt = d.path().join("notes.txt");
        std::fs::write(&txt, "hi").unwrap();
        let err = e.call("import_book", json!({"file": txt, "dest_dir": out})).unwrap_err();
        assert!(err.contains(".txt") && err.contains(".pubcoder"), "{err}");

        // Recognized by the file dialog but with no importer yet.
        let ib = d.path().join("book.ibooks");
        std::fs::write(&ib, "x").unwrap();
        let err = e.call("import_book", json!({"file": ib, "dest_dir": out})).unwrap_err();
        assert!(err.contains(".ibooks"), "{err}");

        let broken = d.path().join("broken.pubcoder");
        std::fs::write(&broken, "this is not a zip").unwrap();
        let err = e.call("import_book", json!({"file": broken, "dest_dir": out})).unwrap_err();
        assert!(err.contains("could not import"), "{err}");

        assert!(e.call("import_book", json!({"file": ""})).unwrap_err().contains("choose a book"));
        assert!(e.call("import_book", json!({})).unwrap_err().contains("bad arguments"));

        assert_eq!(std::fs::read_dir(&out).map(|r| r.count()).unwrap_or(0), 0, "a failed import leaves no staging folder");
        assert_eq!(e.call("status", Value::Null).unwrap()["open"], false);
    }

    #[test]
    fn import_broken_indd_returns_error() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("broken.indd");
        std::fs::write(&src, vec![0u8; 4096]).unwrap();
        let out = d.path().join("library");
        let e = Editor::new();
        let err = e.call("import_book", json!({"file": src, "dest_dir": out})).unwrap_err();
        assert!(err.contains("not an INDD file") || err.contains("InDesign"), "{err}");
    }
}
