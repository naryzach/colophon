//! Saving back into the file a book was opened from must never make that file worse.
//! (An earlier version overwrote the original with no backup, and wrote a file whose pictures could not be found again.)

use colophon_core::*;
use colophon_editor::session::Session;
use std::fs;
use std::path::{Path, PathBuf};

const SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><!--logo--></svg>";

fn project_with_logo(dir: &Path) -> Project {
    let mut p = Project::create(dir.join("src.colophon"), "Backed Up").unwrap();
    let asset = p.add_asset_bytes("logo.svg", SVG.as_bytes()).unwrap();
    let id = p.book.new_id("o");
    p.book.pages[0].title = "One".into();
    p.book.pages[0].objects.push(Object::new(id, "Logo", Rect::new(10.0, 10.0, 100.0, 50.0), Kind::Image(ImageBox::new(asset))));
    p
}

fn make_pubcoder(dir: &Path) -> PathBuf {
    let p = project_with_logo(dir);
    let file = dir.join("book.pubcoder");
    colophon_export::export_pubcoder(&p.book, &p.assets_dir(), &file).unwrap();
    file
}

fn retitle(s: &mut Session, title: &str) {
    let mut page = s.book().unwrap().pages[0].clone();
    page.title = title.into();
    s.edit("Retitle", vec![Op::SetPage { page }]).unwrap();
}

fn list_files(dir: &Path, out: &mut Vec<String>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            list_files(&e.path(), out);
        } else {
            out.push(e.path().to_string_lossy().replace('\\', "/"));
        }
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    v.sort();
    v
}

#[test]
fn the_first_save_of_a_session_keeps_a_copy_of_the_original() {
    let d = tempfile::tempdir().unwrap();
    let file = make_pubcoder(d.path());
    let original = fs::read(&file).unwrap();

    let mut s1 = Session::new();
    s1.open(&file).unwrap();
    assert!(s1.status().last_backup.is_none());
    retitle(&mut s1, "Two");
    s1.save().unwrap();

    let bak = d.path().join("book.pubcoder.bak");
    assert!(bak.is_file(), "a backup is made: {:?}", names(d.path()));
    assert_eq!(fs::read(&bak).unwrap(), original, "the backup is the original, byte for byte");
    assert_ne!(fs::read(&file).unwrap(), original, "the file itself was updated");
    assert_eq!(s1.status().last_backup.as_deref(), Some(bak.to_string_lossy().as_ref()));

    // Later saves in the same session replace the file but do not pile up backups.
    retitle(&mut s1, "Three");
    s1.save().unwrap();
    assert_eq!(fs::read(&bak).unwrap(), original, "the backup still holds the original, not an intermediate save");
    assert!(!d.path().join("book.pubcoder.bak-2").exists());

    // A new session (the file may have changed meanwhile) keeps its own backup and never overwrites the old one.
    let after_session_one = fs::read(&file).unwrap();
    let mut s2 = Session::new();
    s2.open(&file).unwrap();
    retitle(&mut s2, "Four");
    s2.save().unwrap();
    let bak2 = d.path().join("book.pubcoder.bak-2");
    assert_eq!(fs::read(&bak2).unwrap(), after_session_one);
    assert_eq!(fs::read(&bak).unwrap(), original);

    // No temporary files are left behind, and the result opens again with the edit and its picture.
    assert_eq!(names(d.path()).iter().filter(|n| n.contains("saving") || n.ends_with(".part")).count(), 0, "{:?}", names(d.path()));
    let mut s3 = Session::new();
    s3.open(&file).unwrap();
    assert_eq!(s3.book().unwrap().pages[0].title, "Four");
    let Kind::Image(img) = &s3.book().unwrap().pages[0].objects[0].kind else { panic!("the picture should still be there") };
    assert_eq!(fs::read_to_string(s3.project().unwrap().assets_dir().join(&img.src)).unwrap(), SVG);
}

#[test]
fn a_save_that_would_lose_data_is_refused_and_changes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let file = make_pubcoder(d.path());
    let original = fs::read(&file).unwrap();

    let mut s = Session::new();
    s.open(&file).unwrap();
    // The PubCoder format has no group object here, so saving this would silently drop the group's contents.
    let mut page = s.book().unwrap().pages[0].clone();
    let child = Object::new("oc", "inner", Rect::new(0.0, 0.0, 10.0, 10.0), Kind::Shape(ShapeBox::default()));
    page.objects.push(Object::new("og", "group", Rect::new(0.0, 0.0, 30.0, 30.0), Kind::Group(Group { children: vec![child] })));
    s.edit("Add group", vec![Op::SetPage { page }]).unwrap();

    let err = s.save().unwrap_err();
    assert!(err.contains("Not saved"), "{err}");
    assert!(err.contains("original file was not changed"), "{err}");
    assert_eq!(fs::read(&file).unwrap(), original, "the original is untouched");
    assert_eq!(names(d.path()).iter().filter(|n| n.ends_with(".bak") || n.contains("saving") || n.ends_with(".part")).count(), 0, "nothing is left behind: {:?}", names(d.path()));
    assert!(s.status().dirty, "the author's changes are still unsaved");
    assert!(s.status().last_backup.is_none());

    // Fixing the cause makes the same session able to save, and the backup is made at that point.
    s.undo().unwrap();
    s.save().unwrap();
    assert_eq!(fs::read(d.path().join("book.pubcoder.bak")).unwrap(), original);
}

/// A page of objects that use the styling a book is made of: fills, borders, shadows, rotation, hidden
/// answers, alternative text, spacing, and buttons that reveal other objects or jump to a page.
fn add_styled_objects(s: &mut Session) {
    let mut page = s.book().unwrap().pages[0].clone();
    let frame = Rect::new(20.0, 30.0, 200.0, 80.0);

    let mut card = Object::new("c1", "Card", frame, Kind::Shape(ShapeBox::default()));
    card.appearance = Appearance {
        fill: Some(Color::rgba(235, 235, 235, 205)),
        border: Some(Border { color: Color::rgba(0, 0, 0, 255), width: 2.0, style: BorderStyle::Solid }),
        radius: 12.0,
        shadow: Some(Shadow { color: Color::rgba(0, 0, 0, 128), dx: 2.0, dy: 3.0, blur: 4.0, spread: 1.0 }),
    };
    card.rotation = 12.5;
    card.opacity = 0.5;
    card.locked = true;
    card.alt = "A gray card".into();
    card.class = "card tall".into();
    card.tags = vec!["card".into(), "tall".into()];
    card.css = "mix-blend-mode: multiply;".into();

    let mut answer = Object::new("c2", "Answer", frame, Kind::Text(TextBox::new("<p>The answer</p>")));
    answer.hidden = true;
    let Kind::Text(t) = &mut answer.kind else { unreachable!() };
    t.line_height = Some(1.4);
    t.letter_spacing = Some(0.5);
    t.columns = 2;
    t.column_gap = 12.0;

    let mut reveal = Object::new("c3", "Reveal", frame, Kind::Shape(ShapeBox::default()));
    reveal.appearance.radius = 8.0; // rounded, but no outline
    reveal.bindings = vec![Binding {
        on: Trigger::Tap,
        actions: vec![Action::Toggle { targets: vec![Target::Object("c2".into())], effect: Effect::default() }, Action::GoToPage { page: page.id.clone() }],
    }];
    page.objects.extend([card, answer, reveal]);
    s.edit("Add styled objects", vec![Op::SetPage { page }]).unwrap();
}

#[test]
fn styling_and_buttons_survive_a_save_and_reopen() {
    let d = tempfile::tempdir().unwrap();
    let file = make_pubcoder(d.path());
    let mut s = Session::new();
    s.open(&file).unwrap();
    add_styled_objects(&mut s);
    let before = s.book().unwrap().pages[0].objects.clone();
    s.save().unwrap(); // the save only goes through when the file read back matches, setting for setting

    let mut again = Session::new();
    again.open(&file).unwrap();
    let after = again.book().unwrap().pages[0].objects.clone();
    assert_eq!(after.len(), before.len());
    for (a, b) in before.iter().zip(&after) {
        assert_eq!(a.name, b.name);
        assert_eq!((a.frame, a.rotation, a.opacity, a.hidden, a.locked), (b.frame, b.rotation, b.opacity, b.hidden, b.locked), "{}", a.name);
        assert_eq!((&a.alt, &a.class, &a.tags, &a.css, &a.appearance), (&b.alt, &b.class, &b.tags, &b.css, &b.appearance), "{}", a.name);
        assert_eq!(a.kind, b.kind, "{}", a.name);
    }
    // The button still toggles the object it toggled, and still goes to the page it went to.
    let pages = again.book().unwrap().pages.clone();
    let answer_id = after.iter().find(|o| o.name == "Answer").unwrap().id.clone();
    let reveal = after.iter().find(|o| o.name == "Reveal").unwrap();
    assert_eq!(reveal.bindings[0].actions[0], Action::Toggle { targets: vec![Target::Object(answer_id)], effect: Effect::default() });
    assert_eq!(reveal.bindings[0].actions[1], Action::GoToPage { page: pages[0].id.clone() });
}

#[test]
fn a_setting_the_format_cannot_hold_stops_the_save_and_is_named() {
    let d = tempfile::tempdir().unwrap();
    let file = make_pubcoder(d.path());
    let original = fs::read(&file).unwrap();
    let mut s = Session::new();
    s.open(&file).unwrap();

    let mut page = s.book().unwrap().pages[0].clone();
    let mut text = Object::new("t1", "Centered", Rect::new(0.0, 0.0, 100.0, 40.0), Kind::Text(TextBox::new("<p>Hi</p>")));
    let Kind::Text(t) = &mut text.kind else { unreachable!() };
    t.text_align = Some("center".into()); // PubCoder has no such setting
    page.objects.push(text);
    s.edit("Center it", vec![Op::SetPage { page }]).unwrap();

    let err = s.save().unwrap_err();
    assert!(err.contains("kind.text_align"), "the message names what would be lost: {err}");
    assert_eq!(fs::read(&file).unwrap(), original, "the original is untouched");
    assert!(s.status().dirty);
    s.undo().unwrap();
    s.save().unwrap();
}

#[test]
fn an_epub_is_saved_in_place_with_a_backup_too() {
    let d = tempfile::tempdir().unwrap();
    let p = project_with_logo(d.path());
    let file = d.path().join("book.epub");
    colophon_epub::export_epub(&p.book, &p.assets_dir(), &file, &Default::default()).unwrap();
    let original = fs::read(&file).unwrap();

    let mut s = Session::new();
    s.open(&file).unwrap();
    retitle(&mut s, "Edited");
    s.save().unwrap();
    assert_eq!(fs::read(d.path().join("book.epub.bak")).unwrap(), original);

    let mut again = Session::new();
    again.open(&file).unwrap();
    assert_eq!(again.book().unwrap().pages.len(), 1);
    let mut found = vec![];
    list_files(&again.project().unwrap().assets_dir(), &mut found);
    assert!(found.iter().any(|f| f.contains("logo")), "the picture survived the save, files are: {found:?}");
}

#[test]
fn test_real_ibooks_inplace_roundtrip() {
    let ibooks_path_buf = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Downloads/Neuroanatomy Lab_Final_V3.ibooks");
    let ibooks_path = ibooks_path_buf.as_path();
    if !ibooks_path.is_file() {
        return;
    }

    let d = tempfile::tempdir().unwrap();
    let test_file = d.path().join("Neuroanatomy Lab_Final_V3.ibooks");
    fs::copy(ibooks_path, &test_file).unwrap();

    let mut s = Session::new();
    s.open(&test_file).unwrap();
    let initial_pages = s.book().unwrap().pages.len();
    assert!(initial_pages >= 30, "expected at least 30 pages, got {initial_pages}");
    assert_eq!(s.book().unwrap().page_size.w, 1024.0);
    assert_eq!(s.book().unwrap().page_size.h, 748.0);

    // Edit a page heading
    let mut page = s.book().unwrap().pages[0].clone();
    if let Some(first_text) = page.objects.iter_mut().find(|o| matches!(o.kind, Kind::Text(_))) {
        if let Kind::Text(ref mut tb) = first_text.kind {
            tb.html = format!("<p>Edited Neuroanatomy Lab Title In Place</p>");
        }
    }
    s.edit("Edit title", vec![Op::SetPage { page }]).unwrap();
    s.save().unwrap();

    // Verify backup was created
    let bak = d.path().join("Neuroanatomy Lab_Final_V3.ibooks.bak");
    assert!(bak.is_file(), "backup must be created");

    // Reopen in a new session and verify all pages, widgets, and objects survived
    let mut s2 = Session::new();
    s2.open(&test_file).unwrap();
    assert_eq!(s2.book().unwrap().pages.len(), initial_pages);
    assert_eq!(s2.book().unwrap().page_size.w, 1024.0);
    assert_eq!(s2.book().unwrap().page_size.h, 748.0);

    // Check that widget files (e.g. .kpf) in the zip archive survived
    let f = fs::File::open(&test_file).unwrap();
    let mut zip = zip::ZipArchive::new(f).unwrap();
    let widget_count = (0..zip.len()).filter(|&i| {
        let name = zip.by_index(i).unwrap().name().to_string();
        name.contains("assets/widgets/") || name.contains("horizontal all sections.kpf")
    }).count();
    assert!(widget_count > 0, "widgets must survive the save, found {widget_count}");
}


#[test]
fn saving_when_the_original_has_vanished_still_works_without_a_backup() {
    let d = tempfile::tempdir().unwrap();
    let file = make_pubcoder(d.path());
    let mut s = Session::new();
    s.open(&file).unwrap();
    fs::remove_file(&file).unwrap();
    retitle(&mut s, "Recreated");
    s.save().unwrap();
    assert!(file.is_file());
    assert!(s.status().last_backup.is_none());
    assert_eq!(names(d.path()).iter().filter(|n| n.ends_with(".bak")).count(), 0);
}

#[test]
fn an_iba_is_saved_in_place_with_text_and_objects() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("book.iba");
    let asset = d.path().join("logo.png");
    fs::write(&asset, b"fake png").unwrap();

    let mut book = Book::new("IBA Author Title");
    let mut p1 = book.blank_page("Page 1");
    p1.objects.push(Object::new("o1", "Heading", Rect::new(50.0, 50.0, 400.0, 50.0), Kind::Text(TextBox::new("<h1>Original Heading</h1>"))));
    p1.objects.push(Object::new("o2", "Body", Rect::new(50.0, 110.0, 400.0, 200.0), Kind::Text(TextBox::new("<p>Original paragraph</p>"))));
    p1.objects.push(Object::new("o3", "Logo", Rect::new(500.0, 50.0, 200.0, 200.0), Kind::Image(ImageBox::new("logo.png"))));
    p1.objects.push(Object::new("o4", "Frame", Rect::new(500.0, 260.0, 200.0, 50.0), Kind::Shape(ShapeBox::default())));
    book.pages = vec![p1];
    colophon_export::export_iba(&book, d.path(), &file).unwrap();
    let original = fs::read(&file).unwrap();

    let mut s = Session::new();
    s.open(&file).unwrap();
    assert_eq!(s.status().backing_file.as_deref(), Some(file.to_str().unwrap()));
    assert_eq!(s.book().unwrap().pages[0].objects.len(), 4);

    // Edit the text of the heading
    let mut page = s.book().unwrap().pages[0].clone();
    if let Kind::Text(ref mut t) = page.objects[0].kind {
        t.html = "<h1>Updated Heading In Place</h1>".into();
    }
    s.edit("Edit heading", vec![Op::SetPage { page }]).unwrap();
    s.save().unwrap();

    let bak = d.path().join("book.iba.bak");
    assert!(bak.is_file(), "backup file created");
    assert_eq!(fs::read(&bak).unwrap(), original);
    assert_ne!(fs::read(&file).unwrap(), original, "original file was updated");

    // Reopen in a fresh session and verify edits and all objects survived
    let mut s2 = Session::new();
    s2.open(&file).unwrap();
    assert_eq!(s2.book().unwrap().pages[0].objects.len(), 4);
    if let Kind::Text(ref t) = s2.book().unwrap().pages[0].objects[0].kind {
        assert!(t.html.contains("Updated Heading In Place"), "heading updated: {}", t.html);
    } else {
        panic!("expected text object");
    }
}

#[test]
fn an_iba_save_preserves_sidecar_files_from_original_bundle() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("book.iba");

    // Create an IBA file with an extra custom file
    let mut book = Book::new("Bundle Title");
    let mut p1 = book.blank_page("Page 1");
    p1.objects.push(Object::new("o1", "Text", Rect::new(50.0, 50.0, 400.0, 50.0), Kind::Text(TextBox::new("<p>Test</p>"))));
    book.pages = vec![p1];
    colophon_export::export_iba(&book, d.path(), &file).unwrap();

    // Inject an extra sidecar file into the archive (like iBooks Author Keynote or QuickLook folder)
    {
        let f = fs::OpenOptions::new().read(true).write(true).open(&file).unwrap();
        let mut zip = zip::ZipWriter::new_append(f).unwrap();
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("QuickLook/Thumbnail.jpg", opts).unwrap();
        std::io::Write::write_all(&mut zip, b"fake-jpg-thumbnail").unwrap();
        zip.finish().unwrap();
    }

    // Open, edit, and save in place
    let mut s = Session::new();
    s.open(&file).unwrap();
    let mut page = s.book().unwrap().pages[0].clone();
    if let Kind::Text(ref mut t) = page.objects[0].kind {
        t.html = "<p>Modified</p>".into();
    }
    s.edit("Modify", vec![Op::SetPage { page }]).unwrap();
    s.save().unwrap();

    // Check that QuickLook/Thumbnail.jpg was preserved in the updated file
    let f2 = fs::File::open(&file).unwrap();
    let mut archive = zip::ZipArchive::new(f2).unwrap();
    let mut entry = archive.by_name("QuickLook/Thumbnail.jpg").expect("sidecar file must be preserved");
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut entry, &mut buf).unwrap();
    assert_eq!(buf, b"fake-jpg-thumbnail");
}

#[test]
fn an_ibooks_is_saved_in_place_with_a_backup_too() {
    let d = tempfile::tempdir().unwrap();
    let p = project_with_logo(d.path());
    let file = d.path().join("book.ibooks");
    colophon_export::export_ibooks(&p.book, &p.assets_dir(), &file).unwrap();
    let original = fs::read(&file).unwrap();

    let mut s = Session::new();
    s.open(&file).unwrap();
    assert_eq!(s.status().backing_file.as_deref(), Some(file.to_str().unwrap()));
    retitle(&mut s, "Edited Apple Books Title");
    s.save().unwrap();

    assert_eq!(fs::read(d.path().join("book.ibooks.bak")).unwrap(), original);
    assert_ne!(fs::read(&file).unwrap(), original);

    let mut again = Session::new();
    again.open(&file).unwrap();
    assert_eq!(again.book().unwrap().pages.len(), 1);
    let mut found = vec![];
    list_files(&again.project().unwrap().assets_dir(), &mut found);
    assert!(found.iter().any(|f| f.contains("logo")), "the picture survived the save, files are: {found:?}");
}

