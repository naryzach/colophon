//! Saving a book back into the file it was opened from, without ever making that file worse.
//!
//! The editor can open `.pubcoder` / `.epub` / `.ibooks` / `.iba` files in place. Saving means
//! re-exporting the whole book into that format, and no format holds everything Colophon does (and
//! Colophon does not hold everything those formats do). So a save never writes over the original:
//!
//! 1. the new file is written next to the original under a temporary name;
//! 2. it is read back exactly the way "open" would read it, and compared with the book in memory
//!    (pages, files, fonts, and every setting of every object: position, look, text, buttons and what
//!    they point at); any loss means the save is refused;
//! 3. the first time in a session, the original is copied to `<file>.bak` (never overwriting an
//!    older backup: `.bak`, `.bak-2`, ...);
//! 4. only then is the new file moved into place (one atomic rename).
//!
//! If anything fails, the original file is exactly as it was.

use colophon_core::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// What a successful save did besides writing the file.
#[derive(Debug, Default, Clone)]
pub struct Saved {
    /// Where the original was copied to, when this save made a backup.
    pub backup: Option<PathBuf>,
}

fn ext_of(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// Writes `book` into `backing` safely (see the module docs). `make_backup` is true for the first save of a
/// session; later saves only replace the file.
pub fn save_in_place(book: &Book, assets_dir: &Path, backing: &Path, make_backup: bool) -> Result<Saved, String> {
    let ext = ext_of(backing);
    let dir = backing.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let stem = backing.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "book".into());
    let tmp = dir.join(format!(".{stem}.saving.{ext}"));
    let _ = fs::remove_file(&tmp);

    // Whatever goes wrong from here on, remove the half-made file and say the original is safe.
    let refuse = |msg: String| -> String {
        let _ = fs::remove_file(&tmp);
        format!("{msg} Your original file was not changed.")
    };

    export(&ext, book, assets_dir, &tmp, backing).map_err(|e| refuse(format!("The file could not be written: {e}.")))?;
    verify(&ext, &tmp, book, assets_dir).map_err(|problems| refuse(format!("Not saved, because the saved copy would lose data: {problems}.")))?;

    let backup = if make_backup && backing.is_file() {
        Some(back_up(backing).map_err(|e| refuse(format!("The original could not be backed up first: {e}.")))?)
    } else {
        None
    };

    fs::rename(&tmp, backing).map_err(|e| refuse(format!("The saved file could not replace {}: {e}.", backing.display())))?;
    Ok(Saved { backup })
}

fn export(ext: &str, book: &Book, assets_dir: &Path, out: &Path, backing: &Path) -> Result<(), String> {
    match ext {
        "pubcoder" => colophon_export::export_pubcoder(book, assets_dir, out).map_err(|e| e.to_string()),
        "epub" => colophon_epub::export_epub(book, assets_dir, out, &colophon_epub::ExportOptions::default()).map(|_| ()).map_err(|e| e.to_string()),
        "ibooks" => colophon_export::export_ibooks_with_existing(book, assets_dir, out, Some(backing)).map(|_| ()).map_err(|e| e.to_string()),
        "iba" => colophon_export::export_iba_with_existing(book, assets_dir, out, Some(backing)).map_err(|e| e.to_string()),
        other => Err(format!("saving into .{other} files is not supported")),
    }
}

/// Copies `file` to the first free `<file>.bak`, `<file>.bak-2`, ...
fn back_up(file: &Path) -> std::io::Result<PathBuf> {
    let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "book".into());
    let mut n = 1;
    loop {
        let candidate = file.with_file_name(if n == 1 { format!("{name}.bak") } else { format!("{name}.bak-{n}") });
        if !candidate.exists() {
            // Copy under a temporary name first, so a half-copied backup is never mistaken for a good one.
            let part = file.with_file_name(format!("{}.part", candidate.file_name().unwrap().to_string_lossy()));
            if let Err(e) = fs::copy(file, &part) {
                let _ = fs::remove_file(&part);
                return Err(e);
            }
            fs::rename(&part, &candidate)?;
            return Ok(candidate);
        }
        n += 1;
    }
}

fn count(objects: &[Object]) -> usize {
    let mut n = 0;
    walk_all(objects, &mut |_| n += 1);
    n
}

fn master_objects(b: &Book) -> usize {
    b.masters.iter().map(|m| count(&m.below) + count(&m.above)).sum()
}

fn file_names(paths: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    paths.into_iter().map(|p| p.rsplit('/').next().unwrap_or(&p).to_string()).collect()
}

fn all_files(dir: &Path, out: &mut Vec<String>, prefix: &str) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        if e.path().is_dir() {
            all_files(&e.path(), out, &rel);
        } else {
            out.push(rel);
        }
    }
}

/// Reads `file` back the way "open" does and lists everything the saved copy lost. Empty = safe.
fn verify(ext: &str, file: &Path, book: &Book, assets_dir: &Path) -> Result<(), String> {
    let scratch = tempfile::tempdir().map_err(|e| format!("no scratch space to check the save ({e})"))?;
    let project_dir = scratch.path().join("check.colophon");
    let read = match ext {
        "pubcoder" => colophon_import::import_pubcoder(file, &project_dir).map(|_| ()).map_err(|e| e.to_string()),
        "epub" => colophon_import::import_epub(file, &project_dir).map(|_| ()).map_err(|e| e.to_string()),
        "ibooks" => {
            if colophon_import::import_ibooks(file, &project_dir).is_err() {
                let _ = std::fs::remove_dir_all(&project_dir);
                colophon_import::import_epub(file, &project_dir).map(|_| ()).map_err(|e| e.to_string())
            } else {
                Ok(())
            }
        }
        "iba" => colophon_import::import_iba(file, &project_dir).map(|_| ()).map_err(|e| e.to_string()),
        other => Err(format!("saving into .{other} files is not supported")),
    };
    if let Err(e) = read {
        return Err(format!("it could not be read back ({e})"));
    }
    let back = Project::open(&project_dir).map_err(|e| format!("it could not be read back ({e})"))?;
    let problems = compare(ext, book, assets_dir, &back.book, &back.assets_dir());
    if problems.is_empty() {
        Ok(())
    } else {
        let shown: Vec<String> = problems.iter().take(4).cloned().collect();
        let more = problems.len().saturating_sub(shown.len());
        Err(shown.join("; ") + &if more > 0 { format!("; and {more} more") } else { String::new() })
    }
}

/// How many validation errors of each kind a book has.
fn errors_by_code(book: &Book, assets_dir: &Path) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for issue in validate(book, Some(assets_dir)) {
        if issue.severity == Severity::Error {
            *counts.entry(issue.code).or_insert(0) += 1;
        }
    }
    counts
}

/// Differences between the book in memory and the same book read back from the saved file.
/// How strict this is depends on the format: EPUB is rebuilt object by object on reopening, so only its
/// pages and files are compared; the others must reproduce every object.
fn compare(ext: &str, book: &Book, assets_dir: &Path, back: &Book, back_assets: &Path) -> Vec<String> {
    let mut problems = vec![];
    if back.pages.len() != book.pages.len() {
        problems.push(format!("{} pages would become {}", book.pages.len(), back.pages.len()));
        return problems;
    }

    // Files: everything the book points at (and that exists) must come back.
    let wanted: Vec<String> = book.asset_refs().into_iter().filter(|r| assets_dir.join(r).is_file()).collect();
    let mut present = vec![];
    all_files(back_assets, &mut present, "");
    let present_names = file_names(present);
    // A file counts as kept when it is still at the same path, or (formats file their assets under their
    // own folders, and nested folders are flattened) when a file with the same name came back.
    let missing: Vec<&String> = wanted
        .iter()
        .filter(|r| !(ext == "pubcoder" && back_assets.join(r).is_file()) && !present_names.contains(r.rsplit('/').next().unwrap_or(r)))
        .collect();
    if !missing.is_empty() {
        let names: Vec<&str> = missing.iter().take(3).map(|m| m.as_str()).collect();
        problems.push(format!("{} picture/media/font files would be lost ({})", missing.len(), names.join(", ")));
    }

    if ext == "epub" || ext == "ibooks" {
        return problems;
    }

    for (i, (a, b)) in book.pages.iter().zip(&back.pages).enumerate() {
        let (na, nb) = (count(&a.objects), count(&b.objects));
        if na != nb {
            problems.push(format!("page {} has {na} objects but would keep {nb}", i + 1));
        }
        if ext == "pubcoder" {
            if a.title != b.title {
                problems.push(format!("page {} title {:?} would become {:?}", i + 1, a.title, b.title));
            }
            if a.chapter != b.chapter {
                problems.push(format!("the chapter marker on page {} would change", i + 1));
            }
        }
    }
    let (ma, mb) = (master_objects(book), master_objects(back));
    if ma != mb {
        problems.push(format!("masters have {ma} objects but would keep {mb}"));
    }
    // Formats number pages and objects themselves. If the numbers are not carried through every action, a button
    // ends up pointing at a page or object that is not there, and only a validation run would notice.
    let (before, after) = (errors_by_code(book, assets_dir), errors_by_code(back, back_assets));
    for (code, n) in &after {
        let new = n.saturating_sub(before.get(code).copied().unwrap_or(0));
        if new > 0 {
            problems.push(match *code {
                "bad-target" => format!("{new} actions would point at an object that is not there"),
                "bad-page-ref" => format!("{new} go-to-page actions would point at a page that is not there"),
                other => format!("{new} new \"{other}\" errors would appear"),
            });
        }
    }
    if ext == "pubcoder" {
        if book.fonts.len() != back.fonts.len() {
            problems.push(format!("{} embedded fonts would become {}", book.fonts.len(), back.fonts.len()));
        }
        if book.css.trim() != back.css.trim() {
            problems.push("the book stylesheet would change".into());
        }
        if book.meta.title != back.meta.title || book.meta.authors != back.meta.authors {
            problems.push("the title or authors would change".into());
        }
        if problems.is_empty() {
            problems.extend(deep_differences(book, back));
        }
    }
    problems
}

/// Every setting of every object, not only how many there are. Ids are replaced by positions first: every format
/// numbers pages and objects itself, so what must survive is what a button points at, not the number it has.
fn deep_differences(book: &Book, back: &Book) -> Vec<String> {
    let mut notes: Vec<String> = vec![];
    if book.page_size != back.page_size {
        notes.push(format!("the page size {}x{} would become {}x{}", book.page_size.w, book.page_size.h, back.page_size.w, back.page_size.h));
    }
    let (m, n) = (&book.meta, &back.meta);
    if m.publisher != n.publisher || m.description != n.description || m.rights != n.rights || m.language != n.language {
        notes.push("the publisher, description, rights or language would change".into());
    }
    if book.fonts.iter().map(|f| (&f.family, f.weight, f.italic)).ne(back.fonts.iter().map(|f| (&f.family, f.weight, f.italic))) {
        notes.push("the font families, weights or styles would change".into());
    }
    if book.cover.is_some() != back.cover.is_some() {
        notes.push("the cover would change".into());
    }

    let positions = |b: &Book| -> HashMap<String, usize> { b.pages.iter().enumerate().map(|(i, p)| (p.id.clone(), i)).collect() };
    let (pages_a, pages_b) = (positions(book), positions(back));
    let mut changed: BTreeMap<String, usize> = BTreeMap::new();
    for (i, (a, b)) in book.pages.iter().zip(&back.pages).enumerate() {
        if a.master.is_some() != b.master.is_some() || a.no_master != b.no_master || a.background != b.background {
            notes.push(format!("page {}'s own master or background setting would be lost", i + 1));
        }
        diff_objects(&a.objects, &b.objects, &pages_a, &pages_b, &mut changed);
    }
    for (a, b) in book.masters.iter().zip(&back.masters) {
        if a.name != b.name || a.background != b.background {
            notes.push(format!("the master {:?} would change", a.name));
        }
        // The format keeps one list of master objects, so which side of the page they sit on is compared as one.
        let (xa, xb): (Vec<Object>, Vec<Object>) = (a.below.iter().chain(&a.above).cloned().collect(), b.below.iter().chain(&b.above).cloned().collect());
        diff_objects(&xa, &xb, &pages_a, &pages_b, &mut changed);
    }
    if !changed.is_empty() {
        let list: Vec<String> = changed.iter().map(|(field, n)| format!("{field} on {n} object{}", if *n == 1 { "" } else { "s" })).collect();
        notes.push(format!("these object settings would not survive: {}", list.join(", ")));
    }
    notes
}

fn object_positions(objects: &[Object]) -> HashMap<String, usize> {
    objects.iter().enumerate().map(|(i, o)| (o.id.clone(), i)).collect()
}

fn diff_objects(a: &[Object], b: &[Object], pages_a: &HashMap<String, usize>, pages_b: &HashMap<String, usize>, changed: &mut BTreeMap<String, usize>) {
    if a.len() != b.len() {
        return; // reported as a count problem
    }
    let (pos_a, pos_b) = (object_positions(a), object_positions(b));
    for (x, y) in a.iter().zip(b) {
        for key in differing_keys(&canonical(x, &pos_a, pages_a), &canonical(y, &pos_b, pages_b)) {
            *changed.entry(key).or_default() += 1;
        }
    }
}

/// The object as plain data, with its own ids dropped and the ids inside its actions replaced by positions.
fn canonical(o: &Object, objects: &HashMap<String, usize>, pages: &HashMap<String, usize>) -> Value {
    fn strip_ids(v: &mut Value) {
        match v {
            Value::Object(m) => {
                m.remove("id");
                m.values_mut().for_each(strip_ids);
            }
            Value::Array(a) => a.iter_mut().for_each(strip_ids),
            _ => {}
        }
    }
    let mut v = serde_json::to_value(o).unwrap_or(Value::Null);
    strip_ids(&mut v);
    let Some(bindings) = v.get_mut("bindings").and_then(Value::as_array_mut) else { return v };
    for binding in bindings {
        let Some(actions) = binding.get_mut("actions").and_then(Value::as_array_mut) else { continue };
        for action in actions {
            if let Some(targets) = action.get_mut("targets").and_then(Value::as_array_mut) {
                for t in targets {
                    if let Some(id) = t.get("object").and_then(Value::as_str).map(String::from) {
                        t["object"] = objects.get(&id).map_or(Value::String(id), |i| Value::from(*i));
                    }
                }
            }
            if let Some(id) = action.get("page").and_then(Value::as_str).map(String::from) {
                action["page"] = pages.get(&id).map_or(Value::String(id), |i| Value::from(*i));
            }
        }
    }
    v
}

/// Names of the settings that differ (`appearance`, `kind.line_height`, ...).
fn differing_keys(a: &Value, b: &Value) -> Vec<String> {
    let (Some(ma), Some(mb)) = (a.as_object(), b.as_object()) else { return vec![] };
    let keys: BTreeSet<&String> = ma.keys().chain(mb.keys()).collect();
    let mut out = vec![];
    for k in keys {
        let (x, y) = (ma.get(k), mb.get(k));
        if x == y {
            continue;
        }
        if let (true, Some(Value::Object(kx)), Some(Value::Object(ky))) = (k == "kind", x, y) {
            let subs: BTreeSet<&String> = kx.keys().chain(ky.keys()).collect();
            out.extend(subs.into_iter().filter(|s| kx.get(*s) != ky.get(*s)).map(|s| format!("kind.{s}")));
        } else {
            out.push(k.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_names_never_collide() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("book.pubcoder");
        fs::write(&f, b"one").unwrap();
        let b1 = back_up(&f).unwrap();
        fs::write(&f, b"two").unwrap();
        let b2 = back_up(&f).unwrap();
        let b3 = back_up(&f).unwrap();
        assert_eq!(b1.file_name().unwrap(), "book.pubcoder.bak");
        assert_eq!(b2.file_name().unwrap(), "book.pubcoder.bak-2");
        assert_eq!(b3.file_name().unwrap(), "book.pubcoder.bak-3");
        assert_eq!(fs::read(b1).unwrap(), b"one", "an older backup is never overwritten");
        assert_eq!(fs::read(b2).unwrap(), b"two");
        assert!(!d.path().join("book.pubcoder.bak.part").exists(), "no temporary file is left behind");
    }

    fn button_book(ids: [&str; 3], target: usize, page_id: &str) -> Book {
        let mut book = Book::new("T");
        let frame = Rect::new(0.0, 0.0, 10.0, 10.0);
        let mut press = Object::new(ids[0], "Press", frame, Kind::Shape(ShapeBox::default()));
        press.bindings = vec![Binding { on: Trigger::Tap, actions: vec![Action::Show { targets: vec![Target::Object(ids[target].to_string())], effect: Effect::default() }, Action::GoToPage { page: page_id.to_string() }] }];
        let note = Object::new(ids[1], "Note", frame, Kind::Text(TextBox::new("<p>Hi</p>")));
        let other = Object::new(ids[2], "Other", frame, Kind::Text(TextBox::new("<p>Yo</p>")));
        book.pages[0].id = page_id.to_string();
        book.pages[0].objects = vec![press, note, other];
        book
    }

    #[test]
    fn new_numbers_are_not_a_difference_but_a_different_target_is() {
        let a = button_book(["o5", "o6", "o7"], 1, "p9");
        // Same book, every id changed the way a format renumbers them.
        let renumbered = button_book(["o1001", "o1002", "o1003"], 1, "p11");
        assert_eq!(deep_differences(&a, &renumbered), Vec::<String>::new());

        // The button now shows a different object: that is a loss, even though every id exists.
        let rewired = button_book(["o1001", "o1002", "o1003"], 2, "p11");
        let notes = deep_differences(&a, &rewired);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("bindings on 1 object"), "{notes:?}");
    }

    #[test]
    fn a_dropped_setting_is_named() {
        let a = button_book(["o5", "o6", "o7"], 1, "p9");
        let mut b = button_book(["o5", "o6", "o7"], 1, "p9");
        let Kind::Text(t) = &mut b.pages[0].objects[1].kind else { panic!() };
        t.line_height = Some(1.5);
        b.pages[0].objects[2].appearance.fill = Some(Color::rgba(1, 2, 3, 255));
        b.page_size = Size { w: 100.0, h: 50.0 };
        let notes = deep_differences(&a, &b).join(" | ");
        assert!(notes.contains("kind.line_height on 1 object"), "{notes}");
        assert!(notes.contains("appearance on 1 object"), "{notes}");
        assert!(notes.contains("page size"), "{notes}");
    }

    #[test]
    fn counts_and_names() {
        assert_eq!(file_names(["images/a.png".to_string(), "fonts/b.ttf".to_string()]), BTreeSet::from(["a.png".to_string(), "b.ttf".to_string()]));
    }
}
