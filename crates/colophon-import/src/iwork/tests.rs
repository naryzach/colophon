//! End-to-end tests on small synthetic iWork packages.
//!
//! The fixtures are built the way the real files are laid out (zip, `Index/*.iwa` Snappy chunks,
//! archive records, protobuf messages by field number), so these exercise the whole path from bytes
//! to a Colophon project without needing a real Keynote or Pages file.

use super::archive::tests::stream;
use super::proto::tests::{field_bytes, field_f32, field_varint, reference};
use super::{KeynoteOptions, import_keynote, import_keynote_with, import_pages, snappy, ty};
use colophon_core::geom::Color;
use colophon_core::*;
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn point(x: f32, y: f32) -> Vec<u8> {
    let mut p = field_f32(1, x);
    p.extend(field_f32(2, y));
    p
}

pub fn color(r: f32, g: f32, b: f32) -> Vec<u8> {
    let mut c = field_varint(1, 1);
    for (n, v) in [(3, r), (4, g), (5, b), (6, 1.0)] {
        c.extend(field_f32(n, v));
    }
    c
}

pub fn geometry(x: f32, y: f32, w: f32, h: f32) -> Vec<u8> {
    let mut g = field_bytes(1, &point(x, y));
    g.extend(field_bytes(2, &point(w, h)));
    g.extend(field_varint(3, 3));
    g.extend(field_f32(4, 0.0));
    g
}

/// `TSD.DrawableArchive` with an optional hyperlink.
pub fn drawable(x: f32, y: f32, w: f32, h: f32, link: Option<&str>) -> Vec<u8> {
    let mut d = field_bytes(1, &geometry(x, y, w, h));
    if let Some(l) = link {
        d.extend(field_bytes(4, l.as_bytes()));
    }
    d
}

/// `TSWP.ShapeInfoArchive`: a rectangle (path source: four corners) with optional text and style.
pub fn shape_info(x: f32, y: f32, w: f32, h: f32, link: Option<&str>, storage: Option<u64>, style: Option<u64>) -> Vec<u8> {
    let mut path = vec![];
    for (t, p) in [(1u64, (0.0, 0.0)), (2, (w, 0.0)), (2, (w, h)), (2, (0.0, h))] {
        let mut e = field_varint(1, t);
        e.extend(field_bytes(2, &point(p.0, p.1)));
        path.extend(field_bytes(1, &e));
    }
    path.extend(field_bytes(1, &field_varint(1, 5)));
    let mut bezier = field_bytes(2, &point(w, h));
    bezier.extend(field_bytes(3, &path));
    let source = field_bytes(5, &bezier);

    let mut shape = field_bytes(1, &drawable(x, y, w, h, link));
    if let Some(s) = style {
        shape.extend(reference(2, s));
    }
    shape.extend(field_bytes(3, &source));
    let mut info = field_bytes(1, &shape);
    if let Some(s) = storage {
        info.extend(reference(4, s));
    }
    info
}

pub fn storage(text: &str) -> Vec<u8> {
    field_bytes(3, text.as_bytes())
}

/// A shape style (TSWP.ShapeStyleArchive) with a solid fill and a 3 pt solid outline.
pub fn shape_style(fill: (f32, f32, f32), stroke: (f32, f32, f32)) -> Vec<u8> {
    let mut props = field_bytes(1, &field_bytes(1, &color(fill.0, fill.1, fill.2)));
    let mut st = field_bytes(1, &color(stroke.0, stroke.1, stroke.2));
    st.extend(field_f32(2, 3.0));
    st.extend(field_bytes(6, &field_varint(1, 1)));
    props.extend(field_bytes(2, &st));
    field_bytes(1, &[field_bytes(1, &[]), field_bytes(11, &props)].concat())
}

/// A slide style (KN.SlideStyleArchive) with a background colour.
pub fn slide_style(rgb: (f32, f32, f32)) -> Vec<u8> {
    let props = field_bytes(1, &field_bytes(1, &color(rgb.0, rgb.1, rgb.2)));
    let mut s = field_bytes(1, &[]);
    s.extend(field_bytes(11, &props));
    s
}

pub fn data_info(id: u64, preferred: &str, file: &str) -> Vec<u8> {
    let mut d = field_varint(1, id);
    d.extend(field_bytes(3, preferred.as_bytes()));
    d.extend(field_bytes(4, file.as_bytes()));
    field_bytes(4, &d)
}

pub fn write_zip(path: &Path, files: &[(String, Vec<u8>)]) {
    let f = std::fs::File::create(path).unwrap();
    let mut z = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in files {
        z.start_file(name.as_str(), opts).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap();
}

pub fn iwa(archives: &[(u64, Vec<(u32, Vec<u8>)>)]) -> Vec<u8> {
    snappy::iwa_file(&stream(archives))
}

const U1: &str = "8E31FC27-7081-45DE-A0B7-C5981D569560";
const U2: &str = "0B1E053E-68EE-4DCD-90DC-C8444E12BFD3";

pub fn png_bytes() -> Vec<u8> {
    super::images::encode_png(2, 2, png::ColorType::Rgb, &[255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9]).unwrap()
}

/// A two-slide deck: slide 1 has a labelled hotspot linking to slide 2 and a picture; slide 2 has a
/// group whose shape links back to the first slide.
pub fn keynote_deck(dir: &Path) -> PathBuf {
    let slide_node = |slide: u64, thumb: u64| {
        let mut n = reference(2, slide);
        n.extend(field_bytes(16, &field_varint(1, thumb)));
        n
    };
    let mut show = field_bytes(3, &[reference(2, 20), reference(2, 21)].concat());
    show.extend(field_bytes(4, &point(1024.0, 768.0)));

    let mut slide1 = reference(1, 50);
    slide1.extend(reference(7, 40));
    slide1.extend(reference(7, 41));
    slide1.extend(field_bytes(10, b"First"));
    let mut slide2 = reference(1, 51);
    slide2.extend(reference(7, 42));

    // Accessibility text lives in the drawable (field 8).
    let mut d = drawable(10.0, 10.0, 300.0, 200.0, None);
    d.extend(field_bytes(8, b"A picture"));
    let mut image = field_bytes(1, &d);
    image.extend(field_bytes(11, &field_varint(1, 903)));
    image.extend(field_bytes(9, &point(2.0, 2.0)));

    let mut group = field_bytes(1, &drawable(300.0, 300.0, 120.0, 80.0, None));
    group.extend(reference(2, 43));

    let document = iwa(&[
        (10, vec![(ty::KN_SHOW, show)]),
        (20, vec![(ty::KN_SLIDE_NODE, slide_node(30, 901))]),
        (21, vec![(ty::KN_SLIDE_NODE, slide_node(31, 902))]),
        (30, vec![(ty::KN_SLIDE, slide1)]),
        (31, vec![(ty::KN_SLIDE, slide2)]),
        (40, vec![(ty::TSWP_SHAPE_INFO, shape_info(100.0, 50.0, 200.0, 40.0, Some(&format!("?slideid={U2}")), Some(60), Some(52)))]),
        (41, vec![(ty::TSD_IMAGE, image)]),
        (42, vec![(ty::TSD_GROUP, group)]),
        (43, vec![(ty::TSWP_SHAPE_INFO, shape_info(5.0, 6.0, 90.0, 30.0, Some("?slide=first"), Some(61), None))]),
        (50, vec![(ty::KN_SLIDE_STYLE, slide_style((1.0, 1.0, 1.0)))]),
        (51, vec![(ty::KN_SLIDE_STYLE, slide_style((0.0, 0.0, 1.0)))]),
        (52, vec![(ty::TSWP_SHAPE_STYLE, shape_style((1.0, 0.0, 0.0), (0.0, 0.0, 0.0)))]),
        (60, vec![(ty::TSWP_STORAGE, storage("Hotspot & label"))]),
        (61, vec![(ty::TSWP_STORAGE, storage("Back"))]),
    ]);
    let metadata = iwa(&[(2, vec![(ty::PACKAGE_METADATA, [data_info(901, &format!("st-{U1}.jpg"), &format!("st-{U1}-901.jpg")), data_info(902, &format!("st-{U2}.jpg"), &format!("st-{U2}-902.jpg")), data_info(903, "img.png", "img-903.png")].concat())])]);
    let path = dir.join("deck.key");
    write_zip(
        &path,
        &[
            ("Index/Document.iwa".into(), document),
            ("Index/Metadata.iwa".into(), metadata),
            ("Data/img-903.png".into(), png_bytes()),
            ("Data/st-8E31FC27-7081-45DE-A0B7-C5981D569560-901.jpg".into(), vec![0xff, 0xd8]),
            ("Data/st-0B1E053E-68EE-4DCD-90DC-C8444E12BFD3-902.jpg".into(), vec![0xff, 0xd8]),
        ],
    );
    path
}

fn project(dest: &Path) -> Project {
    Project::open(dest).unwrap()
}

#[test]
fn keynote_slides_become_pages_with_go_to_page_links() {
    let tmp = tempfile::tempdir().unwrap();
    let src = keynote_deck(tmp.path());
    let dest = tmp.path().join("out.colophon");
    let report = import_keynote(&src, &dest).unwrap();
    assert_eq!((report.pages, report.page_size), (2, (1024.0, 768.0)));
    assert_eq!(report.assets, 1);

    let p = project(&dest);
    let b = &p.book;
    assert_eq!(b.pages.len(), 2);
    assert_eq!(b.page_size.w, 1024.0);
    assert_eq!(b.pages[0].title, "First");
    assert_eq!(b.pages[1].title, "Slide 2");
    assert_eq!(b.pages[0].background, Some(Color::rgb(255, 255, 255)));
    assert_eq!(b.pages[1].background, Some(Color::rgb(0, 0, 255)));

    // Slide 1: the hotspot text box with its fill, border and link; then the picture.
    let o = &b.pages[0].objects;
    assert_eq!(o.len(), 2);
    let text = &o[0];
    assert_eq!(text.frame, geom::Rect::new(100.0, 50.0, 200.0, 40.0));
    match &text.kind {
        Kind::Text(t) => assert!(t.html.contains("Hotspot &amp; label"), "{}", t.html),
        other => panic!("{other:?}"),
    }
    assert_eq!(text.appearance.fill, Some(Color::rgb(255, 0, 0)));
    assert_eq!(text.appearance.border.as_ref().map(|b| b.width), Some(3.0));
    assert_eq!(text.bindings, vec![Binding { on: Trigger::Tap, actions: vec![Action::GoToPage { page: "p2".into() }] }]);
    match &o[1].kind {
        Kind::Image(i) => {
            assert!(p.asset_path(&i.src).is_file(), "{}", i.src);
            assert_eq!(o[1].alt, "A picture");
        }
        other => panic!("{other:?}"),
    }

    // Slide 2: a group; its child links back to the first slide.
    match &b.pages[1].objects[0].kind {
        Kind::Group(g) => {
            assert_eq!(g.children.len(), 1);
            assert_eq!(g.children[0].frame.x, 5.0);
            assert_eq!(g.children[0].bindings[0].actions, vec![Action::GoToPage { page: "p1".into() }]);
        }
        other => panic!("{other:?}"),
    }
    // The imported book validates.
    assert!(validate(b, Some(&p.assets_dir())).iter().all(|i| i.severity != Severity::Error));
}

#[test]
fn keynote_deck_mode_puts_slides_on_one_page_with_tags() {
    let tmp = tempfile::tempdir().unwrap();
    let src = keynote_deck(tmp.path());
    let dest = tmp.path().join("deck.colophon");
    let opts = KeynoteOptions { deck: true, key: Some("neuro".into()) };
    let report = import_keynote_with(&src, &dest, &opts).unwrap();
    assert_eq!(report.pages, 1);

    let b = project(&dest).book;
    assert_eq!(b.pages.len(), 1);
    let objs = &b.pages[0].objects;
    // Slide 1 objects: tags dk-neuro + dk-neuro-s1, visible; slide 2: s2, hidden, plus a background
    // rectangle because its colour differs from the first slide's (which is the page background).
    let s1: Vec<_> = objs.iter().filter(|o| o.tags.contains(&"dk-neuro-s1".to_string())).collect();
    let s2: Vec<_> = objs.iter().filter(|o| o.tags.contains(&"dk-neuro-s2".to_string())).collect();
    assert_eq!(s1.len(), 2);
    assert_eq!(s2.len(), 2);
    assert!(s1.iter().all(|o| !o.hidden && o.tags[0] == "dk-neuro"));
    assert!(s2.iter().all(|o| o.hidden));
    assert_eq!(b.pages[0].background, Some(Color::rgb(255, 255, 255)));
    assert!(matches!(s2[0].kind, Kind::Shape(_)));
    assert_eq!(s2[0].appearance.fill, Some(Color::rgb(0, 0, 255)));

    let tag = |t: &str| vec![Target::Tag(t.to_string())];
    assert_eq!(
        s1[0].bindings[0].actions,
        vec![Action::Hide { targets: tag("dk-neuro"), effect: Effect::default() }, Action::Show { targets: tag("dk-neuro-s2"), effect: Effect::default() }]
    );
    // The group on slide 2 links to the first slide.
    let group = s2.iter().find(|o| matches!(o.kind, Kind::Group(_))).unwrap();
    match &group.kind {
        Kind::Group(g) => assert_eq!(
            g.children[0].bindings[0].actions,
            vec![Action::Hide { targets: tag("dk-neuro"), effect: Effect::default() }, Action::Show { targets: tag("dk-neuro-s1"), effect: Effect::default() }]
        ),
        _ => unreachable!(),
    }
}

#[test]
fn the_deck_key_defaults_to_the_file_name() {
    let tmp = tempfile::tempdir().unwrap();
    let src = keynote_deck(tmp.path());
    let dest = tmp.path().join("deck2.colophon");
    import_keynote_with(&src, &dest, &KeynoteOptions { deck: true, key: None }).unwrap();
    let b = project(&dest).book;
    assert!(b.pages[0].objects[0].tags.contains(&"dk-deck".to_string()), "{:?}", b.pages[0].objects[0].tags);
}

#[test]
fn files_that_are_not_keynote_decks_give_clear_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("x.colophon");

    let missing = import_keynote(&tmp.path().join("nope.key"), &dest).unwrap_err().to_string();
    assert!(missing.contains("nope.key"), "{missing}");

    let text = tmp.path().join("text.key");
    std::fs::write(&text, b"hello").unwrap();
    assert!(import_keynote(&text, &dest).unwrap_err().to_string().contains("not a zip archive"));

    // iWork '09: a zip holding index.apxl.
    let old = tmp.path().join("old.key");
    write_zip(&old, &[("index.apxl".into(), b"<xml/>".to_vec())]);
    assert!(import_keynote(&old, &dest).unwrap_err().to_string().contains("iWork '09"));

    // A zip with no iwork content at all.
    let other = tmp.path().join("other.key");
    write_zip(&other, &[("readme.txt".into(), b"x".to_vec())]);
    assert!(import_keynote(&other, &dest).unwrap_err().to_string().contains("Index/*.iwa"));

    // A damaged archive stream is reported with the file name.
    let broken = tmp.path().join("broken.key");
    write_zip(&broken, &[("Index/Document.iwa".into(), vec![0, 9, 0, 0, 1])]);
    assert!(import_keynote(&broken, &dest).unwrap_err().to_string().contains("Document.iwa"));
    assert!(!dest.exists(), "a failed import must not leave a project behind");
}

#[test]
fn a_pages_document_is_pointed_at_the_pages_importer() {
    let tmp = tempfile::tempdir().unwrap();
    let doc = iwa(&[(1, vec![(ty::TP_DOCUMENT, vec![])])]);
    let src = tmp.path().join("doc.key");
    write_zip(&src, &[("Index/Document.iwa".into(), doc)]);
    let err = import_keynote(&src, &tmp.path().join("o.colophon")).unwrap_err().to_string();
    assert!(err.contains("colophon import pages"), "{err}");
    let _ = import_pages;
}
