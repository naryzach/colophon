//! Pages document -> Colophon book.
//!
//! A Pages document is a body text flow plus "floating" drawables (text boxes, shapes, pictures,
//! groups) that sit at fixed positions on numbered pages. The floating drawables are the same
//! archives as in Keynote and convert the same way, page by page. The body text is a *flow*: Pages
//! lays it out across pages at run time, which a fixed-layout book cannot do, so it is placed in the
//! page margins and split between pages by an estimate (about 0.52 em per character, 1.25 line
//! height). Inline pictures and shapes inside the flow, headers/footers, footnotes, tables and
//! charts are not converted.

use super::archive::Doc;
use super::draw::{Drawer, page_id};
use super::text;
use super::{Error, Result, ty, unsupported, warn};
use crate::ImportReport;
use colophon_core::geom::Rect;
use colophon_core::*;
use std::path::Path;

pub fn import(src: &Path, dest: &Path) -> Result<ImportReport> {
    let existed = dest.exists();
    let result = convert(src, dest);
    if result.is_err() && !existed {
        let _ = std::fs::remove_dir_all(dest);
    }
    result
}

/// Top-level blocks of the HTML this importer writes for a storage (paragraphs and whole lists).
fn split_blocks(html: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut start = 0;
    let mut i = 0;
    while i < html.len() {
        let rest = &html[i..];
        let end = ["</p>", "</ul>", "</ol>"].iter().find(|t| rest.starts_with(**t)).map(|t| t.len());
        if let Some(len) = end {
            out.push(&html[start..i + len]);
            i += len;
            start = i;
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    if start < html.len() && !html[start..].trim().is_empty() {
        out.push(&html[start..]);
    }
    out
}

/// Number of text characters in an HTML fragment (tags and entities counted loosely).
fn text_len(html: &str) -> usize {
    let mut n = 0;
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => n += 1,
            _ => {}
        }
    }
    n
}

/// Splits blocks into pages by an estimated height: `(html of each page)`.
fn paginate(blocks: &[&str], width: f32, height: f32, size: f32, line_height: f32) -> Vec<String> {
    let char_w = size * 0.52;
    let per_line = (width / char_w).max(8.0);
    let line_h = size * 1.25 * line_height;
    let mut pages: Vec<String> = vec![String::new()];
    let mut used = 0.0f32;
    for b in blocks {
        let lines = ((text_len(b) as f32 / per_line).ceil()).max(1.0) + b.matches("<br/>").count() as f32;
        let h = lines * line_h + size * 0.3;
        if used + h > height && used > 0.0 {
            pages.push(String::new());
            used = 0.0;
        }
        pages.last_mut().unwrap().push_str(b);
        used += h;
    }
    pages
}

fn convert(src: &Path, dest: &Path) -> Result<ImportReport> {
    let (doc, pkg) = Doc::load(src)?;
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Pages document".into());
    let Some(doc_id) = doc.ids_of(ty::TP_DOCUMENT).first().copied() else {
        let hint = if doc.ids_of(ty::KN_SHOW).is_empty() { "" } else { " (it looks like a Keynote presentation: use `colophon import keynote`)" };
        return Err(Error::Msg(format!("{} is not a Pages document{hint}", src.display())));
    };
    let d = doc.msg_of(doc_id, ty::TP_DOCUMENT).ok_or_else(|| Error::Msg("the document archive is unreadable".into()))?;
    let (pw, ph) = (d.f32(30).filter(|v| *v > 0.0).unwrap_or(612.0), d.f32(31).filter(|v| *v > 0.0).unwrap_or(792.0));
    let (ml, mr, mt, mb) = (d.f32(32).unwrap_or(72.0), d.f32(33).unwrap_or(72.0), d.f32(34).unwrap_or(72.0), d.f32(35).unwrap_or(72.0));

    let mut project = Project::create(dest, &stem)?;
    let mut drawer = Drawer::new(&doc, pkg, project.assets_dir());
    drawer.report.title = stem.clone();
    drawer.report.page_size = (pw, ph);

    // Floating drawables per page, in Pages' own back-to-front order.
    let zorder: Vec<u64> = d.reference(20).and_then(|z| doc.first(z)).and_then(|o| o.msg()).map(|m| m.references(1)).unwrap_or_default();
    let rank = |id: u64| zorder.iter().position(|z| *z == id).unwrap_or(usize::MAX);
    let mut per_page: Vec<Vec<(usize, Object)>> = vec![];
    if let Some(fd) = d.reference(3).and_then(|f| doc.first(f)).and_then(|o| o.msg()) {
        for g in fd.msgs(1) {
            let idx = g.u64(1).unwrap_or(0) as usize;
            if idx > 500 {
                warn(&mut drawer.report, format!("page index {idx} is out of range; its objects were skipped"));
                continue;
            }
            while per_page.len() <= idx {
                per_page.push(vec![]);
            }
            // Behind the text, the page's own drawables, then in front of the text.
            for field in [2, 4, 3] {
                for e in g.msgs(field) {
                    let Some(id) = e.reference(1) else { continue };
                    for o in drawer.drawable(id) {
                        per_page[idx].push((rank(id), o));
                    }
                }
            }
        }
    }

    // Body text.
    let mut body_pages: Vec<String> = vec![];
    let mut base = text::TextOut::default();
    let body_id = d.reference(4);
    if let Some(bid) = body_id {
        let mut links = vec![];
        if let Some(t) = text::storage_html(&doc, &drawer.styles, bid, &mut links) {
            let (w, h) = ((pw - ml - mr).max(50.0), (ph - mt - mb).max(50.0));
            let blocks = split_blocks(&t.html);
            body_pages = paginate(&blocks, w, h, t.base_size.unwrap_or(12.0), t.line_height.unwrap_or(1.0));
            base = t;
            let attach = doc.msg_of(bid, ty::TSWP_STORAGE).map_or(0, |m| m.msg(9).map_or(0, |t| t.msgs(1).iter().filter(|e| e.reference(2).is_some()).count()));
            if attach > 0 {
                *drawer.report.unsupported.entry("pictures/shapes inline in the text".to_string()).or_default() += attach;
            }
        }
    }

    // Headers and footers.
    let mut hf_text = false;
    for m in doc.ids_of(10143).into_iter().filter_map(|id| doc.msg_of(id, 10143)) {
        for field in [1, 2] {
            for sid in m.references(field) {
                let mut l = vec![];
                if text::storage_html(&doc, &drawer.styles, sid, &mut l).is_some() {
                    hf_text = true;
                }
            }
        }
    }
    if hf_text {
        unsupported(&mut drawer.report, "headers and footers");
    }
    if !doc.ids_of(6000).is_empty() {
        unsupported(&mut drawer.report, "tables");
    }

    let count = per_page.len().max(body_pages.len()).max(1);
    per_page.resize_with(count, Vec::new);
    let body_rank = body_id.map_or(0, rank);
    let mut book = Book::new(&stem);
    book.pages.clear();
    book.page_size = colophon_core::Size { w: pw, h: ph };
    book.meta.title = stem.clone();
    for (i, mut objs) in per_page.into_iter().enumerate() {
        if let Some(html) = body_pages.get(i).filter(|h| !h.is_empty()) {
            let mut tb = TextBox::new(html.clone());
            tb.font_family = base.base_font.as_deref().map(text::css_stack);
            tb.font_size = base.base_size;
            tb.color = base.base_color;
            let mut o = Object::new(format!("body-{}", i + 1), "Body text", Rect::new(ml, mt, (pw - ml - mr).max(50.0), (ph - mt - mb).max(50.0)), Kind::Text(tb));
            o.locked = false;
            objs.push((body_rank, o));
            drawer.report.objects += 1;
        }
        // Stable: objects that share a rank keep their order; unranked ones stay in file order at the end.
        objs.sort_by_key(|(r, _)| *r);
        book.pages.push(Page { id: page_id(i + 1), title: format!("Page {}", i + 1), chapter: None, master: None, no_master: false, background: None, objects: objs.into_iter().map(|(_, o)| o).collect() });
    }
    if body_pages.len() > 1 {
        warn(&mut drawer.report, format!("the flowing text was split over {} pages by an estimate; check the page breaks", body_pages.len()));
    } else if !body_pages.is_empty() {
        warn(&mut drawer.report, "the flowing text was placed in the page margins; Pages lays text out at run time, so check that it fits");
    }
    drawer.report.pages = book.pages.len();
    book.sync_next_id();
    let report = drawer.report;
    project.book = book;
    project.save()?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::super::proto::tests::{field_bytes, field_f32, field_varint, reference};
    use super::super::tests::*;
    use super::*;

    #[test]
    fn blocks_split_after_paragraphs_and_lists() {
        let html = "<p>a</p><ul><li>x</li><li>y</li></ul><p>b <b>c</b></p>";
        assert_eq!(split_blocks(html), vec!["<p>a</p>", "<ul><li>x</li><li>y</li></ul>", "<p>b <b>c</b></p>"]);
        assert_eq!(text_len("<p>ab <b>c</b></p>"), 4);
    }

    #[test]
    fn long_text_moves_on_to_a_new_page() {
        let p = format!("<p>{}</p>", "word ".repeat(60));
        let blocks = vec![p.as_str(); 20];
        let pages = paginate(&blocks, 400.0, 300.0, 12.0, 1.0);
        assert!(pages.len() > 1);
        assert_eq!(pages.iter().map(|p| p.matches("<p>").count()).sum::<usize>(), 20);
        // One oversized block still lands somewhere.
        assert_eq!(paginate(&[p.as_str()], 100.0, 10.0, 12.0, 1.0).len(), 1);
    }

    /// A one-page Pages document: a text box at (50, 60) with a link, a picture, and body text.
    fn pages_doc(dir: &Path) -> std::path::PathBuf {
        let mut docmsg = field_f32(30, 612.0);
        docmsg.extend(field_f32(31, 792.0));
        for (n, v) in [(32, 72.0), (33, 72.0), (34, 72.0), (35, 72.0)] {
            docmsg.extend(field_f32(n, v));
        }
        docmsg.extend(reference(3, 10));
        docmsg.extend(reference(4, 11));
        docmsg.extend(reference(20, 12));
        // Floating drawables: page 0 has the text box, page 1 has the picture.
        let entry = |id: u64| field_bytes(4, &reference(1, id));
        let mut g0 = field_varint(1, 0);
        g0.extend(entry(20));
        let mut g1 = field_varint(1, 1);
        g1.extend(entry(21));
        let floating = [field_bytes(1, &g0), field_bytes(1, &g1)].concat();
        let zorder = [reference(1, 11), reference(1, 21), reference(1, 20)].concat();

        let mut d = drawable(10.0, 10.0, 100.0, 100.0, None);
        d.extend(field_bytes(8, b"Alt"));
        let mut image = field_bytes(1, &d);
        image.extend(field_bytes(11, &field_varint(1, 903)));
        image.extend(field_bytes(9, &point(2.0, 2.0)));

        let document = iwa(&[
            (1, vec![(ty::TP_DOCUMENT, docmsg)]),
            (10, vec![(ty::TP_FLOATING_DRAWABLES, floating)]),
            (11, vec![(ty::TSWP_STORAGE, storage("Body one.\nBody two."))]),
            (12, vec![(ty::TP_Z_ORDER, zorder)]),
            (20, vec![(ty::TSWP_SHAPE_INFO, shape_info(50.0, 60.0, 200.0, 30.0, Some("https://example.org/a"), Some(30), None))]),
            (21, vec![(ty::TSD_IMAGE, image)]),
            (30, vec![(ty::TSWP_STORAGE, storage("Floating"))]),
        ]);
        let metadata = iwa(&[(2, vec![(ty::PACKAGE_METADATA, data_info(903, "img.png", "img-903.png"))])]);
        let path = dir.join("doc.pages");
        write_zip(&path, &[("Index/Document.iwa".into(), document), ("Index/Metadata.iwa".into(), metadata), ("Data/img-903.png".into(), super::super::tests::png_bytes())]);
        path
    }

    #[test]
    fn pages_floating_objects_and_body_text_become_pages() {
        let tmp = tempfile::tempdir().unwrap();
        let src = pages_doc(tmp.path());
        let dest = tmp.path().join("p.colophon");
        let report = import(&src, &dest).unwrap();
        assert_eq!(report.pages, 2);
        let p = Project::open(&dest).unwrap();
        let b = &p.book;
        assert_eq!((b.page_size.w, b.page_size.h), (612.0, 792.0));
        // Page 1: body text first (lowest z-order), then the floating text box with its web link.
        let o = &b.pages[0].objects;
        assert_eq!(o.len(), 2);
        assert_eq!(o[0].id, "body-1");
        assert_eq!(o[0].frame, Rect::new(72.0, 72.0, 468.0, 648.0));
        match &o[0].kind {
            Kind::Text(t) => assert!(t.html.contains("Body one.") && t.html.contains("Body two."), "{}", t.html),
            other => panic!("{other:?}"),
        }
        assert_eq!(o[1].bindings[0].actions, vec![Action::OpenUrl { url: "https://example.org/a".into() }]);
        // Page 2: the picture, with an asset on disk.
        match &b.pages[1].objects[0].kind {
            Kind::Image(i) => assert!(p.asset_path(&i.src).is_file()),
            other => panic!("{other:?}"),
        }
        assert!(report.warnings.iter().any(|w| w.contains("flowing text")));
    }

    #[test]
    fn a_keynote_file_is_pointed_at_the_keynote_importer() {
        let tmp = tempfile::tempdir().unwrap();
        let src = keynote_deck(tmp.path());
        let err = import(&src, &tmp.path().join("o.colophon")).unwrap_err().to_string();
        assert!(err.contains("colophon import keynote"), "{err}");
    }
}
