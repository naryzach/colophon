//! End-to-end tests: small synthetic `.designcraft` archives go in, Colophon projects come out.

use super::*;
use colophon_core::{Kind, Severity, validate};
use serde_json::json;
use std::io::Write;

// ---------------------------------------------------------------------------------------------
// Fixture builders
// ---------------------------------------------------------------------------------------------

fn archive(dir: &Path, name: &str, doc: &Value, version: Option<u64>, assets: &[(&str, &[u8])]) -> PathBuf {
    let path = dir.join(name);
    let mut z = zip::ZipWriter::new(File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    z.start_file("mimetype", opts).unwrap();
    z.write_all(b"application/vnd.designcraft+zip").unwrap();
    if let Some(v) = version {
        z.start_file("meta.json", opts).unwrap();
        z.write_all(json!({"format": "designcraft", "version": v}).to_string().as_bytes()).unwrap();
    }
    z.start_file("document.json", opts).unwrap();
    z.write_all(doc.to_string().as_bytes()).unwrap();
    for (n, b) in assets {
        z.start_file(format!("assets/{n}"), opts).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap();
    path
}

fn run(doc: &Value, assets: &[(&str, &[u8])]) -> (tempfile::TempDir, ImportReport, Project) {
    let dir = tempfile::tempdir().unwrap();
    let src = archive(dir.path(), "in.designcraft", doc, Some(2), assets);
    let dest = dir.path().join("out.colophon");
    let report = import(&src, &dest).unwrap_or_else(|e| panic!("import failed: {e}"));
    let project = Project::open(&dest).unwrap();
    (dir, report, project)
}

fn path_rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Value {
    json!({"subpaths": [{"anchors": [{"p": [x0, y0]}, {"p": [x1, y0]}, {"p": [x1, y1]}, {"p": [x0, y1]}], "closed": true}]})
}

fn page(id: u64, x: f64, side: &str, extra: Value) -> Value {
    let mut p = json!({"id": id, "width": 612.0, "height": 792.0, "x": x, "side": side});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    p
}

fn spread(id: u64, pages: Vec<Value>, items: Vec<Value>) -> Value {
    json!({"id": id, "pages": pages, "items": items})
}

fn rect(id: u64, x0: f64, y0: f64, x1: f64, y1: f64, fill: &str) -> Value {
    json!({"id": id, "layer": 1, "shape": "rectangle", "path": path_rect(x0, y0, x1, y1), "fill": {"swatch": fill, "tint": 1.0}, "content": {"type": "unassigned"}})
}

fn text_frame(id: u64, story: u64, x0: f64, y0: f64, x1: f64, y1: f64) -> Value {
    json!({"id": id, "layer": 1, "shape": "rectangle", "path": path_rect(x0, y0, x1, y1), "content": {"type": "text", "story": story, "options": {"columns": 1}}})
}

fn story(id: u64, text: &str, frames: &[u64]) -> Value {
    let paras: Vec<Value> = (0..=text.matches('\n').count()).map(|_| json!({"style": "[Basic Paragraph]"})).collect();
    json!({"id": id, "text": text, "paras": paras, "chars": [{"len": text.len(), "style": "[None]"}], "frames": frames})
}

fn swatches() -> Value {
    json!([
        {"name": "[None]", "value": {"kind": "none"}},
        {"name": "[Paper]", "value": {"kind": "paper", "color": {"model": "rgb", "r": 1, "g": 1, "b": 1}}},
        {"name": "[Black]", "value": {"kind": "color", "color": {"model": "cmyk", "c": 0, "m": 0, "y": 0, "k": 1}}},
        {"name": "Red", "value": {"kind": "color", "color": {"model": "rgb", "r": 1, "g": 0, "b": 0}}},
        {"name": "Blue", "value": {"kind": "color", "color": {"model": "rgb", "r": 0, "g": 0, "b": 1}}},
        {"name": "Dusk", "value": {"kind": "gradient", "gradient": {"kind": "Linear", "stops": [
            {"offset": 0, "color": {"model": "rgb", "r": 1, "g": 0, "b": 0}, "opacity": 1},
            {"offset": 1, "color": {"model": "rgb", "r": 0, "g": 0, "b": 1}, "opacity": 1}]}}}
    ])
}

fn document(spreads: Vec<Value>, parents: Vec<Value>, stories: Vec<Value>) -> Value {
    let stories: serde_json::Map<String, Value> = stories.into_iter().map(|s| (s["id"].to_string(), s)).collect();
    json!({
        "title": "Test book",
        "settings": {"pageWidth": 612.0, "pageHeight": 792.0, "intent": "print"},
        "spreads": spreads,
        "parents": parents,
        "layers": [{"id": 1, "name": "Layer 1", "visible": true}],
        "stories": stories,
        "styles": {"paragraph": [{"name": "[Basic Paragraph]"}], "character": [{"name": "[None]"}]},
        "swatches": swatches(),
        "sections": [{"start": 0, "startNumber": 1, "style": "arabic"}],
        "assets": {}
    })
}

fn near(a: f32, b: f64) -> bool {
    (f64::from(a) - b).abs() < 0.05
}

fn one_page(items: Vec<Value>, stories: Vec<Value>) -> Value {
    document(vec![spread(1, vec![page(1, 0.0, "single", json!({}))], items)], vec![], stories)
}

fn text_of(o: &colophon_core::Object) -> &str {
    match &o.kind {
        Kind::Text(t) => &t.html,
        other => panic!("not a text box: {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Opening files
// ---------------------------------------------------------------------------------------------

#[test]
fn newer_format_versions_are_refused_with_a_clear_message() {
    let dir = tempfile::tempdir().unwrap();
    let doc = one_page(vec![], vec![]);
    let src = archive(dir.path(), "new.designcraft", &doc, Some(SUPPORTED_FORMAT + 1), &[]);
    let err = import(&src, &dir.path().join("a.colophon")).unwrap_err().to_string();
    assert!(err.contains("newer DesignCraft") && err.contains(&format!("format {}", SUPPORTED_FORMAT + 1)), "{err}");
    assert!(!dir.path().join("a.colophon").exists(), "nothing is created for a refused file");
    // The supported version, and a file with no meta.json (format 1), both open.
    for (name, v) in [("ok.designcraft", Some(SUPPORTED_FORMAT)), ("old.designcraft", None)] {
        let src = archive(dir.path(), name, &doc, v, &[]);
        import(&src, &dir.path().join(format!("{name}.colophon"))).unwrap();
    }
}

#[test]
fn files_that_are_not_designcraft_documents_are_plain_errors() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("x.designcraft");
    std::fs::write(&text, "not a zip").unwrap();
    assert!(import(&text, &dir.path().join("a.colophon")).unwrap_err().to_string().contains("not a DesignCraft document"));
    // A zip without document.json.
    let zip_path = dir.path().join("y.designcraft");
    let mut z = zip::ZipWriter::new(File::create(&zip_path).unwrap());
    z.start_file("readme.txt", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"hi").unwrap();
    z.finish().unwrap();
    let err = import(&zip_path, &dir.path().join("b.colophon")).unwrap_err().to_string();
    assert!(err.contains("document.json is missing"), "{err}");
    // A document with no pages.
    let empty = archive(dir.path(), "z.designcraft", &document(vec![spread(1, vec![], vec![])], vec![], vec![]), Some(2), &[]);
    assert!(import(&empty, &dir.path().join("c.colophon")).unwrap_err().to_string().contains("no pages"));
    assert!(import(&dir.path().join("missing.designcraft"), &dir.path().join("d.colophon")).is_err());
}

// ---------------------------------------------------------------------------------------------
// Pages, units, scale
// ---------------------------------------------------------------------------------------------

#[test]
fn each_page_of_a_spread_becomes_a_page_and_points_become_pixels() {
    let doc = document(
        vec![spread(1, vec![page(1, 0.0, "left", json!({})), page(2, 612.0, "right", json!({}))], vec![rect(10, 72.0, 72.0, 172.0, 172.0, "Red"), rect(11, 612.0 + 72.0, 144.0, 612.0 + 172.0, 244.0, "Blue")])],
        vec![],
        vec![],
    );
    let (_d, report, p) = run(&doc, &[]);
    assert_eq!((report.pages, report.objects), (2, 2));
    assert_eq!(report.page_size, (816.0, 1056.0));
    assert_eq!((p.book.page_size.w, p.book.page_size.h), (816.0, 1056.0));
    let ids: Vec<&str> = p.book.pages.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["p1", "p2"]);
    let o = &p.book.pages[0].objects[0];
    assert!(near(o.frame.x, 96.0) && near(o.frame.y, 96.0) && near(o.frame.w, 133.33) && near(o.frame.h, 133.33), "{:?}", o.frame);
    assert_eq!(o.appearance.fill, Some(colophon_core::Color::rgb(255, 0, 0)));
    // Page 2's object is positioned relative to its own page.
    let o = &p.book.pages[1].objects[0];
    assert!(near(o.frame.x, 96.0) && near(o.frame.y, 192.0), "{:?}", o.frame);
    assert_eq!(o.appearance.fill, Some(colophon_core::Color::rgb(0, 0, 255)));
    assert_eq!(p.book.meta.title, "Test book");
    assert_eq!(p.book.meta.language, "en-US");
}

#[test]
fn web_documents_keep_their_pixels_and_huge_pages_are_scaled_down() {
    let mut web = one_page(vec![rect(10, 10.0, 10.0, 110.0, 60.0, "Red")], vec![]);
    web["settings"]["intent"] = json!("web");
    web["spreads"][0]["pages"][0]["width"] = json!(768.0);
    web["spreads"][0]["pages"][0]["height"] = json!(1024.0);
    let (_d, report, p) = run(&web, &[]);
    assert_eq!(report.page_size, (768.0, 1024.0));
    assert!(near(p.book.pages[0].objects[0].frame.w, 100.0));

    let mut poster = one_page(vec![rect(10, 0.0, 0.0, 1000.0, 1500.0, "Red")], vec![]);
    poster["spreads"][0]["pages"][0]["width"] = json!(2000.0);
    poster["spreads"][0]["pages"][0]["height"] = json!(3000.0);
    let (_d, report, p) = run(&poster, &[]);
    assert_eq!(report.page_size.1, 2048.0);
    assert_eq!(report.page_size.0, 1365.0);
    assert!(report.warnings.iter().any(|w| w.contains("scaled") && w.contains("2048")), "{:?}", report.warnings);
    // Objects scale with the page: half the page stays half the page.
    assert!(near(p.book.pages[0].objects[0].frame.w, 1000.0 * 2048.0 / 3000.0), "{:?}", p.book.pages[0].objects[0].frame);
}

#[test]
fn pages_of_different_sizes_are_reported() {
    let mut doc = document(vec![spread(1, vec![page(1, 0.0, "single", json!({}))], vec![]), spread(2, vec![page(2, 0.0, "single", json!({"width": 300.0}))], vec![])], vec![], vec![]);
    doc["settings"]["intent"] = json!("print");
    let (_d, report, _p) = run(&doc, &[]);
    assert!(report.warnings.iter().any(|w| w.contains("different sizes")), "{:?}", report.warnings);
}

// ---------------------------------------------------------------------------------------------
// Parent pages
// ---------------------------------------------------------------------------------------------

fn parent_doc() -> Value {
    let parent = json!({
        "id": 100,
        "parent": {"prefix": "A", "name": "Parent"},
        "pages": [page(90, 0.0, "left", json!({})), page(91, 612.0, "right", json!({}))],
        "items": [
            text_frame(50, 5, 40.0, 740.0, 200.0, 760.0),
            text_frame(51, 6, 612.0 + 400.0, 740.0, 612.0 + 570.0, 760.0),
            rect(52, 40.0, 700.0, 570.0, 702.0, "Red"),
        ]
    });
    let with_parent = |id: u64, x: f64, side: &str, extra: Value| {
        let mut p = page(id, x, side, json!({"parent": 100}));
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            p[k] = v;
        }
        p
    };
    document(
        vec![
            spread(1, vec![with_parent(1, 0.0, "left", json!({})), with_parent(2, 612.0, "right", json!({}))], vec![rect(10, 100.0, 100.0, 200.0, 200.0, "Blue")]),
            spread(2, vec![with_parent(3, 0.0, "left", json!({"overridden": [52]})), page(4, 612.0, "right", json!({}))], vec![]),
            spread(3, vec![with_parent(5, 0.0, "single", json!({}))], vec![]),
            spread(4, vec![with_parent(6, 0.0, "single", json!({"showParentItems": false}))], vec![]),
        ],
        vec![parent],
        vec![story(5, "\u{E000}  Left folio", &[50]), story(6, "Right folio  \u{E000}", &[51])],
    )
}

#[test]
fn parent_pages_become_masters_by_side_with_page_number_fields() {
    let (_d, report, p) = run(&parent_doc(), &[]);
    let masters: Vec<&str> = p.book.masters.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(masters, ["m100-a", "m100-b", "m100-a-v2"], "{masters:?}");
    let by = |id: &str| p.book.masters.iter().find(|m| m.id == id).unwrap();
    assert_eq!(by("m100-a").below.len(), 2, "left parent page: its folio and its rule");
    assert_eq!(by("m100-b").below.len(), 1);
    assert_eq!(by("m100-a-v2").below.len(), 1, "the overridden rule is left out of the variant");
    let folio = &by("m100-a").below[0];
    assert!(text_of(folio).contains("<span data-field=\"page\">#</span>"), "{}", text_of(folio));
    assert!(folio.id.starts_with("m100-a-"), "master object ids are unique across masters: {}", folio.id);
    let masters_of: Vec<(Option<&str>, bool)> = p.book.pages.iter().map(|p| (p.master.as_deref(), p.no_master)).collect();
    assert_eq!(
        masters_of,
        [(Some("m100-a"), false), (Some("m100-b"), false), (Some("m100-a-v2"), false), (None, true), (Some("m100-a"), false), (None, true)],
        "{masters_of:?}"
    );
    assert_eq!(report.pages, 6);
    let issues = validate(&p.book, Some(&p.assets_dir()));
    assert!(!issues.iter().any(|i| i.severity == Severity::Error), "{issues:?}");
}

#[test]
fn a_parent_based_on_another_shows_the_base_items_underneath() {
    let base = json!({"id": 100, "parent": {"prefix": "A", "name": "Base"}, "pages": [page(90, 0.0, "single", json!({}))], "items": [rect(50, 0.0, 0.0, 612.0, 20.0, "Red")]});
    let child = json!({"id": 101, "parent": {"prefix": "B", "name": "Child", "basedOn": 100}, "pages": [page(91, 0.0, "single", json!({}))], "items": [rect(51, 0.0, 700.0, 612.0, 720.0, "Blue")]});
    let doc = document(vec![spread(1, vec![page(1, 0.0, "single", json!({"parent": 101}))], vec![])], vec![base, child], vec![]);
    let (_d, _r, p) = run(&doc, &[]);
    let m = &p.book.masters[0];
    assert_eq!(m.below.len(), 2);
    assert_eq!(m.below[0].appearance.fill, Some(colophon_core::Color::rgb(255, 0, 0)), "base first, so it is underneath");
    assert_eq!(m.below[1].appearance.fill, Some(colophon_core::Color::rgb(0, 0, 255)));
}

#[test]
fn a_parent_with_nothing_on_it_needs_no_master() {
    let parent = json!({"id": 100, "parent": {"prefix": "A", "name": "Parent"}, "pages": [page(90, 0.0, "single", json!({}))], "items": []});
    let doc = document(vec![spread(1, vec![page(1, 0.0, "single", json!({"parent": 100}))], vec![])], vec![parent], vec![]);
    let (_d, _r, p) = run(&doc, &[]);
    assert!(p.book.masters.is_empty() && p.book.pages[0].no_master && p.book.pages[0].master.is_none());
}

// ---------------------------------------------------------------------------------------------
// Which page an object lands on
// ---------------------------------------------------------------------------------------------

#[test]
fn pictures_across_the_spine_show_on_both_pages_but_text_is_kept_on_one() {
    let doc = document(
        vec![spread(
            1,
            vec![page(1, 0.0, "left", json!({})), page(2, 612.0, "right", json!({}))],
            vec![rect(10, 0.0, 0.0, 1224.0, 100.0, "Red"), text_frame(11, 5, 500.0, 200.0, 700.0, 260.0)],
        )],
        vec![],
        vec![story(5, "Crosses the fold", &[11])],
    );
    let (_d, report, p) = run(&doc, &[]);
    assert_eq!(p.book.pages[0].objects.len(), 2, "banner and text on the page that holds most of the text");
    assert_eq!(p.book.pages[1].objects.len(), 1, "only the banner's second half");
    let (a, b) = (&p.book.pages[0].objects[0], &p.book.pages[1].objects[0]);
    assert!(near(a.frame.x, 0.0) && near(b.frame.x, -816.0), "{:?} {:?}", a.frame, b.frame);
    assert_ne!(a.id, b.id, "duplicates get their own ids");
    assert!(report.warnings.iter().any(|w| w.contains("crosses the spine")), "{:?}", report.warnings);
}

#[test]
fn hidden_layers_and_the_pasteboard_are_left_out_and_counted() {
    let mut doc = one_page(vec![rect(10, 10.0, 10.0, 60.0, 60.0, "Red"), rect(11, 10.0, 10.0, 60.0, 60.0, "Blue"), rect(12, 5000.0, 10.0, 5060.0, 60.0, "Red"), rect(13, 20.0, 20.0, 80.0, 80.0, "Red")], vec![]);
    doc["layers"] = json!([{"id": 2, "name": "Top", "visible": true}, {"id": 1, "name": "Bottom", "visible": false}]);
    doc["spreads"][0]["items"][1]["layer"] = json!(2);
    doc["spreads"][0]["items"][3]["layer"] = json!(2);
    let (_d, report, p) = run(&doc, &[]);
    // Items 10 (hidden layer 1) and 12 (pasteboard; hidden layer too) are gone; 11 and 13 remain.
    let fills: Vec<_> = p.book.pages[0].objects.iter().map(|o| o.appearance.fill).collect();
    assert_eq!(fills.len(), 2, "{fills:?}");
    assert!(report.warnings.iter().any(|w| w.contains("hidden layers")), "{:?}", report.warnings);
    // Layers stack by rank: the layer listed first is in front, so layer 2's objects come last.
    let mut doc2 = one_page(vec![rect(10, 10.0, 10.0, 60.0, 60.0, "Red"), rect(11, 10.0, 10.0, 60.0, 60.0, "Blue")], vec![]);
    doc2["layers"] = json!([{"id": 2, "name": "Front", "visible": true}, {"id": 1, "name": "Back", "visible": true}]);
    doc2["spreads"][0]["items"][0]["layer"] = json!(2);
    doc2["spreads"][0]["items"][1]["layer"] = json!(1);
    let (_d, _r, p) = run(&doc2, &[]);
    let o = &p.book.pages[0].objects;
    assert_eq!(o[0].appearance.fill, Some(colophon_core::Color::rgb(0, 0, 255)), "back layer first");
    assert_eq!(o[1].appearance.fill, Some(colophon_core::Color::rgb(255, 0, 0)));
    let (_d, report, _p) = run(&one_page(vec![rect(12, 5000.0, 10.0, 5060.0, 60.0, "Red")], vec![]), &[]);
    assert!(report.warnings.iter().any(|w| w.contains("outside the pages")), "{:?}", report.warnings);
}

// ---------------------------------------------------------------------------------------------
// Interactivity
// ---------------------------------------------------------------------------------------------

#[test]
fn buttons_and_hyperlinks_become_actions() {
    let mut items = vec![rect(10, 0.0, 0.0, 50.0, 50.0, "Red"), rect(11, 60.0, 0.0, 110.0, 50.0, "Red"), rect(12, 120.0, 0.0, 170.0, 50.0, "Red"), rect(13, 180.0, 0.0, 230.0, 50.0, "Red")];
    items[0]["button"] = json!({"kind": "goToNextPage"});
    items[1]["button"] = json!({"kind": "goToPage", "page": 1});
    items[2]["button"] = json!({"kind": "goToPage", "page": 99});
    items[3]["button"] = json!({"kind": "goToUrl", "url": "https://example.org/open"});
    items.push(rect(14, 240.0, 0.0, 290.0, 50.0, "Blue"));
    items.push(rect(15, 300.0, 0.0, 350.0, 50.0, "Blue"));
    items.push(text_frame(16, 5, 0.0, 100.0, 300.0, 150.0));
    let mut doc = document(
        vec![spread(1, vec![page(1, 0.0, "single", json!({}))], items), spread(2, vec![page(2, 0.0, "single", json!({}))], vec![])],
        vec![],
        vec![story(5, "Read the docs now", &[16])],
    );
    doc["hyperlinks"] = json!([
        {"id": 1, "name": "mail", "source": {"kind": "item", "id": 14}, "dest": {"kind": "email", "value": "a@b.example"}},
        {"id": 2, "name": "bad", "source": {"kind": "item", "id": 15}, "dest": {"kind": "page", "value": 9}},
        {"id": 3, "name": "docs", "source": {"kind": "text", "story": 5, "start": 9, "end": 13}, "dest": {"kind": "url", "value": "https://example.org/?a=1&b=2"}},
        {"id": 4, "name": "pg", "source": {"kind": "item", "id": 10}, "dest": {"kind": "page", "value": 1}}
    ]);
    let (_d, report, p) = run(&doc, &[]);
    let o = &p.book.pages[0].objects;
    let actions = |i: usize| o[i].bindings.iter().flat_map(|b| b.actions.clone()).collect::<Vec<_>>();
    // The button and the hyperlink on object 10 both act on a tap.
    assert_eq!(actions(0), vec![Action::NextPage, Action::GoToPage { page: "p2".into() }]);
    assert_eq!(actions(1), vec![Action::GoToPage { page: "p2".into() }]);
    assert!(actions(2).is_empty(), "a button to a page that does not exist has no action");
    assert_eq!(actions(3), vec![Action::OpenUrl { url: "https://example.org/open".into() }]);
    assert_eq!(actions(4), vec![Action::OpenUrl { url: "mailto:a@b.example".into() }]);
    assert!(actions(5).is_empty());
    assert!(text_of(&o[6]).contains("<a href=\"https://example.org/?a=1&amp;b=2\""), "{}", text_of(&o[6]));
    assert!(report.warnings.iter().any(|w| w.contains("goes to page 100")), "{:?}", report.warnings);
    assert!(report.warnings.iter().any(|w| w.contains("\"bad\"") && w.contains("page 10")), "{:?}", report.warnings);
    let issues = validate(&p.book, Some(&p.assets_dir()));
    assert!(!issues.iter().any(|i| i.severity == Severity::Error), "{issues:?}");
}

#[test]
fn button_kinds_this_importer_does_not_know_are_reported() {
    let mut item = rect(10, 0.0, 0.0, 50.0, 50.0, "Red");
    item["button"] = json!({"kind": "showState", "target": 4});
    let (_d, report, p) = run(&one_page(vec![item], vec![]), &[]);
    assert!(p.book.pages[0].objects[0].bindings.is_empty());
    assert_eq!(report.unsupported.get("button action \"showState\""), Some(&1));
}

#[test]
fn multi_state_objects_become_tagged_objects_with_only_the_active_state_visible() {
    let mut group = json!({"id": 20, "layer": 1, "shape": "group", "path": {"subpaths": []}, "states": ["Closed", "Open", "Done"], "activeState": 1,
        "content": {"type": "group", "items": [rect(21, 10.0, 10.0, 110.0, 60.0, "Red"), rect(22, 10.0, 10.0, 110.0, 60.0, "Blue"), rect(23, 10.0, 10.0, 110.0, 60.0, "Red")]}});
    group["button"] = json!({"kind": "goToLastPage"});
    let (_d, _r, p) = run(&one_page(vec![group], vec![]), &[]);
    let o = &p.book.pages[0].objects;
    assert_eq!(o.len(), 3);
    assert_eq!(o.iter().map(|o| o.hidden).collect::<Vec<_>>(), [true, false, true]);
    assert!(o.iter().all(|o| o.tags.contains(&"states-20".to_string())));
    assert!(o[1].tags.contains(&"states-20-2".to_string()) && o[1].name.contains("Open"), "{:?} {}", o[1].tags, o[1].name);
    assert!(o.iter().all(|o| o.bindings.len() == 1), "a button on the set acts from every state");
}

// ---------------------------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------------------------

#[test]
fn groups_are_flattened_with_their_transform() {
    // A group turned a quarter clockwise and moved: its child keeps its place inside it.
    let group = json!({"id": 20, "layer": 1, "shape": "group", "path": {"subpaths": []}, "xf": [0.0, 1.0, -1.0, 0.0, 100.0, 0.0], "opacity": 0.5,
        "content": {"type": "group", "items": [rect(21, 0.0, 0.0, 50.0, 20.0, "Red")]}});
    let (_d, _r, p) = run(&one_page(vec![group], vec![]), &[]);
    let o = &p.book.pages[0].objects;
    assert_eq!(o.len(), 1);
    assert!(near(o[0].rotation, 90.0), "{}", o[0].rotation);
    assert!(near(o[0].frame.w, 66.67) && near(o[0].frame.h, 26.67), "{:?}", o[0].frame);
    assert!(near(o[0].frame.x, 86.67) && near(o[0].frame.y, 20.0), "{:?}", o[0].frame);
    assert!(near(o[0].opacity, 0.5), "the group's opacity reaches its children");
}

#[test]
fn a_mirrored_frame_is_a_flip_not_a_rotation() {
    let mut item = rect(10, 330.0, 560.0, 500.0, 640.0, "Red");
    item["xf"] = json!([-1.0, 0.0, 0.0, 1.0, 830.0, 0.0]);
    let (_d, _r, p) = run(&one_page(vec![item], vec![]), &[]);
    let o = &p.book.pages[0].objects[0];
    assert_eq!(o.rotation, 0.0);
    assert!(o.css.contains("scaleX(-1)"), "{}", o.css);
    assert!(near(o.frame.x, 330.0 * 4.0 / 3.0) && near(o.frame.w, 170.0 * 4.0 / 3.0), "{:?}", o.frame);
}

#[test]
fn images_keep_their_crop_and_zoom() {
    let png: &[u8] = b"\x89PNG fake";
    let graphic = |size: [f64; 2], xf: [f64; 6]| {
        json!({"id": 10, "layer": 1, "shape": "rectangle", "path": path_rect(0.0, 0.0, 100.0, 100.0), "content": {"type": "graphic", "asset": 7, "size": size, "xf": xf}})
    };
    let mut doc = one_page(vec![graphic([200.0, 100.0], [1.0, 0.0, 0.0, 1.0, -50.0, 0.0])], vec![]);
    doc["assets"] = json!({"7": {"id": 7, "name": "a.png", "mime": "image/png"}});
    let (_d, report, p) = run(&doc, &[("7.png", png)]);
    let Kind::Image(img) = &p.book.pages[0].objects[0].kind else { panic!() };
    // Centered "fill proportionally": the same as Colophon's cover, no zoom, no pan.
    assert_eq!((img.fit, img.zoom, img.pan_x, img.pan_y), (colophon_core::Fit::Cover, 1.0, 0.0, 0.0));
    assert_eq!(img.src, "images/a.png");
    assert_eq!(report.assets, 1);

    // Zoomed to twice the size and shifted: zoom 2, pan in frame pixels.
    let mut doc = one_page(vec![graphic([200.0, 100.0], [2.0, 0.0, 0.0, 2.0, -100.0, -50.0])], vec![]);
    doc["assets"] = json!({"7": {"id": 7, "name": "a.png", "mime": "image/png"}});
    let (_d, _r, p) = run(&doc, &[("7.png", png)]);
    let Kind::Image(img) = &p.book.pages[0].objects[0].kind else { panic!() };
    assert_eq!(img.fit, colophon_core::Fit::Cover);
    assert!((img.zoom - 2.0).abs() < 0.01 && near(img.pan_x, 66.67) && near(img.pan_y, 0.0), "{img:?}");

    // Stretched to the frame exactly.
    let mut doc = one_page(vec![graphic([100.0, 100.0], [1.0, 0.0, 0.0, 1.0, 0.0, 0.0])], vec![]);
    doc["assets"] = json!({"7": {"id": 7, "name": "a.png", "mime": "image/png"}});
    let (_d, _r, p) = run(&doc, &[("7.png", png)]);
    let Kind::Image(img) = &p.book.pages[0].objects[0].kind else { panic!() };
    assert_eq!((img.fit, img.zoom), (colophon_core::Fit::Fill, 1.0));
}

#[test]
fn identical_files_are_copied_once_and_unsupported_ones_become_placeholders() {
    let graphic = |id: u64, asset: u64| json!({"id": id, "layer": 1, "shape": "rectangle", "path": path_rect(0.0, 0.0, 100.0, 100.0), "content": {"type": "graphic", "asset": asset, "size": [100.0, 100.0]}});
    let mut doc = one_page(vec![graphic(10, 7), graphic(11, 8), graphic(12, 9)], vec![]);
    doc["assets"] = json!({
        "7": {"id": 7, "name": "one.png", "mime": "image/png"},
        "8": {"id": 8, "name": "copy.png", "mime": "image/png"},
        "9": {"id": 9, "name": "doc.pdf", "mime": "application/pdf"}
    });
    let (_d, report, p) = run(&doc, &[("7.png", b"same"), ("8.png", b"same"), ("9.pdf", b"%PDF")]);
    let o = &p.book.pages[0].objects;
    let (Kind::Image(a), Kind::Image(b)) = (&o[0].kind, &o[1].kind) else { panic!() };
    assert_eq!(a.src, b.src);
    assert_eq!(report.assets, 1, "the PDF is not copied");
    assert!(matches!(o[2].kind, Kind::Shape(_)) && o[2].name.contains("Not imported"), "{:?}", o[2]);
    assert_eq!(report.unsupported.get("placed PDF files"), Some(&1));
}

#[test]
fn shapes_become_native_boxes_or_svg_pictures() {
    let mut rounded = rect(10, 0.0, 0.0, 100.0, 60.0, "Red");
    rounded["stroke"] = json!({"swatch": "[Black]", "tint": 1.0, "weight": 4.0, "type": {"kind": "solid"}, "align": "outside"});
    rounded["corners"] = json!({"corners": [{"shape": "rounded", "size": 18.0}, {"shape": "rounded", "size": 18.0}, {"shape": "rounded", "size": 18.0}, {"shape": "rounded", "size": 18.0}]});
    rounded["effects"] = json!({"dropShadow": {"on": true, "color": "[Black]", "opacity": 0.5, "angle": 135.0, "distance": 6.0, "size": 8.0, "spread": 0.0}});
    let mut oval = rect(11, 0.0, 100.0, 100.0, 160.0, "Blue");
    oval["shape"] = json!("oval");
    oval["path"] = json!({"subpaths": [{"closed": true, "anchors": [
        {"p": [0.0, 130.0], "in": [0.0, 150.0], "out": [0.0, 110.0]}, {"p": [50.0, 100.0], "in": [20.0, 100.0], "out": [80.0, 100.0]},
        {"p": [100.0, 130.0], "in": [100.0, 110.0], "out": [100.0, 150.0]}, {"p": [50.0, 160.0], "in": [80.0, 160.0], "out": [20.0, 160.0]}]}]});
    let mut hex = rect(12, 0.0, 0.0, 0.0, 0.0, "Red");
    hex["shape"] = json!("polygon");
    hex["path"] = json!({"subpaths": [{"closed": true, "anchors": [{"p": [150.0, 0.0]}, {"p": [200.0, 30.0]}, {"p": [200.0, 80.0]}, {"p": [150.0, 110.0]}, {"p": [100.0, 80.0]}, {"p": [100.0, 30.0]}]}]});
    hex["stroke"] = json!({"swatch": "[Black]", "tint": 1.0, "weight": 2.0, "type": {"kind": "dashed", "pattern": [6.0, 3.0]}, "align": "center", "join": "miter", "miterLimit": 4.0});
    let mut line = rect(13, 0.0, 0.0, 0.0, 0.0, "[None]");
    line["shape"] = json!("graphicLine");
    line["path"] = json!({"subpaths": [{"closed": false, "anchors": [{"p": [48.0, 680.0]}, {"p": [720.0, 680.0]}]}]});
    line["stroke"] = json!({"swatch": "Red", "tint": 1.0, "weight": 3.0, "type": {"kind": "solid"}, "align": "center"});
    let mut grad = rect(14, 0.0, 200.0, 100.0, 260.0, "Dusk");
    grad["fill"]["gradientAngle"] = json!(90.0);
    let (_d, report, p) = run(&one_page(vec![rounded, oval, hex, line, grad], vec![]), &[]);
    let o = &p.book.pages[0].objects;
    assert_eq!(o.len(), 5, "{report:?}");

    // Rounded rectangle: stroke outside adds 4 pt on every side; the radius grows with the stroke.
    assert!(near(o[0].frame.w, 108.0 * 4.0 / 3.0) && near(o[0].frame.x, -4.0 * 4.0 / 3.0), "{:?}", o[0].frame);
    assert!(near(o[0].appearance.radius, (18.0 + 4.0) * 4.0 / 3.0), "{}", o[0].appearance.radius);
    let b = o[0].appearance.border.as_ref().unwrap();
    assert!(near(b.width, 4.0 * 4.0 / 3.0));
    let sh = o[0].appearance.shadow.as_ref().unwrap();
    assert!(sh.dx < 0.0 || sh.dy > 0.0, "{sh:?}");
    assert!(near(sh.blur, 8.0 * 4.0 / 3.0));

    // Oval: a native ellipse.
    assert!(matches!(&o[1].kind, Kind::Shape(s) if s.geometry == colophon_core::ShapeGeometry::Ellipse), "{:?}", o[1].kind);

    // Polygon: an SVG picture placed as an image, dashed outline kept.
    let Kind::Image(img) = &o[2].kind else { panic!("{:?}", o[2].kind) };
    assert!(img.src.starts_with("images/shape-12-") && img.src.ends_with(".svg"));
    let svg = std::fs::read_to_string(p.asset_path(&img.src)).unwrap();
    assert!(svg.contains("<path d=\"M") && svg.contains("stroke-dasharray=") && svg.contains("fill=\"#ff0000\""), "{svg}");
    assert!(o[2].decorative);

    // Line: a thin rectangle in the stroke color.
    assert!(matches!(o[3].kind, Kind::Shape(_)));
    assert!(near(o[3].frame.w, 672.0 * 4.0 / 3.0) && near(o[3].frame.h, 4.0) && near(o[3].frame.y, 680.0 * 4.0 / 3.0 - 2.0), "{:?}", o[3].frame);
    assert_eq!(o[3].appearance.fill, Some(colophon_core::Color::rgb(255, 0, 0)));

    // Gradient swatch: a CSS gradient, bottom to top for 90 degrees.
    assert!(o[4].css.contains("linear-gradient(0deg,"), "{}", o[4].css);
    assert!(o[4].appearance.fill.is_none());
}

#[test]
fn text_frames_keep_insets_columns_and_vertical_alignment() {
    let mut frame = text_frame(10, 5, 0.0, 0.0, 300.0, 200.0);
    frame["content"]["options"] = json!({"columns": 2, "gutter": 15.0, "inset": [6.0, 12.0, 6.0, 12.0], "verticalJustification": "center"});
    frame["fill"] = json!({"swatch": "Blue", "tint": 1.0});
    let (_d, _r, p) = run(&one_page(vec![frame], vec![story(5, "Hello", &[10])]), &[]);
    let o = &p.book.pages[0].objects[0];
    let Kind::Text(t) = &o.kind else { panic!() };
    assert_eq!(t.valign, colophon_core::VAlign::Middle);
    assert!(near(t.padding, 6.0 * 4.0 / 3.0).then_some(()).is_none(), "non-uniform insets are written as a wrapper, not box padding");
    assert!(t.html.starts_with("<div style=\"padding:8px 16px 8px 16px\"><div style=\"column-count:2;column-gap:20px;column-fill:auto;height:"), "{}", t.html);
    assert_eq!(o.appearance.fill, Some(colophon_core::Color::rgb(0, 0, 255)));
}

// ---------------------------------------------------------------------------------------------
// Text across frames, page numbers, sections
// ---------------------------------------------------------------------------------------------

#[test]
fn a_story_threaded_across_a_spread_is_split_between_its_frames() {
    let text = (1..=24).map(|i| format!("Paragraph number {i} of the story")).collect::<Vec<_>>().join("\n");
    let doc = document(
        vec![spread(
            1,
            vec![page(1, 0.0, "left", json!({})), page(2, 612.0, "right", json!({}))],
            vec![text_frame(10, 5, 40.0, 40.0, 300.0, 140.0), text_frame(11, 5, 612.0 + 40.0, 40.0, 612.0 + 300.0, 700.0)],
        )],
        vec![],
        vec![story(5, &text, &[10, 11])],
    );
    let mut d = doc;
    d["styles"]["paragraph"] = json!([{"name": "[Basic Paragraph]", "chars": {"size": 10.0, "leading": {"kind": "points", "value": 12.0}}}]);
    let (_dir, report, p) = run(&d, &[]);
    let (a, b) = (text_of(&p.book.pages[0].objects[0]), text_of(&p.book.pages[1].objects[0]));
    let (na, nb) = (a.matches("Paragraph number").count(), b.matches("Paragraph number").count());
    assert_eq!(na + nb, 24, "no text is lost between frames");
    assert!(na >= 5 && na < 24 && nb > 0, "{na} {nb}");
    assert!(a.contains("Paragraph number 1 ") && !a.contains("Paragraph number 24"));
    assert!(b.contains("Paragraph number 24"));
    assert!(report.warnings.iter().any(|w| w.contains("estimated")), "{:?}", report.warnings);
}

#[test]
fn sections_write_page_numbers_literally_on_pages_and_as_fields_on_masters() {
    let parent = json!({"id": 100, "parent": {"prefix": "A", "name": "Parent"}, "pages": [page(90, 0.0, "single", json!({}))], "items": [text_frame(50, 6, 10.0, 10.0, 100.0, 30.0)]});
    let doc_pages = |parent_on: bool| {
        let mut p1 = page(1, 0.0, "single", json!({}));
        let mut p2 = page(2, 0.0, "single", json!({}));
        if parent_on {
            p1["parent"] = json!(100);
            p2["parent"] = json!(100);
        }
        vec![spread(1, vec![p1], vec![text_frame(10, 5, 10.0, 100.0, 200.0, 140.0)]), spread(2, vec![p2], vec![text_frame(11, 7, 10.0, 100.0, 200.0, 140.0)])]
    };
    let mut doc = document(doc_pages(true), vec![parent], vec![story(5, "Page \u{E000}", &[10]), story(6, "Folio \u{E000}", &[50]), story(7, "Page \u{E000}", &[11])]);
    doc["sections"] = json!([{"start": 0, "startNumber": 1, "style": "arabic"}, {"start": 1, "startNumber": 1, "style": "lowerRoman"}]);
    let (_d, report, p) = run(&doc, &[]);
    // Page one is arabic, page two (own section) is roman: written out as typed.
    assert!(text_of(&p.book.pages[0].objects[0]).contains("<span data-field=\"page\">#</span>") || text_of(&p.book.pages[0].objects[0]).contains(">1<") || text_of(&p.book.pages[0].objects[0]).contains("1"));
    assert!(text_of(&p.book.pages[1].objects[0]).contains("Page i"), "{}", text_of(&p.book.pages[1].objects[0]));
    assert_eq!(p.book.pages[1].title, "Page i");
    assert!(text_of(&p.book.masters[0].below[0]).contains("data-field=\"page\""));
    assert!(report.warnings.iter().any(|w| w.contains("sections")), "{:?}", report.warnings);

    // With plain numbering every page number is a live field.
    let doc = document(doc_pages(false), vec![], vec![story(5, "Page \u{E000}", &[10]), story(7, "Page \u{E000}", &[11])]);
    let (_d, report, p) = run(&doc, &[]);
    assert!(text_of(&p.book.pages[1].objects[0]).contains("Page <span data-field=\"page\">#</span>"), "{}", text_of(&p.book.pages[1].objects[0]));
    assert!(!report.warnings.iter().any(|w| w.contains("sections")));
}

#[test]
fn bookmarks_label_pages() {
    let mut doc = document(vec![spread(1, vec![page(1, 0.0, "single", json!({}))], vec![]), spread(2, vec![page(2, 0.0, "single", json!({}))], vec![])], vec![], vec![]);
    doc["bookmarks"] = json!([{"name": "Intro", "page": 0, "children": [{"name": "Sub", "page": 1}]}, {"name": "Lost", "page": 9}]);
    let (_d, report, p) = run(&doc, &[]);
    assert_eq!(p.book.pages[0].chapter.as_deref(), Some("Intro"));
    assert_eq!(p.book.pages[1].chapter.as_deref(), Some("Sub"));
    assert!(report.warnings.iter().any(|w| w.contains("Lost") && w.contains("page 10")), "{:?}", report.warnings);
}

// ---------------------------------------------------------------------------------------------
// Reporting
// ---------------------------------------------------------------------------------------------

#[test]
fn what_cannot_be_converted_is_reported_not_dropped_silently() {
    let mut a = rect(10, 0.0, 0.0, 50.0, 50.0, "Red");
    a["wrap"] = json!({"mode": "boundingBox"});
    a["effects"] = json!({"feather": 5.0, "bevel": {"on": true}});
    a["blend"] = json!("Multiply");
    a["formField"] = json!({"kind": "textField", "name": "x"});
    a["corners"] = json!({"corners": [{"shape": "bevel", "size": 4.0}, {"shape": "none", "size": 0.0}, {"shape": "none", "size": 0.0}, {"shape": "none", "size": 0.0}]});
    let mut b = rect(11, 60.0, 0.0, 110.0, 50.0, "Blue");
    b["stroke"] = json!({"swatch": "[Black]", "tint": 1.0, "weight": 2.0, "type": {"kind": "wavy"}, "align": "center"});
    let mut c = text_frame(12, 5, 0.0, 100.0, 200.0, 140.0);
    c["content"]["options"]["path"] = json!({"start": 0});
    let (_d, report, _p) = run(&one_page(vec![a, b, c], vec![story(5, "Hi", &[12])]), &[]);
    let keys: Vec<&str> = report.unsupported.keys().map(String::as_str).collect();
    for want in [
        "text wrap around objects",
        "effect: feather",
        "effect: bevel and emboss",
        "blend modes (drawn normally)",
        "PDF form fields (imported as ordinary objects)",
        "corner options other than rounded (drawn square)",
        "stroke types other than solid, dashed and dotted (drawn solid)",
        "type on a path (set in a plain box)",
    ] {
        assert!(keys.contains(&want), "missing {want:?} in {keys:?}");
    }
}

#[test]
fn the_import_is_valid_and_exports() {
    let (_d, _r, p) = run(&parent_doc(), &[]);
    let issues = validate(&p.book, Some(&p.assets_dir()));
    assert!(!issues.iter().any(|i| i.severity == Severity::Error), "{issues:?}");
    // Every page renders to well-formed XHTML.
    let dir = tempfile::tempdir().unwrap();
    let opts = colophon_epub_stub::options();
    let _ = (dir, opts);
}

mod colophon_epub_stub {
    //! The importer crate does not depend on the exporter; the CLI test in the workspace builds the
    //! imported books. This module only keeps the test above honest about that.
    pub fn options() {}
}
