//! Round trips through the PubCoder format: export a book, import the file again, and prove nothing the
//! book points at was lost. These tests exist because an earlier exporter wrote asset paths with a stray
//! `Resources/` prefix: the file looked fine, but re-importing it found no pictures at all.

use colophon_core::*;
use colophon_export::export_pubcoder;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

fn svg(marker: &str) -> String {
    format!("<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><!--{marker}--></svg>")
}

/// A book that uses every place a file can hide: object pictures, a gallery, a picture only mentioned inside
/// text, a stylesheet url, an embedded font, and the cover.
fn rich_project(root: &Path) -> Project {
    let mut p = Project::create(root.join("rich.colophon"), "Round Trip Book").unwrap();
    let assets = p.assets_dir();
    let put = |rel: &str, body: &str| {
        let f = assets.join(rel);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, body).unwrap();
    };
    put("images/logo.svg", &svg("logo"));
    put("images/inline.svg", &svg("inline"));
    put("images/g1.svg", &svg("g1"));
    put("images/g2.svg", &svg("g2"));
    put("images/bg.svg", &svg("bg"));
    put("images/cover.svg", &svg("cover"));
    put("fonts/Test.ttf", "not really a font");

    let b = &mut p.book;
    b.meta.authors = vec!["A. Author".into(), "B. Writer".into()];
    b.meta.publisher = "Test Press".into();
    b.meta.rights = "© 2026".into();
    b.meta.language = "fr".into();
    b.meta.description = "A book for testing".into();
    b.css = "p { background: url(assets/images/bg.svg); }".into();
    b.cover = Some("images/cover.svg".into());
    b.fonts.push(FontFace { family: "Display Face".into(), weight: 700, italic: true, src: "fonts/Test.ttf".into() });

    let mut ids = (0..8).map(|_| b.new_id("o")).collect::<Vec<_>>().into_iter();
    let frame = Rect::new(10.0, 10.0, 200.0, 100.0);
    let mut logo = Object::new(ids.next().unwrap(), "Logo", frame, Kind::Image(ImageBox::new("images/logo.svg")));
    logo.alt = "A logo".into();
    let text = Object::new(ids.next().unwrap(), "Text", frame, Kind::Text(TextBox::new("<p>See <img src=\"assets/images/inline.svg\" alt=\"\"/> here</p>")));
    let gallery = Object::new(
        ids.next().unwrap(),
        "Gallery",
        frame,
        Kind::Gallery(Gallery { items: vec![GalleryItem { src: "images/g1.svg".into(), caption: String::new(), alt: "one".into() }, GalleryItem { src: "images/g2.svg".into(), caption: String::new(), alt: "two".into() }], ..Default::default() }),
    );
    b.pages[0].title = "First page".into();
    b.pages[0].objects = vec![logo, text, gallery];

    let mut second = b.blank_page("Second page");
    second.chapter = Some("Chapter Two".into());
    second.objects = vec![Object::new(ids.next().unwrap(), "Note", frame, Kind::Text(TextBox::new("<p>Plain</p>")))];
    b.pages.push(second);

    let header = Object::new(ids.next().unwrap(), "Header", frame, Kind::Text(TextBox::new("<p>Running head</p>")));
    b.masters.push(Master { id: "m-header".into(), name: "Header".into(), background: None, below: vec![header], above: vec![] });
    b.default_master = Some("m-header".into());
    p.save().unwrap();
    p
}

fn count(objects: &[Object]) -> usize {
    let mut n = 0;
    walk_all(objects, &mut |_| n += 1);
    n
}

/// The asset catalog rows `(assetid, path)` plus the archive's entry names.
fn catalog(pubcoder: &Path) -> (Vec<(String, String)>, Vec<String>) {
    let mut zip = zip::ZipArchive::new(File::open(pubcoder).unwrap()).unwrap();
    let names: Vec<String> = (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().to_string()).collect();
    let mut db = Vec::new();
    zip.by_name("Contents/assets.sqlite").unwrap().read_to_end(&mut db).unwrap();
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::write(tmp.path(), db).unwrap();
    let conn = rusqlite::Connection::open(tmp.path()).unwrap();
    let mut q = conn.prepare("select assetid, path from asset order by path").unwrap();
    let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap().map(Result::unwrap).collect();
    (rows, names)
}

#[test]
fn catalog_paths_are_relative_to_resources_and_point_at_real_entries() {
    let dir = tempfile::tempdir().unwrap();
    let p = rich_project(dir.path());
    let out = dir.path().join("rich.pubcoder");
    export_pubcoder(&p.book, &p.assets_dir(), &out).unwrap();

    let (rows, names) = catalog(&out);
    // logo, inline (only mentioned in text), g1, g2, bg (only in the CSS), cover, and the font.
    assert_eq!(rows.len(), 7, "every file the book points at is catalogued, and nothing else: {rows:?}");
    for (id, path) in &rows {
        // The regression: this used to be `Resources/images/x.png`, so the file was never found again.
        assert!(!path.starts_with("Resources/"), "{path}");
        assert!(names.contains(&format!("Contents/Resources/{path}")), "{path} has no matching archive entry");
        assert_eq!(id.len(), 32, "ids look like PubCoder's: {id}");
        assert!(id.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase()), "{id}");
    }
    assert_eq!(rows.iter().map(|r| &r.0).collect::<HashSet<_>>().len(), rows.len(), "ids are unique");
    assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len(), "no archive entry appears twice");

    // PubCoder's own table layout, so tools that read it (including PubCoder) find the columns they expect.
    let mut zip = zip::ZipArchive::new(File::open(&out).unwrap()).unwrap();
    let mut db = Vec::new();
    zip.by_name("Contents/assets.sqlite").unwrap().read_to_end(&mut db).unwrap();
    let tmp = tempfile::NamedTempFile::new().unwrap();
    fs::write(tmp.path(), db).unwrap();
    let conn = rusqlite::Connection::open(tmp.path()).unwrap();
    let cols: Vec<String> = conn.prepare("pragma table_info(asset)").unwrap().query_map([], |r| r.get::<_, String>(1)).unwrap().map(Result::unwrap).collect();
    for c in ["rowid", "assetid", "name", "category", "path", "includeInPackage", "size", "width", "height", "duration", "digest", "thumb_XL"] {
        assert!(cols.iter().any(|x| x == c), "missing column {c} in {cols:?}");
    }
    let (w, h): (i64, i64) = conn.query_row("select width, height from asset where name = 'logo.svg'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((w, h), (40, 20), "picture sizes are recorded");
}

#[test]
fn a_round_trip_keeps_pages_files_fonts_and_details() {
    let dir = tempfile::tempdir().unwrap();
    let p = rich_project(dir.path());
    let out = dir.path().join("rich.pubcoder");
    export_pubcoder(&p.book, &p.assets_dir(), &out).unwrap();

    let back_dir = dir.path().join("back.colophon");
    colophon_import::import_pubcoder(&out, &back_dir).unwrap();
    let back = Project::open(&back_dir).unwrap();

    // Every file the original book points at (object pictures, text, CSS, font, cover) is present again.
    for r in p.book.asset_refs() {
        assert!(back.assets_dir().join(&r).is_file(), "{r} was lost in the round trip");
    }
    let report = validate(&back.book, Some(&back.assets_dir()));
    assert!(report.iter().all(|i| i.code != "missing-asset"), "{report:?}");

    // Structure.
    assert_eq!(back.book.pages.len(), 2);
    assert_eq!(back.book.pages[0].title, "First page");
    assert_eq!(back.book.pages[1].chapter.as_deref(), Some("Chapter Two"));
    for (a, b) in p.book.pages.iter().zip(&back.book.pages) {
        assert_eq!(count(&a.objects), count(&b.objects));
    }
    assert_eq!(back.book.masters.len(), 1);
    assert_eq!(back.book.masters[0].name, "Header");
    assert_eq!(back.book.default_master.as_deref(), Some(back.book.masters[0].id.as_str()));

    // Book-level details.
    assert_eq!(back.book.meta.title, "Round Trip Book");
    assert_eq!(back.book.meta.authors, vec!["A. Author", "B. Writer"]);
    assert_eq!(back.book.meta.publisher, "Test Press");
    assert_eq!(back.book.meta.rights, "© 2026");
    assert_eq!(back.book.meta.language, "fr");
    assert_eq!(back.book.css, p.book.css);
    assert_eq!(back.book.cover.as_deref(), Some("images/cover.svg"));
    assert_eq!(back.book.fonts.len(), 1);
    assert_eq!((back.book.fonts[0].family.as_str(), back.book.fonts[0].weight, back.book.fonts[0].italic), ("Display Face", 700, true));

    // The file behind a picture is the right file, byte for byte.
    let Kind::Image(img) = &back.book.pages[0].objects[0].kind else { panic!("first object should be the logo") };
    assert_eq!(fs::read_to_string(back.assets_dir().join(&img.src)).unwrap(), svg("logo"));
}

#[test]
fn two_files_with_the_same_name_do_not_collide() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::create(dir.path().join("dup.colophon"), "Dup").unwrap();
    let assets = p.assets_dir();
    for (folder, marker) in [("a", "from-a"), ("b", "from-b")] {
        let f = assets.join("images").join(folder).join("logo.svg");
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, svg(marker)).unwrap();
    }
    let ids = [p.book.new_id("o"), p.book.new_id("o")];
    let frame = Rect::new(0.0, 0.0, 50.0, 50.0);
    p.book.pages[0].objects = vec![
        Object::new(ids[0].clone(), "A", frame, Kind::Image(ImageBox::new("images/a/logo.svg"))),
        Object::new(ids[1].clone(), "B", frame, Kind::Image(ImageBox::new("images/b/logo.svg"))),
    ];
    let out = dir.path().join("dup.pubcoder");
    export_pubcoder(&p.book, &p.assets_dir(), &out).unwrap();

    let (rows, names) = catalog(&out);
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].1.to_ascii_lowercase(), rows[1].1.to_ascii_lowercase(), "each file gets its own path");
    assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len(), "no duplicate archive entries");

    let back_dir = dir.path().join("back.colophon");
    colophon_import::import_pubcoder(&out, &back_dir).unwrap();
    let back = Project::open(&back_dir).unwrap();
    let srcs: Vec<String> = back.book.pages[0].objects.iter().map(|o| match &o.kind { Kind::Image(i) => i.src.clone(), _ => String::new() }).collect();
    assert_ne!(srcs[0], srcs[1]);
    assert_eq!(fs::read_to_string(back.assets_dir().join(&srcs[0])).unwrap(), svg("from-a"));
    assert_eq!(fs::read_to_string(back.assets_dir().join(&srcs[1])).unwrap(), svg("from-b"));
}

#[test]
fn a_reference_to_a_missing_file_is_not_catalogued() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::create(dir.path().join("gone.colophon"), "Gone").unwrap();
    let id = p.book.new_id("o");
    p.book.pages[0].objects = vec![Object::new(id, "Ghost", Rect::new(0.0, 0.0, 10.0, 10.0), Kind::Image(ImageBox::new("images/ghost.png")))];
    let out = dir.path().join("gone.pubcoder");
    export_pubcoder(&p.book, &p.assets_dir(), &out).unwrap();
    let (rows, _) = catalog(&out);
    assert!(rows.is_empty(), "the catalog never lists a file the package does not contain: {rows:?}");
}

fn tap(actions: Vec<Action>) -> Vec<Binding> {
    vec![Binding { on: Trigger::Tap, actions }]
}

/// PubCoder numbers pages and objects itself, so ids change in the file. Every action has to follow its target to
/// the new number: a book whose buttons all point at missing pages after a save is a broken book.
#[test]
fn buttons_still_point_at_the_right_page_and_object_after_a_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Project::create(dir.path().join("links.colophon"), "Links").unwrap();
    let b = &mut p.book;
    let frame = Rect::new(0.0, 0.0, 50.0, 50.0);

    let second = b.blank_page("Second");
    let (first_id, second_id) = (b.pages[0].id.clone(), second.id.clone());
    b.pages.push(second);
    let ids: Vec<String> = (0..5).map(|_| b.new_id("o")).collect();

    let hint = Object::new(ids[0].clone(), "Hint", frame, Kind::Text(TextBox::new("<p>Hint</p>")));
    let mut ask = Object::new(ids[1].clone(), "Ask", frame, Kind::Shape(ShapeBox::default()));
    ask.bindings = tap(vec![
        Action::Toggle { targets: vec![Target::Object(ids[0].clone())], effect: Effect::default() },
        Action::Hide { targets: vec![Target::This], effect: Effect::default() },
        Action::GoToPage { page: second_id.clone() },
    ]);
    let mut back_button = Object::new(ids[2].clone(), "Back", frame, Kind::Shape(ShapeBox::default()));
    back_button.bindings = tap(vec![Action::GoToPage { page: first_id.clone() }]);
    b.pages[0].objects = vec![hint, ask];
    b.pages[1].objects = vec![back_button];

    // A running head on every page that jumps to the second page: master objects get renumbered too.
    let mut menu = Object::new(ids[3].clone(), "Menu", frame, Kind::Shape(ShapeBox::default()));
    menu.bindings = tap(vec![Action::GoToPage { page: second_id.clone() }]);
    b.masters.push(Master { id: "m-nav".into(), name: "Nav".into(), background: None, below: vec![], above: vec![menu] });
    b.default_master = Some("m-nav".into());
    assert!(validate(b, None).iter().all(|i| i.code != "bad-target" && i.code != "bad-page-ref"), "the starting book is sound");

    let out = dir.path().join("links.pubcoder");
    export_pubcoder(&p.book, &p.assets_dir(), &out).unwrap();
    let back_dir = dir.path().join("back.colophon");
    colophon_import::import_pubcoder(&out, &back_dir).unwrap();
    let back = Project::open(&back_dir).unwrap().book;

    let broken: Vec<_> = validate(&back, None).into_iter().filter(|i| i.code == "bad-target" || i.code == "bad-page-ref").collect();
    assert!(broken.is_empty(), "actions lost their targets: {broken:?}");

    // Not just "something exists": the action reaches the very same thing it did before.
    let find = |objects: &[Object], name: &str| objects.iter().find(|o| o.name == name).unwrap_or_else(|| panic!("{name} was lost")).clone();
    let hint = find(&back.pages[0].objects, "Hint");
    let ask = find(&back.pages[0].objects, "Ask");
    let actions = &ask.bindings[0].actions;
    assert_eq!(actions[0], Action::Toggle { targets: vec![Target::Object(hint.id.clone())], effect: Effect::default() });
    assert_eq!(actions[2], Action::GoToPage { page: back.pages[1].id.clone() });
    assert_eq!(find(&back.pages[1].objects, "Back").bindings[0].actions, vec![Action::GoToPage { page: back.pages[0].id.clone() }]);
    // The format has one list of master objects, so which side of the page content they sit on is not kept.
    let menu = find(&[back.masters[0].below.clone(), back.masters[0].above.clone()].concat(), "Menu");
    assert_eq!(menu.bindings[0].actions, vec![Action::GoToPage { page: back.pages[1].id.clone() }]);
}
