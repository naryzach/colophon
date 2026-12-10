//! Tests for the PDF importer, on small PDFs written by the tests themselves.

use super::*;
use colophon_core::assets::image_size;
use colophon_core::geom::Color;
use std::path::Path;

/// A minimal PDF writer: objects numbered from 1, an xref table, no compression.
struct Doc {
    objs: Vec<Vec<u8>>,
}

impl Doc {
    fn new() -> Doc {
        Doc { objs: vec![] }
    }

    /// Reserves an object number to be filled in later.
    fn reserve(&mut self) -> usize {
        self.objs.push(vec![]);
        self.objs.len()
    }

    fn set(&mut self, n: usize, body: impl AsRef<[u8]>) {
        self.objs[n - 1] = body.as_ref().to_vec();
    }

    fn add(&mut self, body: impl AsRef<[u8]>) -> usize {
        let n = self.reserve();
        self.set(n, body);
        n
    }

    fn stream(&mut self, extra: &str, data: &[u8]) -> usize {
        let mut b = format!("<< /Length {} {extra} >>\nstream\n", data.len()).into_bytes();
        b.extend_from_slice(data);
        b.extend_from_slice(b"\nendstream");
        self.add(b)
    }

    fn finish(self, root: usize, info: Option<usize>) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = vec![];
        for (i, o) in self.objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", self.objs.len() + 1).as_bytes());
        for off in offsets {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        let info = info.map(|i| format!(" /Info {i} 0 R")).unwrap_or_default();
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root {root} 0 R{info} >>\nstartxref\n{xref}\n%%EOF\n", self.objs.len() + 1).as_bytes());
        out
    }
}

fn write(dir: &Path, name: &str, data: &[u8]) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, data).unwrap();
    p
}

/// Two pages: US Letter with text, shapes and links, then A4 with an image. Outline and info included.
fn sample() -> Vec<u8> {
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages = d.reserve();
    let p1 = d.reserve();
    let p2 = d.reserve();
    let f1 = d.add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>");
    let f2 = d.add("<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>");
    let c1 = d.stream(
        "",
        b"BT /F1 24 Tf 72 700 Td (Chapter One) Tj ET\n\
          BT /F2 12 Tf 72 660 Td 14 TL (This is the first line of a paragraph that) Tj T* (continues on a second line.) Tj ET\n\
          0.9 0.1 0.1 rg 72 500 100 40 re f\n\
          0 0 1 RG 2 w 200 500 100 40 re S\n\
          1 w 0 G 72 480 m 300 480 l S\n",
    );
    let a1 = d.add("<< /Type /Annot /Subtype /Link /Rect [72 695 170 722] /Border [0 0 0] /A << /S /URI /URI (https://example.com/) >> >>");
    let a2 = d.add(format!("<< /Type /Annot /Subtype /Link /Rect [72 650 300 674] /Border [0 0 0] /Dest [{p2} 0 R /XYZ 0 842 0] >>"));
    let a3 = d.add("<< /Type /Annot /Subtype /Link /Rect [400 100 500 130] /Border [0 0 0] /A << /S /GoTo /D (chap2) >> >>");
    let a4 = d.add("<< /Type /Annot /Subtype /Link /Rect [400 300 500 330] /Border [0 0 0] /A << /S /GoToR /F (other.pdf) /D [0 /Fit] >> >>");
    d.set(p1, format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 612 792] /Contents {c1} 0 R /Resources << /Font << /F1 {f1} 0 R /F2 {f2} 0 R >> >> /Annots [{a1} 0 R {a2} 0 R {a3} 0 R {a4} 0 R] >>"));
    let mut rgb = vec![];
    for i in 0..16u8 {
        rgb.extend_from_slice(&[i * 16, 255 - i * 16, 128]);
    }
    let im = d.stream("/Type /XObject /Subtype /Image /Width 4 /Height 4 /ColorSpace /DeviceRGB /BitsPerComponent 8", &rgb);
    let c2 = d.stream("", b"BT /F2 18 Tf 72 700 Td (Second page) Tj ET\nq 100 0 0 100 72 500 cm /Im1 Do Q\n");
    d.set(p2, format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 595 842] /Contents {c2} 0 R /Resources << /Font << /F2 {f2} 0 R >> /XObject << /Im1 {im} 0 R >> >> >>"));
    d.set(pages, format!("<< /Type /Pages /Kids [{p1} 0 R {p2} 0 R] /Count 2 >>"));
    let o1 = d.reserve();
    let o2 = d.reserve();
    let outlines = d.add(format!("<< /Type /Outlines /First {o1} 0 R /Last {o2} 0 R /Count 2 >>"));
    d.set(o1, format!("<< /Title (Intro) /Parent {outlines} 0 R /Next {o2} 0 R /Dest [{p1} 0 R /Fit] >>"));
    d.set(o2, format!("<< /Title <FEFF00430068006100700032002000E9> /Parent {outlines} 0 R /Prev {o1} 0 R /Dest [{p2} 0 R /Fit] >>"));
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages} 0 R /Outlines {outlines} 0 R /Lang (en-US) /Names << /Dests << /Names [(chap2) [{p2} 0 R /Fit]] >> >> >>"));
    let info = d.add("<< /Title (Sample Doc) /Author (Ada; Grace) /Subject (A test) >>");
    d.finish(catalog, Some(info))
}

fn fast() -> PdfOptions {
    PdfOptions { scale: 1.0, threads: 1, ..Default::default() }
}

fn texts(objs: &[Object]) -> Vec<String> {
    let mut out = vec![];
    walk_all(objs, &mut |o| {
        if let Kind::Text(t) = &o.kind {
            out.push(t.html.clone());
        }
    });
    out
}

fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            c if !tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<")
}

fn link_actions(objs: &[Object]) -> Vec<(Rect, Action, String)> {
    objs.iter().filter(|o| !o.bindings.is_empty()).map(|o| (o.frame, o.bindings[0].actions[0].clone(), o.alt.clone())).collect()
}

use colophon_core::geom::Rect;

#[test]
fn image_mode_makes_a_picture_a_text_layer_links_and_chapters() {
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "sample.pdf", &sample());
    let dest = dir.path().join("book.colophon");
    let report = import_with(&src, &dest, &PdfOptions { scale: 2.0, threads: 1, ..Default::default() }).unwrap();

    assert_eq!(report.pages, 2);
    assert_eq!(report.title, "Sample Doc");
    assert_eq!(report.page_size, (816.0, 1056.0));
    assert_eq!(report.assets, 2);
    assert!(report.warnings.iter().any(|w| w.contains("1 of 2 pages are not 612x792")), "{:?}", report.warnings);

    let p = Project::open(&dest).unwrap();
    let b = &p.book;
    assert_eq!(b.page_size, Size { w: 816.0, h: 1056.0 });
    assert_eq!(b.meta.title, "Sample Doc");
    assert_eq!(b.meta.authors, vec!["Ada", "Grace"]);
    assert_eq!(b.meta.description, "A test");
    assert_eq!(b.meta.language, "en-US");

    // Chapters and titles from the outline (the second title is UTF-16 with an e-acute).
    assert_eq!(b.pages[0].chapter.as_deref(), Some("Intro"));
    assert_eq!(b.pages[1].chapter.as_deref(), Some("Chap2 é"));
    assert_eq!(b.pages[1].title, "Chap2 é");

    // The picture: first, locked, twice the page size, filling the page.
    let page = &b.pages[0];
    let Kind::Image(img) = &page.objects[0].kind else { panic!("{:?}", page.objects[0]) };
    assert!(page.objects[0].locked && page.objects[0].decorative);
    assert_eq!(page.objects[0].frame, Rect::new(0.0, 0.0, 816.0, 1056.0));
    assert!(img.src.starts_with("images/page-0001."), "{}", img.src);
    assert_eq!(image_size(&p.asset_path(&img.src)), Some((1632, 2112)));
    assert_eq!(b.cover.as_deref(), Some(img.src.as_str()));

    // The text layer: one locked group with transparent, selectable lines.
    let Kind::Group(g) = &page.objects[1].kind else { panic!("{:?}", page.objects[1]) };
    assert!(page.objects[1].locked);
    let lines: Vec<String> = g.children.iter().map(|c| plain(&texts(std::slice::from_ref(c))[0])).collect();
    assert_eq!(lines, vec!["Chapter One", "This is the first line of a paragraph that", "continues on a second line."]);
    for c in &g.children {
        let Kind::Text(t) = &c.kind else { panic!() };
        assert_eq!(t.color, Some(Color::rgba(0, 0, 0, 0)));
        assert!(t.selectable);
    }
    let Kind::Text(first) = &g.children[0].kind else { panic!() };
    assert!((first.font_size.unwrap() - 32.0).abs() < 0.01, "{:?}", first.font_size);

    // Links: web, internal by destination, internal by name; the file link is reported, not converted.
    let links = link_actions(&page.objects[2..]);
    assert_eq!(links.len(), 3, "{links:?}");
    let url = links.iter().find(|(_, a, _)| matches!(a, Action::OpenUrl { .. })).unwrap();
    assert_eq!(url.1, Action::OpenUrl { url: "https://example.com/".into() });
    assert!((url.0.x - 96.0).abs() < 0.01 && (url.0.y - 93.33).abs() < 0.02 && (url.0.w - 130.67).abs() < 0.02 && (url.0.h - 36.0).abs() < 0.01, "{:?}", url.0);
    assert!(url.2.contains("Chapter"), "alt text comes from the words under the link: {:?}", url.2);
    let goto: Vec<_> = links.iter().filter(|(_, a, _)| *a == Action::GoToPage { page: "p2".into() }).collect();
    assert_eq!(goto.len(), 2, "{links:?}");
    assert_eq!(report.unsupported.get("link to another PDF file"), Some(&1));

    // Page two is A4: scaled to fit the Letter-sized book and centered.
    let second = &b.pages[1];
    let pic = &second.objects[0];
    assert!(pic.frame.x > 30.0 && pic.frame.x < 40.0 && pic.frame.y == 0.0, "{:?}", pic.frame);
    assert!((pic.frame.h - 1056.0).abs() < 0.5);
    // No text-less warning, and the validator is content.
    assert!(!report.warnings.iter().any(|w| w.contains("no text was found")));
    let issues = validate(&p.book, Some(&p.assets_dir()));
    assert!(issues.iter().all(|i| i.severity != Severity::Error), "{issues:?}");
}

#[test]
fn text_mode_rebuilds_paragraphs_shapes_and_images() {
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "sample.pdf", &sample());
    let dest = dir.path().join("book.colophon");
    let report = import_with(&src, &dest, &PdfOptions { mode: PdfMode::Text, ..fast() }).unwrap();
    assert!(report.unsupported.is_empty() || report.unsupported.keys().all(|k| k.contains("link")), "{:?}", report.unsupported);

    let p = Project::open(&dest).unwrap();
    let page = &p.book.pages[0];
    let all = texts(&page.objects);
    assert_eq!(all.len(), 2, "{all:?}");
    // The heading is its own box, bold, 24 pt = 32 px.
    let heading = page.objects.iter().find(|o| matches!(&o.kind, Kind::Text(t) if plain(&t.html) == "Chapter One")).expect("heading");
    let Kind::Text(h) = &heading.kind else { panic!() };
    assert!(h.html.contains("<b>Chapter One</b>"), "{}", h.html);
    assert!((h.font_size.unwrap() - 32.0).abs() < 0.01);
    assert_eq!(h.color, Some(Color::BLACK));
    assert!(h.font_family.as_deref().unwrap().contains("sans-serif"), "{:?}", h.font_family);
    // The two wrapped lines are one paragraph.
    let body = all.iter().find(|t| plain(t).starts_with("This is")).unwrap();
    assert_eq!(plain(body), "This is the first line of a paragraph that continues on a second line.");
    assert_eq!(body.matches("<p ").count(), 1, "{body}");
    let body_obj = page.objects.iter().find(|o| matches!(&o.kind, Kind::Text(t) if plain(&t.html).starts_with("This is"))).unwrap();
    let Kind::Text(bt) = &body_obj.kind else { panic!() };
    assert!(bt.font_family.as_deref().unwrap().contains("serif"), "{:?}", bt.font_family);
    assert!((bt.font_size.unwrap() - 16.0).abs() < 0.01);
    // 14 pt line pitch at 12 pt type.
    assert!((bt.line_height.unwrap() - 14.0 / 12.0).abs() < 0.02, "{:?}", bt.line_height);
    assert!((body_obj.frame.x - 96.0).abs() < 0.01);

    // Shapes: the red fill, the blue outline, the rule.
    let shapes: Vec<&Object> = page.objects.iter().filter(|o| matches!(o.kind, Kind::Shape(_)) && o.bindings.is_empty()).collect();
    assert_eq!(shapes.len(), 3, "{shapes:?}");
    let red = shapes.iter().find(|o| o.appearance.fill.is_some_and(|c| c.r > 200)).expect("red rectangle");
    assert_eq!(red.appearance.fill, Some(Color::rgb(230, 26, 26)));
    assert!((red.frame.x - 96.0).abs() < 0.01 && (red.frame.y - 336.0).abs() < 0.02 && (red.frame.w - 133.33).abs() < 0.02 && (red.frame.h - 53.33).abs() < 0.02, "{:?}", red.frame);
    let blue = shapes.iter().find(|o| o.appearance.border.is_some()).expect("blue outline");
    assert_eq!(blue.appearance.fill, None);
    let border = blue.appearance.border.as_ref().unwrap();
    assert_eq!(border.color, Color::rgb(0, 0, 255));
    assert!((border.width - 2.667).abs() < 0.01, "{}", border.width);
    let rule = shapes.iter().find(|o| o.frame.h < 3.0).expect("rule");
    assert!((rule.frame.w - 304.0).abs() < 0.05, "{:?}", rule.frame);

    // Links still work.
    assert_eq!(link_actions(&page.objects).len(), 3);

    // Page two has the picture, scaled and centered.
    let second = &p.book.pages[1];
    let imgs: Vec<&Object> = second.objects.iter().filter(|o| matches!(o.kind, Kind::Image(_))).collect();
    assert_eq!(imgs.len(), 1);
    let Kind::Image(i) = &imgs[0].kind else { panic!() };
    assert!(p.asset_path(&i.src).exists());
    assert!((imgs[0].frame.w - imgs[0].frame.h).abs() < 0.01);
    assert!((imgs[0].frame.w - 100.0 * 1.2543).abs() < 0.2, "{:?}", imgs[0].frame);
    // Everything is on the book page, and the book validates.
    let issues = validate(&p.book, Some(&p.assets_dir()));
    assert!(issues.iter().all(|i| i.severity != Severity::Error), "{issues:?}");
}

#[test]
fn threads_do_not_change_the_result() {
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages = d.reserve();
    let f = d.add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    let mut kids = vec![];
    for i in 0..9 {
        let c = d.stream("", format!("BT /F 14 Tf 50 {} Td (Page number {i}) Tj ET\n0 0.5 0 rg {} 100 60 30 re f\n", 450 - i * 10, 50 + i * 20).as_bytes());
        let p = d.add(format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 400 500] /Contents {c} 0 R /Resources << /Font << /F {f} 0 R >> >> >>"));
        kids.push(format!("{p} 0 R"));
    }
    d.set(pages, format!("<< /Type /Pages /Kids [{}] /Count 9 >>", kids.join(" ")));
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let pdf = d.finish(catalog, None);
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "many.pdf", &pdf);
    let book = |threads: usize, name: &str| {
        let dest = dir.path().join(name);
        import_with(&src, &dest, &PdfOptions { mode: PdfMode::Text, threads, ..fast() }).unwrap();
        format!("{:?}", Project::open(&dest).unwrap().book.pages)
    };
    let one = book(1, "one.colophon");
    let four = book(4, "four.colophon");
    assert_eq!(one, four);
    assert!(one.contains("Page number 8"));
}

#[test]
fn vector_artwork_is_drawn_into_a_transparent_picture_and_text_stays_editable() {
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages = d.reserve();
    let f = d.add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    // A filled triangle and a diagonal leader line (no editable form), a label inside the triangle, and a caption.
    let c = d.stream("", b"0 0.6 0 rg 100 100 m 300 100 l 200 300 l h f\n1 0 0 RG 3 w 50 50 m 350 350 l S\n1 g BT /F 14 Tf 170 150 Td (inside) Tj ET\n0 g BT /F 14 Tf 100 40 Td (caption) Tj ET\n");
    let p = d.add(format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 400 400] /Contents {c} 0 R /Resources << /Font << /F {f} 0 R >> >> >>"));
    d.set(pages, format!("<< /Type /Pages /Kids [{p} 0 R] /Count 1 >>"));
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "art.pdf", &d.finish(catalog, None));
    let dest = dir.path().join("art.colophon");
    let report = import_with(&src, &dest, &PdfOptions { mode: PdfMode::Text, ..fast() }).unwrap();
    assert_eq!(report.unsupported.get("vector artwork drawn into pictures (drawing operations)"), Some(&2), "{:?}", report.unsupported);
    let p = Project::open(&dest).unwrap();
    let page = &p.book.pages[0];
    let art: Vec<&Object> = page.objects.iter().filter(|o| matches!(&o.kind, Kind::Image(_))).collect();
    // The triangle and the line cross, so they share one picture.
    assert_eq!(art.len(), 1, "{:?}", page.objects);
    // The union of both bounding boxes: the line runs from (50,50) to (350,350) pt.
    assert!((art[0].frame.w - 400.0).abs() < 8.0 && (art[0].frame.h - 400.0).abs() < 8.0, "{:?}", art[0].frame);
    let Kind::Image(i) = &art[0].kind else { panic!() };
    let file = p.asset_path(&i.src);
    assert!(file.exists());
    assert!(i.src.ends_with(".png"));
    // Transparent where nothing was drawn: the corner pixel is fully transparent, the triangle's center is green.
    let img = image::open(&file).unwrap().to_rgba8();
    assert_eq!(img.get_pixel(1, 1)[3], 0);
    let center = img.get_pixel(img.width() / 2, img.height() * 6 / 10);
    assert!(center[3] == 255 && center[1] > 100 && center[0] < 50, "{center:?}");
    // Text, including the label inside the artwork, is still editable text.
    let mut all: Vec<String> = texts(&page.objects).iter().map(|t| plain(t)).collect();
    all.sort();
    assert_eq!(all, vec!["caption", "inside"]);
}

#[test]
fn rounded_rectangles_and_ellipses_become_shapes() {
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages = d.reserve();
    // A 100 x 60 pt box with 10 pt corners (kappa = 0.5523), and a circle of radius 20 pt at (250, 130).
    let rr = "0.9 g 60 50 m 140 50 l 145.523 50 150 54.477 150 60 c 150 100 l 150 105.523 145.523 110 140 110 c 60 110 l 54.477 110 50 105.523 50 100 c 50 60 l 50 54.477 54.477 50 60 50 c f\n";
    let circle = "0 0 1 rg 270 130 m 270 141.046 261.046 150 250 150 c 238.954 150 230 141.046 230 130 c 230 118.954 238.954 110 250 110 c 261.046 110 270 118.954 270 130 c f\n";
    let c = d.stream("", format!("{rr}{circle}").as_bytes());
    let p = d.add(format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 300 200] /Contents {c} 0 R /Resources << >> >>"));
    d.set(pages, format!("<< /Type /Pages /Kids [{p} 0 R] /Count 1 >>"));
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "shapes.pdf", &d.finish(catalog, None));
    let dest = dir.path().join("s.colophon");
    let report = import_with(&src, &dest, &PdfOptions { mode: PdfMode::Text, ..fast() }).unwrap();
    assert!(report.unsupported.is_empty(), "{:?}", report.unsupported);
    let book = Project::open(&dest).unwrap().book;
    let objs = &book.pages[0].objects;
    assert_eq!(objs.len(), 2, "{objs:?}");
    let rounded = objs.iter().find(|o| o.appearance.radius > 0.0).expect("rounded rectangle");
    assert!((rounded.appearance.radius - 13.33).abs() < 0.3, "{}", rounded.appearance.radius);
    assert!((rounded.frame.w - 133.33).abs() < 0.1 && (rounded.frame.h - 80.0).abs() < 0.1, "{:?}", rounded.frame);
    assert_eq!(rounded.appearance.fill, Some(Color::rgb(230, 230, 230)));
    let ellipse = objs.iter().find(|o| matches!(&o.kind, Kind::Shape(s) if s.geometry == ShapeGeometry::Ellipse)).expect("circle");
    assert!((ellipse.frame.w - 53.33).abs() < 0.2 && (ellipse.frame.h - 53.33).abs() < 0.2, "{:?}", ellipse.frame);
    assert_eq!(ellipse.appearance.fill, Some(Color::rgb(0, 0, 255)));
}

#[test]
fn invisible_text_is_kept_as_transparent_text() {
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages = d.reserve();
    let f = d.add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    let c = d.stream("", b"BT /F 12 Tf 3 Tr 72 700 Td (scanned words) Tj ET\n");
    let p = d.add(format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 612 792] /Contents {c} 0 R /Resources << /Font << /F {f} 0 R >> >> >>"));
    d.set(pages, format!("<< /Type /Pages /Kids [{p} 0 R] /Count 1 >>"));
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "ocr.pdf", &d.finish(catalog, None));
    for mode in [PdfMode::Image, PdfMode::Text] {
        let dest = dir.path().join(format!("{mode:?}.colophon"));
        import_with(&src, &dest, &PdfOptions { mode, ..fast() }).unwrap();
        let book = Project::open(&dest).unwrap().book;
        let mut found = vec![];
        walk_all(&book.pages[0].objects, &mut |o| {
            if let Kind::Text(t) = &o.kind {
                found.push((plain(&t.html), t.color));
            }
        });
        assert_eq!(found, vec![("scanned words".to_string(), Some(Color::rgba(0, 0, 0, 0)))], "{mode:?}");
    }
}

#[test]
fn a_pdf_without_text_says_so() {
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages = d.reserve();
    let c = d.stream("", b"0.5 g 10 10 100 100 re f\n");
    let p = d.add(format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 200 200] /Contents {c} 0 R /Resources << >> >>"));
    d.set(pages, format!("<< /Type /Pages /Kids [{p} 0 R] /Count 1 >>"));
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "blank.pdf", &d.finish(catalog, None));
    let dest = dir.path().join("b.colophon");
    let report = import_with(&src, &dest, &fast()).unwrap();
    assert!(report.warnings.iter().any(|w| w.contains("no text was found")), "{:?}", report.warnings);
    let page = &Project::open(&dest).unwrap().book.pages[0];
    // Nothing for a screen reader to read, so the picture gets alt text.
    assert_eq!(page.objects.len(), 1);
    assert!(page.objects[0].alt.contains("Page 1"), "{:?}", page.objects[0]);
    assert!(!page.objects[0].decorative);
}

#[test]
fn rotated_and_oversized_pages() {
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages = d.reserve();
    let c = d.stream("", b"0.5 g 10 10 100 100 re f\n");
    let p = d.add(format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 3000 2000] /Rotate 90 /Contents {c} 0 R /Resources << >> >>"));
    d.set(pages, format!("<< /Type /Pages /Kids [{p} 0 R] /Count 1 >>"));
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "big.pdf", &d.finish(catalog, None));
    let dest = dir.path().join("big.colophon");
    let report = import_with(&src, &dest, &PdfOptions { mode: PdfMode::Text, ..fast() }).unwrap();
    // 3000 x 2000 turned on its side is 2000 x 3000: scaled so the long side is 2048.
    assert_eq!(report.page_size, (1365.0, 2048.0));
    assert!(report.warnings.iter().any(|w| w.contains("large")), "{:?}", report.warnings);
    // An explicit width wins.
    let dest2 = dir.path().join("big2.colophon");
    let r2 = import_with(&src, &dest2, &PdfOptions { mode: PdfMode::Text, page_width: Some(1000.0), ..fast() }).unwrap();
    assert_eq!(r2.page_size, (1000.0, 1500.0));
}

#[test]
fn nested_bookmarks_use_the_level_below_a_single_root() {
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages = d.reserve();
    let mut kids = vec![];
    let mut ps = vec![];
    for _ in 0..3 {
        let p = d.reserve();
        ps.push(p);
        kids.push(format!("{p} 0 R"));
    }
    for p in &ps {
        d.set(*p, format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 200 200] >>"));
    }
    d.set(pages, format!("<< /Type /Pages /Kids [{}] /Count 3 >>", kids.join(" ")));
    let (root, a, b, a1) = (d.reserve(), d.reserve(), d.reserve(), d.reserve());
    let outlines = d.add(format!("<< /Type /Outlines /First {root} 0 R /Last {root} 0 R /Count 4 >>"));
    d.set(root, format!("<< /Title (Whole book) /Parent {outlines} 0 R /First {a} 0 R /Last {b} 0 R /Dest [{} 0 R /Fit] >>", ps[0]));
    d.set(a, format!("<< /Title (Part A) /Parent {root} 0 R /Next {b} 0 R /First {a1} 0 R /Last {a1} 0 R /Dest [{} 0 R /Fit] >>", ps[0]));
    d.set(a1, format!("<< /Title (Section A.1) /Parent {a} 0 R /Dest [{} 0 R /Fit] >>", ps[1]));
    d.set(b, format!("<< /Title (Part B) /Parent {root} 0 R /Prev {a} 0 R /A << /S /GoTo /D [{} 0 R /Fit] >> >>", ps[2]));
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages} 0 R /Outlines {outlines} 0 R >>"));
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "nested.pdf", &d.finish(catalog, None));
    let dest = dir.path().join("n.colophon");
    let report = import_with(&src, &dest, &fast()).unwrap();
    let book = Project::open(&dest).unwrap().book;
    assert_eq!(book.pages[0].chapter.as_deref(), Some("Part A"));
    assert_eq!(book.pages[1].chapter, None);
    assert_eq!(book.pages[2].chapter.as_deref(), Some("Part B"));
    assert_eq!(book.pages[0].title, "Whole book");
    assert_eq!(book.pages[1].title, "Section A.1");
    assert!(report.warnings.iter().any(|w| w.contains("nested")), "{:?}", report.warnings);
}

#[test]
fn bad_files_give_plain_errors_and_leave_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out.colophon");
    let message = |name: &str, data: &[u8]| {
        let src = write(dir.path(), name, data);
        let e = import(&src, &dest).unwrap_err();
        assert!(!dest.exists(), "{name}: the destination was left behind");
        e.to_string()
    };
    assert!(message("empty.pdf", b"").contains("empty"));
    assert!(message("text.pdf", b"hello, this is not a pdf").contains("does not look like a PDF"));
    assert!(message("junk.pdf", b"%PDF-1.7\nthis is not really a document\n").contains("could not be read"));
    let missing = import(&dir.path().join("nope.pdf"), &dest).unwrap_err();
    assert!(matches!(missing, Error::Io { .. }), "{missing}");

    // A PDF with an empty page tree.
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages = d.add("<< /Type /Pages /Kids [] /Count 0 >>");
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let src = write(dir.path(), "nopages.pdf", &d.finish(catalog, None));
    let e = import(&src, &dest).unwrap_err();
    assert!(!dest.exists());
    assert!(matches!(e, Error::Empty) || matches!(e, Error::NotPdf(_)), "{e}");
}

#[test]
fn an_existing_project_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "sample.pdf", &sample());
    let dest = dir.path().join("book.colophon");
    import_with(&src, &dest, &fast()).unwrap();
    let before = fs::read_to_string(dest.join("book.json")).unwrap();
    let again = import_with(&src, &dest, &fast());
    assert!(matches!(again, Err(Error::Project(_))), "{again:?}");
    assert_eq!(fs::read_to_string(dest.join("book.json")).unwrap(), before);
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}

#[test]
fn password_protected_pdfs_ask_for_the_password() {
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "locked.pdf", &unhex(PASSWORD_PDF));
    let dest = dir.path().join("l.colophon");
    let e = import_with(&src, &dest, &fast()).unwrap_err();
    assert!(matches!(e, Error::PasswordRequired), "{e}");
    assert!(e.to_string().contains("--password"));
    let e = import_with(&src, &dest, &PdfOptions { password: Some("wrong".into()), ..fast() }).unwrap_err();
    assert!(matches!(e, Error::WrongPassword), "{e}");
    assert!(!dest.exists());

    let report = import_with(&src, &dest, &PdfOptions { password: Some("secret".into()), mode: PdfMode::Text, ..fast() }).unwrap();
    assert_eq!(report.pages, 1);
    let book = Project::open(&dest).unwrap().book;
    assert_eq!(texts(&book.pages[0].objects).iter().map(|t| plain(t)).collect::<Vec<_>>(), vec!["Secret page"]);
}

#[test]
fn permission_only_encryption_opens_without_a_password() {
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "owner.pdf", &unhex(OWNER_ONLY_PDF));
    let dest = dir.path().join("o.colophon");
    import_with(&src, &dest, &PdfOptions { mode: PdfMode::Text, ..fast() }).unwrap();
    let book = Project::open(&dest).unwrap().book;
    assert_eq!(texts(&book.pages[0].objects).iter().map(|t| plain(t)).collect::<Vec<_>>(), vec!["Open page"]);
}

fn jpeg_gradient(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 128]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&img).unwrap();
    out
}

/// Pages that each draw the given image XObject at 50 x 50 pt.
fn image_doc(pages: usize, image_dict: &str, data: &[u8], smask: Option<(&str, &[u8])>) -> Vec<u8> {
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages_obj = d.reserve();
    let mask = smask.map(|(dict, bytes)| d.stream(dict, bytes));
    let extra = mask.map(|m| format!(" /SMask {m} 0 R")).unwrap_or_default();
    let im = d.stream(&format!("/Type /XObject /Subtype /Image {image_dict}{extra}"), data);
    let mut kids = vec![];
    for _ in 0..pages {
        let c = d.stream("", b"q 50 0 0 50 40 40 cm /Im Do Q\n");
        let p = d.add(format!("<< /Type /Page /Parent {pages_obj} 0 R /MediaBox [0 0 200 200] /Contents {c} 0 R /Resources << /XObject << /Im {im} 0 R >> >> >>"));
        kids.push(format!("{p} 0 R"));
    }
    d.set(pages_obj, format!("<< /Type /Pages /Kids [{}] /Count {pages} >>", kids.join(" ")));
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages_obj} 0 R >>"));
    d.finish(catalog, None)
}

fn only_image(book: &Book, page: usize) -> String {
    let mut found = vec![];
    walk_all(&book.pages[page].objects, &mut |o| {
        if let Kind::Image(i) = &o.kind {
            found.push(i.src.clone());
        }
    });
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

#[test]
fn a_jpeg_is_copied_untouched_and_shared_between_pages() {
    let jpg = jpeg_gradient(64, 64);
    let pdf = image_doc(2, "/Width 64 /Height 64 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode", &jpg, None);
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "jpeg.pdf", &pdf);
    let dest = dir.path().join("j.colophon");
    let report = import_with(&src, &dest, &PdfOptions { mode: PdfMode::Text, ..fast() }).unwrap();
    let p = Project::open(&dest).unwrap();
    let (a, b) = (only_image(&p.book, 0), only_image(&p.book, 1));
    assert_eq!(a, b, "the same picture on two pages is stored once");
    assert!(a.ends_with(".jpg"));
    assert_eq!(fs::read(p.asset_path(&a)).unwrap(), jpg, "the JPEG bytes are not recompressed");
    assert_eq!(report.assets, 1);
}

#[test]
fn oversized_images_are_scaled_down_to_twice_their_size_on_the_page() {
    // 600 x 600 raw RGB shown at 50 pt = 66.7 px: twice that is 133 px.
    let raw: Vec<u8> = (0..600 * 600).flat_map(|i| [(i % 251) as u8, (i / 600 % 241) as u8, 90]).collect();
    let pdf = image_doc(1, "/Width 600 /Height 600 /ColorSpace /DeviceRGB /BitsPerComponent 8", &raw, None);
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "big.pdf", &pdf);
    let dest = dir.path().join("b.colophon");
    import_with(&src, &dest, &PdfOptions { mode: PdfMode::Text, ..fast() }).unwrap();
    let p = Project::open(&dest).unwrap();
    let a = only_image(&p.book, 0);
    let (w, h) = image_size(&p.asset_path(&a)).unwrap();
    assert!((130..=136).contains(&w) && (130..=136).contains(&h), "{w}x{h}");
}

#[test]
fn a_soft_mask_becomes_a_png_with_transparency() {
    // 2 x 2 red image; the mask makes the right column transparent.
    let rgb = [255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0];
    let pdf = image_doc(1, "/Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8", &rgb, Some(("/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8", &[255, 0, 255, 0])));
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "mask.pdf", &pdf);
    let dest = dir.path().join("m.colophon");
    import_with(&src, &dest, &PdfOptions { mode: PdfMode::Text, ..fast() }).unwrap();
    let p = Project::open(&dest).unwrap();
    let a = only_image(&p.book, 0);
    assert!(a.ends_with(".png"), "{a}");
    let img = image::open(p.asset_path(&a)).unwrap().to_rgba8();
    assert_eq!(img.dimensions(), (2, 2));
    assert_eq!(img.get_pixel(0, 0)[3], 255);
    assert_eq!(img.get_pixel(1, 0)[3], 0);
}

#[test]
fn a_rotated_page_keeps_text_direction_and_link_positions() {
    let mut d = Doc::new();
    let catalog = d.reserve();
    let pages = d.reserve();
    let f = d.add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    let c = d.stream("", b"BT /F 10 Tf 30 10 Td (turned) Tj ET\n");
    let a = d.add("<< /Type /Annot /Subtype /Link /Rect [30 5 80 25] /Border [0 0 0] /A << /S /URI /URI (https://example.org) >> >>");
    // 200 x 100 pt turned a quarter turn clockwise: shown as 100 x 200 pt.
    let p = d.add(format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 200 100] /Rotate 90 /Contents {c} 0 R /Resources << /Font << /F {f} 0 R >> >> /Annots [{a} 0 R] >>"));
    d.set(pages, format!("<< /Type /Pages /Kids [{p} 0 R] /Count 1 >>"));
    d.set(catalog, format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    let dir = tempfile::tempdir().unwrap();
    let src = write(dir.path(), "turned.pdf", &d.finish(catalog, None));
    let dest = dir.path().join("t.colophon");
    let report = import_with(&src, &dest, &fast()).unwrap();
    assert_eq!(report.page_size, (133.0, 267.0));
    let book = Project::open(&dest).unwrap().book;
    let mut texts = vec![];
    walk_all(&book.pages[0].objects, &mut |o| {
        if let Kind::Text(t) = &o.kind {
            texts.push((plain(&t.html), o.rotation, o.frame));
        }
    });
    assert_eq!(texts.len(), 1, "{texts:?}");
    assert_eq!(texts[0].0, "turned");
    assert_eq!(texts[0].1, 90.0);
    // The link covers 50 x 20 pt, now 20 wide and 50 tall, starting 5 pt from the left and 30 pt from the top.
    let links = link_actions(&book.pages[0].objects);
    assert_eq!(links.len(), 1);
    let r = links[0].0;
    assert!((r.x - 6.67).abs() < 0.05 && (r.y - 40.0).abs() < 0.05 && (r.w - 26.67).abs() < 0.05 && (r.h - 66.67).abs() < 0.05, "{r:?}");
    // The rotated word sits inside the link, as it does on the page.
    let f = texts[0].2;
    let (cx, cy) = (f.x + f.w / 2.0, f.y + f.h / 2.0);
    assert!(cx > r.x && cx < r.right() && cy > r.y && cy < r.bottom(), "{f:?} vs {r:?}");
}

#[test]
fn titles_that_are_file_names_lose_the_extension() {
    assert_eq!(strip_pdf_suffix("Lab Manual.pdf"), "Lab Manual");
    assert_eq!(strip_pdf_suffix("Lab Manual.PDF "), "Lab Manual");
    assert_eq!(strip_pdf_suffix("PDF basics"), "PDF basics");
    assert_eq!(strip_pdf_suffix(".pdf"), "");
}

#[test]
fn modes_parse_from_the_command_line_words() {
    assert_eq!("image".parse::<PdfMode>(), Ok(PdfMode::Image));
    assert_eq!("TEXT".parse::<PdfMode>(), Ok(PdfMode::Text));
    assert!("both".parse::<PdfMode>().unwrap_err().contains("unknown mode"));
}

#[test]
fn clusters_merge_touching_boxes() {
    let boxes = [Rect::new(0.0, 0.0, 10.0, 10.0), Rect::new(11.0, 0.0, 10.0, 10.0), Rect::new(100.0, 100.0, 5.0, 5.0), Rect::new(5.0, 9.0, 4.0, 40.0)];
    let c = page::clusters(&boxes, 3.0);
    assert_eq!(c.len(), 2, "{c:?}");
    assert!(c.iter().any(|r| r.x == 0.0 && r.right() == 21.0 && r.bottom() == 49.0), "{c:?}");
}


// Encrypted with the RC4-128 standard security handler (generated once with a small script):
// PASSWORD_PDF has user password "secret" (owner "owner"); OWNER_ONLY_PDF has an empty user password.
const PASSWORD_PDF: &str = "255044462d312e340a312030206f626a0a3c3c202f54797065202f436174616c6f67202f5061676573203220302052203e3e0a656e646f626a0a322030206f626a0a3c3c202f54797065202f5061676573202f4b696473205b33203020525d202f436f756e742031203e3e0a656e646f626a0a332030206f626a0a3c3c202f54797065202f50616765202f506172656e74203220302052202f4d65646961426f78205b30203020363132203739325d202f436f6e74656e7473203420302052202f5265736f7572636573203c3c202f466f6e74203c3c202f4631203520302052203e3e203e3e203e3e0a656e646f626a0a342030206f626a0a3c3c202f4c656e677468203432203e3e0a73747265616d0ab7a4b291bc7fffc1292d31e824a4283388e15bf1fab98442215503b87ee022f0a99c5496a77ed384ce4a0a656e6473747265616d0a656e646f626a0a352030206f626a0a3c3c202f54797065202f466f6e74202f53756274797065202f5479706531202f42617365466f6e74202f48656c766574696361203e3e0a656e646f626a0a362030206f626a0a3c3c202f46696c746572202f5374616e64617264202f562032202f522033202f4c656e67746820313238202f50202d34202f4f203c306462353835356663353332363536396537363539303663616636346534343239613463323064366539393666646566393633653962353038306639653038333e202f55203c363338646665633161373333376661333561393566366437356438336664626330303030303030303030303030303030303030303030303030303030303030303e203e3e0a656e646f626a0a787265660a3020370a303030303030303030302036353533352066200a30303030303030303039203030303030206e200a30303030303030303538203030303030206e200a30303030303030313135203030303030206e200a30303030303030323431203030303030206e200a30303030303030333333203030303030206e200a30303030303030343033203030303030206e200a747261696c65720a3c3c202f53697a652037202f526f6f74203120302052202f456e6372797074203620302052202f4944205b3c30303131323233333434353536363737383839396161626263636464656566663e203c30303131323233333434353536363737383839396161626263636464656566663e5d203e3e0a7374617274787265660a3631300a2525454f460a";
const OWNER_ONLY_PDF: &str = "255044462d312e340a312030206f626a0a3c3c202f54797065202f436174616c6f67202f5061676573203220302052203e3e0a656e646f626a0a322030206f626a0a3c3c202f54797065202f5061676573202f4b696473205b33203020525d202f436f756e742031203e3e0a656e646f626a0a332030206f626a0a3c3c202f54797065202f50616765202f506172656e74203220302052202f4d65646961426f78205b30203020363132203739325d202f436f6e74656e7473203420302052202f5265736f7572636573203c3c202f466f6e74203c3c202f4631203520302052203e3e203e3e203e3e0a656e646f626a0a342030206f626a0a3c3c202f4c656e677468203430203e3e0a73747265616d0a4eb9d15a15fa0046f183376bcfab80031a31e25ee3631f85e8ecb36f028eaceb3b1bcc5cae87d7c60a656e6473747265616d0a656e646f626a0a352030206f626a0a3c3c202f54797065202f466f6e74202f53756274797065202f5479706531202f42617365466f6e74202f48656c766574696361203e3e0a656e646f626a0a362030206f626a0a3c3c202f46696c746572202f5374616e64617264202f562032202f522033202f4c656e67746820313238202f50202d34202f4f203c353636666138373365653333633739376364336239303466646164663831346166613334646639613338663665643431623938346532633664613261613666353e202f55203c363063623134653839376435383338316639353134323738373661373830343130303030303030303030303030303030303030303030303030303030303030303e203e3e0a656e646f626a0a787265660a3020370a303030303030303030302036353533352066200a30303030303030303039203030303030206e200a30303030303030303538203030303030206e200a30303030303030313135203030303030206e200a30303030303030323431203030303030206e200a30303030303030333331203030303030206e200a30303030303030343031203030303030206e200a747261696c65720a3c3c202f53697a652037202f526f6f74203120302052202f456e6372797074203620302052202f4944205b3c30303131323233333434353536363737383839396161626263636464656566663e203c30303131323233333434353536363737383839396161626263636464656566663e5d203e3e0a7374617274787265660a3630380a2525454f460a";
