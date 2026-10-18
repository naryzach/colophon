use super::*;
use std::io::Write;
use zip::write::{SimpleFileOptions, ZipWriter};

const XHTML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>Untitled</title></head>";

const CONTENT: &str = r##"<body>
<p id="p0" class="s1"><a id="page1" class="pageShape"/>First page of text with a <a href="content1.xhtml#page2">link</a>, a <a href="glossary7.xhtml" data-glossary="primary"><span class="c1">gyrus</span></a> and a <a href="http://example.org/">site</a>.</p>
<p id="p1" class="s1">Second paragraph starts here<a id="page2" class="pageShape"/> and goes on to page two.</p>
<p id="p2" class="s1">&#xA0;</p>
<object type="application/x-ibooks+shape" id="textShape-2"><svg xmlns="http://www.w3.org/2000/svg" id="textShape-2-svg" viewBox="0 0 300 40"><title></title><desc> </desc><rect class="s6" x="0" y="0" width="300" height="40" rx="6"/></svg><div class="s4" id="textShape-2-div"><a id="textShape-2-hint" class="shape"/><p id="textShape-2-p0" class="s5">Hello shape</p></div></object>
<svg xmlns="http://www.w3.org/2000/svg" id="image-1" viewBox="0 0 100 80" preserveAspectRatio="none"><title>A picture</title><desc> </desc><image class="s7" width="100" height="80" xlink:href="assets/images/pic%20one.png"/></svg>
<svg xmlns="http://www.w3.org/2000/svg" id="image-0" viewBox="0 0 10 10" preserveAspectRatio="none"><title></title><desc> </desc><image class="s7" width="10" height="10" xlink:href="assets/images/pic%20one.png"/></svg>
<object type="application/x-ibooks+anchored" data-anchor-ref="page1"><object type="application/x-ibooks+anchorednormal">
<object id="gallery-1" class="s6" type="application/x-ibooks+widget" title="Lorem ipsum" data-widget-type="gallery" data-background-enabled="yes" data-corner-radius="4.000" data-gallery-show-thumbs="no">
<object type="application/x-ibooks+shape" id="textShape-g" data-widget-object-type="title"><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect class="s3" x="0" y="0" width="10" height="10"/></svg><div class="s4"><p class="s5">My gallery</p></div></object>
<div data-widget-object-type="gallery-item"><img id="m1" data-widget-object-type="gallery-fullscreen" src="assets/images/pic%20one.png" alt="First"/><div id="c1" data-widget-object-type="caption"><p class="s5">Caption <span class="c1">one</span></p></div></div>
<div data-widget-object-type="gallery-item"><img id="m2" data-widget-object-type="gallery-fullscreen" src="assets/images/pic2.png" alt=""/><div id="c2" data-widget-object-type="caption"><p class="s5">Caption two</p></div></div>
</object></object></object>
<object type="application/x-ibooks+anchored" data-anchor-ref="page1"><object type="application/x-ibooks+anchorednormal">
<object id="review-1" class="s6" type="application/x-ibooks+widget" title="Quiz time" data-widget-type="review" data-background-enabled="yes" data-corner-radius="3.000">
<div title="" class="multichoice" data-widget-object-type="multiple-choice-question">
<div data-widget-object-type="review-title" data-geometry="affineGeometry(400,40,1,0,0,1,26,76)"><p class="s5">Which is right?</p></div>
<div data-widget-object-type="review-text" data-review-answer-weight="0.0"><p class="s5">Wrong</p></div>
<div data-widget-object-type="review-text" data-review-answer-weight="1.0"><p class="s5">Right</p></div>
</div>
<object type="application/x-ibooks+shape" id="textShape-q" data-widget-object-type="title"><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect class="s3" x="0" y="0" width="10" height="10"/></svg><div class="s4"><p class="s5">Quiz time</p></div></object>
</object></object></object>
<object type="application/x-ibooks+anchored" data-anchor-ref="page1"><object type="application/x-ibooks+anchorednormal"><a epub:type="noteref" href="#viewport-popup-1-aside"><svg xmlns="http://www.w3.org/2000/svg" id="image-2" viewBox="0 0 50 40" preserveAspectRatio="none"><title>Pop-Over Widget</title><desc> </desc><image class="s7" width="50" height="40" xlink:href="assets/images/pic2.png"/></svg></a></object></object>
<aside id="viewport-popup-1-aside" epub:type="noteref"><object id="viewport-popup-1" type="application/x-ibooks+widget" data-widget-type="viewport" title="Pop-Over" data-content-padding="12.000"><svg xmlns="http://www.w3.org/2000/svg" id="viewport-popup-1-background" viewBox="0 0 300 220"><rect class="s6" x="0" y="0" width="300" height="220"/></svg><object type="application/x-ibooks+shape" id="textShape-p" data-widget-object-type="popover"><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 276 179"><rect class="s3" x="0" y="0" width="276" height="179"/></svg><div class="s4"><p class="s5">The rationale.</p></div></object></object></aside>
<object type="application/x-ibooks+shape" id="textShape-n"><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 924 20"><rect class="s3" x="0" y="0" width="924" height="20"/></svg><div class="s4"><p class="s5"><span class="c1">7</span></p></div></object>
<table id="table-1"><caption> </caption><colgroup><col style="width:50%;"/><col style="width:50%;"/></colgroup><tr style="height:50%;"><td class="s8"><p class="s5">A1</p></td><td class="s8"><p class="s5">B1</p></td></tr></table>
</body></html>"##;

const CSS: &str = r#".s1{font-family:"Helvetica Neue";font-size:125.00%;line-height:1.40em;margin-top:0;margin-bottom:14.00pt;color:#444444;text-align:left}
.s3{fill:none;stroke:none;opacity:1.000}
.s4{padding-top:2pt;padding-left:2pt;padding-right:2pt;padding-bottom:2pt;vertical-align:middle}
.s5{font-size:100.00%;font-weight:normal;margin-top:6.00pt;margin-bottom:0;color:#222222}
.s6{fill:#EFEFEF;stroke:#202020;stroke-width:1.0pt;opacity:1.000;box-shadow:0.0pt 1.0pt 3.0pt rgba(0,0,0,0.700000)}
.s7{opacity:1.000;stroke:#606060;stroke-width:1.0pt}
.s8{background-color:#DDEEFF;padding-left:4pt;padding-top:4pt;border-top-style:solid;border-top-width:1pt;border-top-color:#000000}
.c1{font-weight:bold}
"#;

const PAGED: &str = "@namespace ibooks \"http://www.apple.com/2011/iBooks\";
@page ::nth-instance
{
	height: 748.0pt;
	width: 1024.0pt;
	::slot(textShape-1)
	{
		height: 500.000pt;
		left: 50.000pt;
		top: 55.000pt;
		width: 400.000pt;
		z-index: 1;
	}
	::slot(image-1)
	{
		-ibooks-box-wrap-exterior-path: directional contour both 12.0pt 0.500000 false;
		height: 80.000pt;
		left: 50.000pt;
		top: 100.000pt;
		width: 100.000pt;
		z-index: 2;
	}
	::slot(textShape-2)
	{
		height: 40.000pt;
		left: 500.000pt;
		top: 60.000pt;
		width: 300.000pt;
		z-index: 3;
	}
	::slot(gallery-1)
	{
		height: 400.000pt;
		left: 500.000pt;
		top: 120.000pt;
		width: 440.000pt;
		z-index: 4;
	}
	::slot(review-1)
	{
		height: 300.000pt;
		left: 20.000pt;
		top: 300.000pt;
		width: 400.000pt;
		z-index: 5;
	}
	::slot(image-2)
	{
		height: 40.000pt;
		left: 300.000pt;
		top: 650.000pt;
		width: 50.000pt;
		z-index: 6;
	}
	::slot(viewport-popup-1)
	{
		height: 220.000pt;
		left: 1664.000pt;
		top: 371.000pt;
		width: 300.000pt;
		z-index: 7;
	}
	::slot(textShape-n)
	{
		height: 20.000pt;
		left: 50.000pt;
		top: 700.000pt;
		width: 924.000pt;
		z-index: 8;
	}
	::slot(image-0)
	{
		height: 10.000pt;
		left: -3588.000pt;
		top: 0.000pt;
		width: 10.000pt;
		z-index: 9;
	}
	-ibooks-positioned-slots: image-1, textShape-2, gallery-1, review-1, image-2, viewport-popup-1, textShape-n, image-0, body(textShape-1);
}
@page ::nth-instance
{
	height: 748.0pt;
	width: 1024.0pt;
	::slot(textShape-4)
	{
		-ibooks-column-count: 2;
		-ibooks-column-gap:  5.00%;
		height: 500.000pt;
		left: 50.000pt;
		top: 55.000pt;
		width: 900.000pt;
		z-index: 1;
	}
	::slot(table-1)
	{
		height: 100.000pt;
		left: 50.000pt;
		top: 600.000pt;
		width: 300.000pt;
		z-index: 2;
	}
	-ibooks-positioned-slots: table-1, body(textShape-4);
}
";

/// A one-chapter .ibooks with every kind of thing the importer converts.
fn fixture(name: &str, entries: &[(&str, &[u8])]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let file = fs::File::create(dir.path().join(name)).unwrap();
    let mut z = ZipWriter::new(file);
    let o = SimpleFileOptions::default();
    for (n, data) in entries {
        z.start_file(*n, o).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap();
    dir
}

fn book_entries() -> Vec<(String, Vec<u8>)> {
    let opf = r#"<?xml version="1.0"?><package unique-identifier="uid" version="2.0" xmlns="http://www.idpf.org/2007/opf" xmlns:opf="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">X</dc:identifier><dc:title>Tiny Book</dc:title><dc:creator opf:role="aut">A. Author</dc:creator><dc:language>en</dc:language><meta name="cover" content="cover-image"/></metadata><manifest><item id="ch1" href="content1.xhtml" media-type="application/xhtml+xml"/><item id="g0" href="glossary.xhtml" media-type="application/xhtml+xml"/><item id="g7" href="glossary7.xhtml" media-type="application/xhtml+xml"/><item id="cover-image" href="assets/images/pic%20one.png" media-type="image/png"/></manifest><spine toc="ncx"><itemref idref="ch1"/><itemref idref="g0"/><itemref idref="g7"/></spine></package>"#;
    let ncx = r#"<?xml version="1.0"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap><navPoint id="n1" playOrder="1"><navLabel><text>Chapter One</text></navLabel><content src="content1.xhtml"/></navPoint></navMap></ncx>"#;
    let container = r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OPS/ibooks.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
    let png: &[u8] = &[0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 0];
    let content = format!("{XHTML_HEAD}{CONTENT}");
    let glossary = format!("{XHTML_HEAD}<body><dl><dt class=\"s1\"><a href=\"glossary7.xhtml\">Zeta</a></dt><dd><p class=\"s5\">Last <span class=\"c1\">term</span>.</p></dd><dt class=\"s1\"><a href=\"glossary8.xhtml\">alpha</a></dt><dd><p>First term.</p></dd></dl></body></html>");
    let term = format!("{XHTML_HEAD}<body><dl><dt>Zeta</dt><dd><p>Last term.</p></dd></dl></body></html>");
    vec![
        ("mimetype".into(), b"application/epub+zip".to_vec()),
        ("META-INF/container.xml".into(), container.as_bytes().to_vec()),
        ("OPS/ibooks.opf".into(), opf.as_bytes().to_vec()),
        ("OPS/ibooks.ncx".into(), ncx.as_bytes().to_vec()),
        ("OPS/content1.xhtml".into(), content.into_bytes()),
        ("OPS/glossary.xhtml".into(), glossary.into_bytes()),
        ("OPS/glossary7.xhtml".into(), term.into_bytes()),
        ("OPS/assets/css/glossary.css".into(), CSS.as_bytes().to_vec()),
        ("OPS/assets/css/glossary7-paginated.css".into(), b"@page ::nth-instance { height: 748pt; width: 1024pt; -ibooks-positioned-slots: x; }".to_vec()),
        ("OPS/assets/css/content1.css".into(), CSS.as_bytes().to_vec()),
        ("OPS/assets/css/content1-paginated.css".into(), PAGED.as_bytes().to_vec()),
        ("OPS/assets/images/pic one.png".into(), png.to_vec()),
        ("OPS/assets/images/pic2.png".into(), png.to_vec()),
    ]
}

fn import_fixture() -> (tempfile::TempDir, ImportReport, Project) {
    let entries = book_entries();
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
    let dir = fixture("tiny.ibooks", &refs);
    let dest = dir.path().join("out.colophon");
    let report = import(&dir.path().join("tiny.ibooks"), &dest).unwrap();
    let project = Project::open(&dest).unwrap();
    (dir, report, project)
}

fn find_kind(page: &Page, f: impl Fn(&Kind) -> bool) -> Option<&Object> {
    page.objects.iter().find(|o| f(&o.kind))
}

#[test]
fn book_pages_metadata_and_chapters() {
    let (_d, report, p) = import_fixture();
    let b = &p.book;
    assert_eq!(b.meta.title, "Tiny Book");
    assert_eq!(b.meta.authors, vec!["A. Author".to_string()]);
    assert_eq!((b.page_size.w, b.page_size.h), (1024.0, 748.0));
    // two chapter pages and one glossary page (the glossary term file is not a chapter)
    assert_eq!(b.pages.len(), 3);
    assert_eq!(report.pages, 3);
    assert_eq!(b.pages[0].chapter.as_deref(), Some("Chapter One"));
    assert_eq!(b.pages[0].title, "Chapter One (1/2)");
    assert!(b.pages[1].chapter.is_none());
    assert_eq!(b.pages[2].chapter.as_deref(), Some("Glossary"));
    assert!(b.cover.as_deref().is_some_and(|c| c.starts_with("images/")));
    // nothing the validator calls an error
    let issues = validate(&p.book, Some(&p.assets_dir()));
    assert!(issues.iter().all(|i| i.severity != Severity::Error), "{issues:?}");
}

#[test]
fn body_text_is_cut_at_page_markers_and_wrapped_around_images() {
    let (_d, _r, p) = import_fixture();
    let t1 = match &find_kind(&p.book.pages[0], |k| matches!(k, Kind::Text(t) if t.html.contains("First page"))).unwrap().kind {
        Kind::Text(t) => t.html.clone(),
        _ => unreachable!(),
    };
    assert!(t1.contains("Second paragraph starts here"), "{t1}");
    assert!(!t1.contains("goes on to page two"), "{t1}");
    // style classes are inlined; the first paragraph loses its space-before only if it had one
    assert!(t1.contains("font-size:15px") || t1.contains("font-size:16px"), "{t1}");
    // links: page link mapped to a Colophon page, web link kept
    assert!(t1.contains(&format!("href=\"{}.xhtml\"", p.book.pages[1].id)), "{t1}");
    assert!(t1.contains("href=\"http://example.org/\""), "{t1}");
    // a glossary link goes to the page that holds the term
    assert!(t1.contains(&format!("href=\"{}.xhtml\"", p.book.pages[2].id)), "{t1}");
    // the picture overlaps the text column: a float keeps the text off it
    assert!(t1.contains("data-cl=\"wrap\""), "{t1}");
    // trailing blank spacer paragraphs are dropped
    assert!(!t1.trim_end().ends_with("&#160;</p>") && !t1.trim_end().ends_with("\u{a0}</p>"), "{t1}");

    // page two: the rest of the sentence, in explicitly filled columns
    let t2 = match &find_kind(&p.book.pages[1], |k| matches!(k, Kind::Text(t) if t.html.contains("goes on"))).unwrap().kind {
        Kind::Text(t) => t.html.clone(),
        _ => unreachable!(),
    };
    assert!(t2.contains("column-count:2"), "{t2}");
    assert!(t2.contains("column-fill:auto"), "{t2}");
    assert!(t2.contains("and goes on to page two."), "{t2}");
}

#[test]
fn shapes_images_tables_and_page_numbers() {
    let (_d, report, p) = import_fixture();
    let page = &p.book.pages[0];
    let shape = page.objects.iter().find(|o| o.name == "Hello shape").unwrap();
    assert_eq!(shape.frame, Rect::new(500.0, 60.0, 300.0, 40.0));
    assert_eq!(shape.appearance.fill, Some(Color::rgb(0xef, 0xef, 0xef)));
    assert_eq!(shape.appearance.radius, 6.0);
    assert_eq!(shape.appearance.border.as_ref().map(|b| b.width), Some(1.0));
    assert!(shape.appearance.shadow.is_some());

    let img = find_kind(page, |k| matches!(k, Kind::Image(_))).unwrap();
    assert_eq!(img.frame, Rect::new(50.0, 100.0, 100.0, 80.0));
    assert_eq!(img.alt, "A picture");
    match &img.kind {
        Kind::Image(i) => {
            assert_eq!(i.fit, Fit::Fill);
            assert_eq!(i.src, "images/pic-one.png");
        }
        _ => unreachable!(),
    }
    // the thin default stroke is not drawn around pictures; the picture parked off-page is gone
    assert!(img.appearance.border.is_none());
    assert_eq!(page.objects.iter().filter(|o| matches!(o.kind, Kind::Image(_))).count(), 2); // image-1 and the pop-over trigger

    let number = page.objects.iter().find(|o| o.name == "Page number").unwrap();
    match &number.kind {
        Kind::Text(t) => assert!(t.html.contains("<span data-field=\"page\">#</span>") && !t.selectable, "{}", t.html),
        _ => unreachable!(),
    }

    let table = &p.book.pages[1].objects.iter().find(|o| o.name == "Table").unwrap();
    match &table.kind {
        Kind::Text(t) => {
            assert!(t.html.starts_with("<table"), "{}", t.html);
            assert!(t.html.contains("<col style=\"width:50%\"/>"), "{}", t.html);
            assert!(t.html.contains("background-color:#ddeeff"), "{}", t.html);
            assert!(t.html.contains("border-top:1px solid #000000"), "{}", t.html);
            assert!(t.html.contains("A1") && t.html.contains("B1"));
        }
        _ => unreachable!(),
    }
    assert_eq!(report.converted.get("table"), Some(&1));
    assert_eq!(report.converted.get("image"), Some(&2));
}

#[test]
fn gallery_quiz_and_popover() {
    let (_d, report, p) = import_fixture();
    let page = &p.book.pages[0];

    let g = find_kind(page, |k| matches!(k, Kind::Gallery(_))).unwrap();
    match &g.kind {
        Kind::Gallery(g) => {
            assert_eq!(g.title, "My gallery");
            assert_eq!(g.items.len(), 2);
            assert_eq!(g.items[0].alt, "First");
            assert!(g.items[0].caption.contains("Caption") && g.items[0].caption.contains("<span style=\"font-weight:bold;\">one</span>"), "{}", g.items[0].caption);
            assert!(!g.thumbnails);
        }
        _ => unreachable!(),
    }
    assert_eq!(g.frame, Rect::new(500.0, 120.0, 440.0, 400.0));
    assert_eq!(g.appearance.radius, 4.0);

    let q = find_kind(page, |k| matches!(k, Kind::Quiz(_))).unwrap();
    match &q.kind {
        Kind::Quiz(q) => {
            assert_eq!(q.title, "Quiz time");
            assert_eq!(q.questions.len(), 1);
            let a = &q.questions[0].answers;
            assert_eq!((a[0].correct, a[1].correct), (false, true));
            assert!(q.questions[0].text.contains("Which is right?"));
        }
        _ => unreachable!(),
    }

    // The trigger shows the card; the card starts hidden, sits beside the trigger (not off-page) and closes on tap.
    let card = page.objects.iter().find(|o| o.name == "Pop-over").unwrap();
    assert!(card.hidden);
    assert!(card.frame.x >= 0.0 && card.frame.right() <= 1024.0 && card.frame.y >= 0.0, "{:?}", card.frame);
    assert!(card.frame.bottom() <= 650.0, "above the trigger at y=650: {:?}", card.frame);
    assert!(matches!(&card.bindings[0].actions[0], Action::Hide { targets, .. } if targets == &vec![Target::This]));
    match &card.kind {
        Kind::Group(g) => assert!(g.children.iter().any(|c| matches!(&c.kind, Kind::Text(t) if t.html.contains("The rationale.")))),
        _ => panic!("card is a group"),
    }
    let trigger = page.objects.iter().find(|o| o.bindings.iter().any(|b| matches!(&b.actions[..], [Action::Show { targets, .. }] if targets == &vec![Target::Object(card.id.clone())]))).unwrap();
    assert_eq!(trigger.frame, Rect::new(300.0, 650.0, 50.0, 40.0));
    assert_eq!(report.converted.get("pop-over -> hidden card"), Some(&1));
    assert_eq!(report.converted.get("pop-over trigger"), Some(&1));
    assert_eq!(report.converted.get("gallery"), Some(&1));
    assert_eq!(report.converted.get("review (multiple choice) -> quiz"), Some(&1));
}

#[test]
fn glossary_becomes_sorted_pages() {
    let (_d, report, p) = import_fixture();
    let page = &p.book.pages[2];
    let body = page.objects.iter().find(|o| o.name == "Glossary entries").unwrap();
    match &body.kind {
        Kind::Text(t) => {
            let alpha = t.html.find("alpha").unwrap();
            let zeta = t.html.find("Zeta").unwrap();
            assert!(alpha < zeta, "sorted without regard to case: {}", t.html);
            assert!(t.html.contains("First term.") && t.html.contains("Last <span style=\"font-weight:bold;\">term</span>."), "{}", t.html);
            assert!(t.scrollable && t.columns == 2);
        }
        _ => unreachable!(),
    }
    assert!(page.objects.iter().any(|o| o.name == "Title"));
    assert_eq!(report.converted.get("glossary terms -> pages"), Some(&2));
}

#[test]
fn authoring_bundles_are_imported_with_warning() {
    let dir = fixture("book.iba", &[("index.xml", b"<sl:document/>"), (".iWTrash/1", b"x")]);
    let report = import(&dir.path().join("book.iba"), &dir.path().join("out.colophon")).unwrap();
    assert!(report.warnings.iter().any(|w| w.contains(".iba")), "{:?}", report.warnings);
    // and a zip that is neither is rejected clearly
    let dir = fixture("other.ibooks", &[("hello.txt", b"hi")]);
    let err = import(&dir.path().join("other.ibooks"), &dir.path().join("out.colophon")).unwrap_err().to_string();
    assert!(err.contains("container.xml"), "{err}");
}

#[test]
fn small_helpers() {
    assert_eq!(geometry("affineGeometry(447,63,1,0,0,1,26,76)"), Some((447.0, 63.0, 26.0, 76.0)));
    assert_eq!(geometry("nonsense"), None);
    let pts = path_points("M 10 29 L 58 29 L 58 77 L 10 77 Z");
    assert_eq!(bbox(&pts), Some(Rect::new(10.0, 29.0, 48.0, 48.0)));
    assert!(is_rect_path("M 2085 0 L 0 0 L 0 120 L 2085 120 Z"));
    assert!(!is_rect_path("M 0 0 C 0 73 0 146 0 219"));
    let s = parse_shadow("0.0pt 1.0pt 3.0pt rgba(0,0,0,0.700000)").unwrap();
    assert_eq!((s.dx, s.dy, s.blur, s.color.a), (0.0, 1.0, 3.0, 179));
    let (paints, clips) = read_svg_defs(r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="G"><stop offset="0" stop-color="#000000"/><stop offset="1" stop-color="#ffffff"/></linearGradient><clipPath id="C"><path d="M 5 0 L 0 0 L 0 7 L 5 7 Z"/></clipPath></defs></svg>"##);
    assert_eq!(paints["G"], Color::rgba(127, 127, 127, 255));
    assert_eq!(clips["C"], Rect::new(0.0, 0.0, 5.0, 7.0));
}
