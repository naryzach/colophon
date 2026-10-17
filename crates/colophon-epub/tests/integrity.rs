//! Exports the showcase book and checks the package the way an EPUB reader would:
//! every document is strict XML, every manifest item exists, the spine and navigation resolve.

use colophon_epub::{ExportOptions, ZipSink, export};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

fn build() -> HashMap<String, Vec<u8>> {
    let dir = tempfile::tempdir().unwrap();
    let p = colophon_core::demo::create(dir.path().join("demo.colophon")).unwrap();
    let mut buf = Cursor::new(Vec::new());
    let mut sink = ZipSink::new(&mut buf).unwrap();
    let rep = export(&p.book, &p.assets_dir(), &mut sink, &ExportOptions { modified: Some("2026-01-01T00:00:00Z".into()) }).unwrap();
    sink.finish().unwrap();
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    let mut z = zip::ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();
    let mut files = HashMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let mut bytes = vec![];
        f.read_to_end(&mut bytes).unwrap();
        files.insert(f.name().to_string(), bytes);
    }
    files
}

fn text(files: &HashMap<String, Vec<u8>>, name: &str) -> String {
    String::from_utf8(files.get(name).unwrap_or_else(|| panic!("missing {name}")).clone()).unwrap()
}

#[test]
fn every_xml_document_is_well_formed() {
    let files = build();
    let mut checked = 0;
    for (name, bytes) in &files {
        if name.ends_with(".xhtml") || name.ends_with(".opf") || name.ends_with(".xml") {
            let s = String::from_utf8(bytes.clone()).unwrap();
            roxmltree::Document::parse_with_options(&s, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() })
                .unwrap_or_else(|e| panic!("{name} is not well-formed XML: {e}"));
            checked += 1;
        }
    }
    assert!(checked >= 9, "checked only {checked} documents");
}

#[test]
fn manifest_spine_and_nav_are_consistent() {
    let files = build();
    let opf_text = text(&files, "EPUB/package.opf");
    let opf = roxmltree::Document::parse(&opf_text).unwrap();

    let mut ids = HashSet::new();
    let mut covers = 0;
    let mut navs = 0;
    for item in opf.descendants().filter(|n| n.has_tag_name("item")) {
        let id = item.attribute("id").unwrap();
        assert!(ids.insert(id.to_string()), "duplicate manifest id {id}");
        let href = item.attribute("href").unwrap();
        let decoded = href.replace("%20", " ");
        assert!(files.contains_key(&format!("EPUB/{decoded}")), "manifest item {href} is not in the package");
        assert!(item.attribute("media-type").is_some());
        let props = item.attribute("properties").unwrap_or("");
        covers += usize::from(props.contains("cover-image"));
        navs += usize::from(props.contains("nav"));
        if props.contains("scripted") {
            assert!(text(&files, &format!("EPUB/{decoded}")).contains("<script"), "{href} is marked scripted but has no script");
        } else if href.ends_with(".xhtml") && href != "nav.xhtml" {
            assert!(!text(&files, &format!("EPUB/{decoded}")).contains("<script"), "{href} has a script but is not marked scripted");
        }
    }
    assert_eq!(navs, 1, "exactly one nav document");
    assert!(covers <= 1);

    for itemref in opf.descendants().filter(|n| n.has_tag_name("itemref")) {
        assert!(ids.contains(itemref.attribute("idref").unwrap()), "spine references unknown item");
    }
    assert!(opf_text.contains("rendition:layout\">pre-paginated"));
    assert!(opf_text.contains("dcterms:modified\">2026-01-01T00:00:00Z"));

    // Every nav link resolves to a page.
    let nav_text = text(&files, "EPUB/nav.xhtml");
    let nav = roxmltree::Document::parse_with_options(&nav_text, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).unwrap();
    let links: Vec<_> = nav.descendants().filter(|n| n.has_tag_name("a")).filter_map(|a| a.attribute("href")).collect();
    assert!(links.len() >= 6);
    for l in links {
        assert!(files.contains_key(&format!("EPUB/{l}")), "nav link {l} is dangling");
    }
}

#[test]
fn page_links_and_assets_resolve() {
    let files = build();
    for (name, bytes) in &files {
        if !name.starts_with("EPUB/pages/") {
            continue;
        }
        let s = String::from_utf8(bytes.clone()).unwrap();
        let doc = roxmltree::Document::parse_with_options(&s, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).unwrap();
        assert!(s.contains("name=\"viewport\" content=\"width=1024, height=768\""), "{name}: fixed-layout pages need a viewport");
        let mut seen = HashSet::new();
        for n in doc.descendants().filter(|n| n.is_element()) {
            if let Some(id) = n.attribute("id") {
                assert!(seen.insert(id.to_string()), "{name}: duplicate id {id}");
            }
            for attr in ["src", "href"] {
                if let Some(v) = n.attribute(attr) {
                    if v.starts_with("http") || v.starts_with('#') {
                        continue;
                    }
                    let target = if v.starts_with("../") { format!("EPUB/{}", v.trim_start_matches("../")) } else { format!("EPUB/pages/{v}") };
                    let target = target.replace("%20", " ");
                    assert!(files.contains_key(&target), "{name}: {attr}={v} points at nothing ({target})");
                }
            }
        }
    }
}

#[test]
fn script_only_ships_where_needed() {
    let files = build();
    // cover/text pages only navigate (plain links); reveal/gallery/quiz/zoom need the runtime.
    assert!(!text(&files, "EPUB/pages/cover.xhtml").contains("colophon.js"));
    assert!(!text(&files, "EPUB/pages/text.xhtml").contains("colophon.js"));
    for p in ["reveal", "gallery", "quiz", "zoom"] {
        assert!(text(&files, &format!("EPUB/pages/{p}.xhtml")).contains("colophon.js"), "{p} needs the runtime");
    }
    assert_eq!(files["EPUB/js/colophon.js"].len(), include_str!("../runtime/colophon.js").len());
}
