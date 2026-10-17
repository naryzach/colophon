use colophon_core::geom::{Color, Rect, Size};
use colophon_core::*;
use colophon_export::*;
use std::fs;
use tempfile::tempdir;

fn sample_book() -> Book {
    let mut book = Book::new("Export Test Book");
    book.meta.authors = vec!["Colophon Author".into()];
    book.meta.language = "en-US".into();
    book.page_size = Size { w: 1024.0, h: 768.0 };

    // Master page
    let mut master = Master {
        id: "m1".into(),
        name: "Standard Master".into(),
        background: Some(Color { r: 240, g: 242, b: 245, a: 255 }),
        below: vec![],
        above: vec![],
    };
    let page_num_obj = Object::new(
        "o_header",
        "Header Title",
        Rect { x: 50.0, y: 30.0, w: 924.0, h: 40.0 },
        Kind::Text(TextBox::new("<h3>Colophon Publication</h3>")),
    );
    master.above.push(page_num_obj);
    book.masters.push(master);
    book.default_master = Some("m1".into());

    // Page 1
    let p1 = &mut book.pages[0];
    p1.title = "Introduction Page".into();
    p1.background = Some(Color { r: 255, g: 255, b: 255, a: 255 });

    let title_obj = Object::new(
        "o1",
        "Page Title",
        Rect { x: 100.0, y: 100.0, w: 800.0, h: 60.0 },
        Kind::Text(TextBox::new("<h1>Welcome to Colophon</h1>")),
    );
    let mut shape_obj = Object::new(
        "o2",
        "Hero Box",
        Rect { x: 100.0, y: 180.0, w: 400.0, h: 300.0 },
        Kind::Shape(ShapeBox {
            geometry: ShapeGeometry::Rect,
            pattern: None,
        }),
    );
    shape_obj.appearance.fill = Some(Color { r: 59, g: 130, b: 246, a: 255 });
    shape_obj.appearance.radius = 8.0;

    let mut button_obj = Object::new(
        "o3",
        "Next Button",
        Rect { x: 100.0, y: 500.0, w: 180.0, h: 50.0 },
        Kind::Button(Button {
            title: "Go to Page 2".into(),
            font_family: None,
            font_size: Some(16.0),
            color: Some(Color { r: 255, g: 255, b: 255, a: 255 }),
        }),
    );
    button_obj.appearance.fill = Some(Color { r: 16, g: 185, b: 129, a: 255 });
    button_obj.bindings.push(Binding {
        on: Trigger::Tap,
        actions: vec![Action::GoToPage { page: "p2".into() }],
    });

    p1.objects.push(title_obj);
    p1.objects.push(shape_obj);
    p1.objects.push(button_obj);

    // Page 2
    let mut p2 = book.blank_page("Page 2");
    p2.title = "Second Page".into();
    let p2_text = Object::new(
        "o4",
        "Body Text",
        Rect { x: 100.0, y: 100.0, w: 800.0, h: 400.0 },
        Kind::Text(TextBox::new("<p>This is the second page of our publication.</p>")),
    );
    p2.objects.push(p2_text);
    book.pages.push(p2);

    book.sync_next_id();
    book
}

#[test]
fn test_export_web() {
    let book = sample_book();
    let temp = tempdir().unwrap();
    let assets = temp.path().join("assets");
    fs::create_dir_all(&assets).unwrap();
    let out_dir = temp.path().join("web_pub");

    let report = export_web(&book, &assets, &out_dir).expect("export_web failed");
    assert_eq!(report.pages, 2);

    // Verify index.html exists and contains the book title
    let index_file = out_dir.join("index.html");
    assert!(index_file.is_file(), "index.html missing");
    let content = fs::read_to_string(&index_file).unwrap();
    assert!(content.contains("Export Test Book"));
    assert!(content.contains("EPUB/pages/"));

    // Verify pages exist
    let p1_file = out_dir.join("EPUB").join("pages").join("p1.xhtml");
    assert!(p1_file.is_file(), "p1.xhtml missing");
    let p1_html = out_dir.join("EPUB").join("pages").join("p1.html");
    assert!(p1_html.is_file(), "p1.html missing");
}

#[test]
fn test_export_pdf() {
    let book = sample_book();
    let temp = tempdir().unwrap();
    let assets = temp.path().join("assets");
    fs::create_dir_all(&assets).unwrap();
    let out_pdf = temp.path().join("output.pdf");

    export_pdf(&book, &assets, &out_pdf).expect("export_pdf failed");
    assert!(out_pdf.is_file(), "output.pdf missing");

    let bytes = fs::read(&out_pdf).unwrap();
    assert!(bytes.len() > 100);
    assert_eq!(&bytes[0..5], b"%PDF-");
}

#[test]
fn test_export_and_roundtrip_pubcoder() {
    let book = sample_book();
    let temp = tempdir().unwrap();
    let assets = temp.path().join("assets");
    fs::create_dir_all(&assets).unwrap();
    let out_pubcoder = temp.path().join("project.pubcoder");

    export_pubcoder(&book, &assets, &out_pubcoder).expect("export_pubcoder failed");
    assert!(out_pubcoder.is_file(), "project.pubcoder missing");

    // Verify zip contains required files
    let zip_file = fs::File::open(&out_pubcoder).unwrap();
    let mut archive = zip::ZipArchive::new(zip_file).unwrap();
    assert!(archive.by_name("mimetype").is_ok());
    assert!(archive.by_name("Contents/project.xml").is_ok());
    assert!(archive.by_name("Contents/assets.sqlite").is_ok());

    // Roundtrip: import back with colophon_import::import_pubcoder
    let import_dest = temp.path().join("roundtrip.colophon");
    let import_report = colophon_import::import_pubcoder(&out_pubcoder, &import_dest).expect("import_pubcoder failed");
    assert_eq!(import_report.pages, 2);

    // Verify imported project
    let imported_project = Project::open(&import_dest).expect("Failed to open roundtripped project");
    assert_eq!(imported_project.book.meta.title, "Export Test Book");
    assert_eq!(imported_project.book.pages.len(), 2);
}
