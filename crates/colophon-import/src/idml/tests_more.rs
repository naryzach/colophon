//! More importer tests: smaller documents, one feature each.

use super::tests::*;
use super::*;
use colophon_core::{Action, Kind, Project, Target};
use std::io::Write;

/// A one-page document (300 x 400 pt, page at spread origin x 0) with the given page items and
/// stories. Spread y = page y - 200.
fn mini(items: &str, stories: &[(&str, String)], extra_designmap: &str) -> Vec<(String, String)> {
    let page = "<Page Self=\"uPg1\" GeometricBounds=\"0 0 400 300\" ItemTransform=\"1 0 0 1 0 -200\" Name=\"1\" AppliedMaster=\"n\" OverrideList=\"\"/>";
    mini_pages(page, items, stories, extra_designmap, &[])
}

fn mini_pages(pages: &str, items: &str, stories: &[(&str, String)], extra_designmap: &str, masters: &[(&str, String)]) -> Vec<(String, String)> {
    let ids: Vec<&str> = stories.iter().map(|s| s.0).collect();
    let master_ids: Vec<&str> = masters.iter().map(|m| m.0).collect();
    let spread = format!("{XML}<idPkg:Spread xmlns:idPkg=\"{NS}\" DOMVersion=\"10.0\"><Spread Self=\"uSp1\" PageCount=\"1\" BindingLocation=\"1\" ShowMasterItems=\"true\" ItemTransform=\"1 0 0 1 0 0\">{pages}{items}</Spread></idPkg:Spread>");
    let mut files: Vec<(String, String)> = vec![
        ("designmap.xml".into(), designmap(extra_designmap, &["uSp1"], &master_ids, &ids)),
        ("Resources/Graphic.xml".into(), format!("{XML}{}", graphic())),
        ("Resources/Styles.xml".into(), format!("{XML}{}", styles())),
        ("Spreads/Spread_uSp1.xml".into(), spread),
    ];
    for (id, body) in stories {
        files.push((format!("Stories/Story_{id}.xml"), story_xml(id, body)));
    }
    for (id, body) in masters {
        files.push((format!("MasterSpreads/MasterSpread_{id}.xml"), body.clone()));
    }
    files
}

fn import_owned(files: &[(String, String)]) -> Imported {
    let v: Vec<(&str, String)> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    import_files(&v)
}

fn frame(story: &str, extra: &str) -> String {
    item("TextFrame", "uTf", &format!("ParentStory=\"{story}\" PreviousTextFrame=\"n\" NextTextFrame=\"n\" ContentType=\"TextType\" ItemTransform=\"1 0 0 1 0 0\" {extra}"), &path(20.0, -180.0, 280.0, 0.0), "")
}

fn csr(content: &str) -> String {
    format!("<CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/$ID/[No character style]\">{content}</CharacterStyleRange>")
}

fn first_text(im: &Imported) -> String {
    let p = &im.project.book.pages[0];
    p.objects.iter().find_map(|o| if let Kind::Text(t) = &o.kind { Some(t.html.clone()) } else { None }).expect("a text object")
}

#[test]
fn tables_become_html_tables_with_spans_widths_and_fills() {
    let table = "<Table Self=\"uTb\" HeaderRowCount=\"1\" FooterRowCount=\"0\" BodyRowCount=\"1\" ColumnCount=\"2\">\
<Row Self=\"uTbR0\" Name=\"0\" SingleRowHeight=\"20\"/><Row Self=\"uTbR1\" Name=\"1\" SingleRowHeight=\"30\"/>\
<Column Self=\"uTbC0\" Name=\"0\" SingleColumnWidth=\"60\"/><Column Self=\"uTbC1\" Name=\"1\" SingleColumnWidth=\"90\"/>\
<Cell Self=\"uc0\" Name=\"0:0\" RowSpan=\"1\" ColumnSpan=\"1\" FillColor=\"Color/u2\" TopEdgeStrokeWeight=\"1\" TopEdgeStrokeColor=\"Color/Black\"><ParagraphStyleRange AppliedParagraphStyle=\"ParagraphStyle/Body\">CELL_A</ParagraphStyleRange></Cell>\
<Cell Self=\"uc1\" Name=\"1:0\" RowSpan=\"1\" ColumnSpan=\"1\"><ParagraphStyleRange AppliedParagraphStyle=\"ParagraphStyle/Body\">CELL_B</ParagraphStyleRange></Cell>\
<Cell Self=\"uc2\" Name=\"0:1\" RowSpan=\"1\" ColumnSpan=\"2\"><ParagraphStyleRange AppliedParagraphStyle=\"ParagraphStyle/Body\">CELL_C</ParagraphStyleRange></Cell></Table>";
    let cell = |t: &str| csr(&format!("<Content>{t}</Content>"));
    let table = table.replace("CELL_A", &cell("Nucleus")).replace("CELL_B", &cell("Function")).replace("CELL_C", &cell("Spans both columns"));
    // The table sits inside a character range, followed by the paragraph's `Br`.
    let body = format!("{}{}", psr("Body", &format!("{table}<Br/>")), psr("Body", "<Content>After the table</Content><Br/>"));
    let im = import_owned(&mini(&frame("uS1", ""), &[("uS1", body)], ""));
    let h = first_text(&im);
    assert!(h.contains("<table") && h.contains("table-layout:fixed;width:200px;margin:0;break-inside:avoid"), "{h}");
    // Columns 60 and 90 pt = 80 and 120 px.
    assert!(h.contains("<col style=\"width:80px\"/><col style=\"width:120px\"/>"), "{h}");
    assert!(h.contains("Nucleus") && h.contains("Function") && h.contains("Spans both columns"), "{h}");
    assert!(h.contains("colspan=\"2\""), "{h}");
    // Fill from a swatch and a top border from the cell.
    assert!(h.contains("background-color:#00aeef") && h.contains("border-top:1.33px solid #000000"), "{h}");
    assert!(h.contains("After the table"), "{h}");
}

#[test]
fn footnotes_and_numbered_lists() {
    let note = format!("<Footnote Self=\"uFn\">{}</Footnote>", psr("Body", "<Content><?ACE 4?> Cranial nerve III.</Content><Br/>"));
    let body = [
        psr("Body", &format!("<Content>Oculomotor</Content>{}<Content> nerve.</Content><Br/>", note)),
        psr("Num", "<Content>First</Content><Br/><Content>Second</Content><Br/><Content>Third</Content><Br/>"),
        psr("Body", "<Content>Interruption</Content><Br/>"),
        psr("Num", "<Content>Again first</Content><Br/>"),
    ]
    .concat();
    let mut files = mini(&frame("uS1", ""), &[("uS1", body)], "");
    for (n, b) in &mut files {
        if n == "Resources/Styles.xml" {
            *b = b.replace("</RootParagraphStyleGroup>", "<ParagraphStyle Self=\"ParagraphStyle/Num\" Name=\"Num\" LeftIndent=\"20\" FirstLineIndent=\"-20\" BulletsAndNumberingListType=\"NumberedList\" NumberingExpression=\"^#.^t\"><Properties><BasedOn type=\"object\">ParagraphStyle/Body</BasedOn><NumberingFormat type=\"string\">1, 2, 3, 4...</NumberingFormat></Properties></ParagraphStyle></RootParagraphStyleGroup>");
        }
    }
    let im = import_owned(&files);
    let h = first_text(&im);
    // The reference is a superscript number; the note text follows under a rule.
    assert!(h.contains("Oculomotor<span style=\"vertical-align:super;font-size:70%\">1</span> nerve."), "{h}");
    assert!(h.contains("border-top:1px solid #888") && h.contains("Cranial nerve III."), "{h}");
    for n in ["1.", "2.", "3."] {
        assert!(h.contains(&format!(">{n}</span>")), "missing {n}: {h}");
    }
    assert!(h.contains(">1.</span>Again first"), "numbering restarts after an interruption: {h}");
}

#[test]
fn anchored_pictures_become_inline_images() {
    let rect = format!(
        "<Rectangle Self=\"uAn\" ItemTransform=\"1 0 0 1 0 0\">{}<Image Self=\"uAi\" ItemTransform=\"1 0 0 1 0 0\"><Properties><GraphicBounds Left=\"0\" Top=\"0\" Right=\"40\" Bottom=\"30\"/><Contents><![CDATA[{}]]></Contents></Properties><Link Self=\"uAk\" LinkResourceURI=\"file:/C:/x/fig.png\"/></Image></Rectangle>",
        path(0.0, 0.0, 40.0, 30.0),
        b64(&png(40, 30))
    );
    let body = psr("Body", &format!("<Content>See </Content>{rect}<Content> here.</Content><Br/>"));
    let im = import_owned(&mini(&frame("uS1", ""), &[("uS1", body)], ""));
    let h = first_text(&im);
    assert!(h.contains("<img src=\"assets/images/fig.png\" alt=\"\" style=\"width:53.33px;height:40px;"), "{h}");
    assert!(im.project.asset_path("images/fig.png").is_file());
    let issues = colophon_core::validate(&im.project.book, Some(&im.project.assets_dir()));
    assert!(issues.iter().all(|i| i.severity != colophon_core::Severity::Error), "{issues:?}");
}

#[test]
fn page_items_can_be_hyperlink_sources_either_way_designmap_records_them() {
    let a = item("Rectangle", "uRA", "FillColor=\"Color/u1\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(10.0, -190.0, 60.0, -150.0), "<HyperlinkPageItemSource Self=\"HyperlinkPageItemSource/uPS1\" Name=\"A\" Hidden=\"false\"/>");
    let b = item("Rectangle", "uRB", "FillColor=\"Color/u2\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(80.0, -190.0, 130.0, -150.0), "");
    let extra = [
        "<HyperlinkURLDestination Self=\"HyperlinkURLDestination/https%3a//example.org/a\" Name=\"a\" DestinationURL=\"https://example.org/a\" Hidden=\"false\"/>",
        "<HyperlinkPageDestination Self=\"HyperlinkPageDestination/uPD1\" Name=\"p1\" DestinationPage=\"Page/uPg1\" Hidden=\"false\"/>",
        "<HyperlinkPageItemSource Self=\"HyperlinkPageItemSource/uPS2\" Name=\"B\" Hidden=\"false\"><Properties><SourcePageItem type=\"object\">Rectangle/uRB</SourcePageItem></Properties></HyperlinkPageItemSource>",
        "<Hyperlink Self=\"uHa\" Name=\"a\" Source=\"HyperlinkPageItemSource/uPS1\" Visible=\"false\" Hidden=\"false\"><Properties><Destination type=\"object\">HyperlinkURLDestination/https%3a//example.org/a</Destination></Properties></Hyperlink>",
        "<Hyperlink Self=\"uHb\" Name=\"b\" Source=\"HyperlinkPageItemSource/uPS2\" Visible=\"false\" Hidden=\"false\"><Properties><Destination type=\"object\">HyperlinkPageDestination/uPD1</Destination></Properties></Hyperlink>",
    ]
    .concat();
    let im = import_owned(&mini(&format!("{a}{b}"), &[], &extra));
    let objs = &im.project.book.pages[0].objects;
    let acts: Vec<Vec<&Action>> = objs.iter().map(|o| o.bindings.iter().flat_map(|b| &b.actions).collect()).collect();
    assert!(matches!(acts[0].as_slice(), [Action::OpenUrl { url }] if url == "https://example.org/a"), "{acts:?}");
    assert!(matches!(acts[1].as_slice(), [Action::GoToPage { page }] if page == "p1"), "{acts:?}");
}

#[test]
fn paragraph_rules_become_borders_that_hug_the_text() {
    let body = psr("Kicker", "<Content>FEATURE</Content><Br/>");
    let mut files = mini(&frame("uS1", ""), &[("uS1", body)], "");
    for (n, b) in &mut files {
        if n == "Resources/Styles.xml" {
            *b = b.replace("</RootParagraphStyleGroup>", "<ParagraphStyle Self=\"ParagraphStyle/Kicker\" Name=\"Kicker\" PointSize=\"9\" RuleBelow=\"true\" RuleBelowLineWeight=\"1.5\" RuleBelowWidth=\"TextWidth\" RuleBelowOffset=\"5\"><Properties><BasedOn type=\"object\">ParagraphStyle/$ID/NormalParagraphStyle</BasedOn><RuleBelowColor type=\"string\">Color/u1</RuleBelowColor></Properties></ParagraphStyle></RootParagraphStyleGroup>");
        }
    }
    let h = first_text(&import_owned(&files));
    assert!(h.contains("border-bottom:2px solid #ed1c24;padding-bottom:3.07px;width:fit-content;"), "{h}");
}

#[test]
fn skewed_and_mirrored_rectangles_stay_exact_as_svg() {
    let skew = item("Rectangle", "uSk", "FillColor=\"Color/u1\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0.5 1 100 0\"", &path(20.0, -150.0, 60.0, -120.0), "");
    let mirror = item("Rectangle", "uMi", "FillColor=\"Color/u2\" StrokeColor=\"Swatch/None\" ItemTransform=\"-1 0 0 1 200 0\"", &path(20.0, -100.0, 60.0, -80.0), "");
    let im = import_owned(&mini(&format!("{skew}{mirror}"), &[], ""));
    let objs = &im.project.book.pages[0].objects;
    assert!(objs.iter().all(|o| matches!(o.kind, Kind::Html(_))), "{:?}", objs.iter().map(|o| o.kind.label()).collect::<Vec<_>>());
    // Skew x' = x + 0.5 y + 100: the top edge (y = -150) shifts by -75 pt, so the left-most x is 20 - 75 + 100 = 45 pt.
    let Kind::Html(h) = &objs[0].kind else { unreachable!() };
    assert!(h.html.contains("Z\""), "{}", h.html);
    assert!(near(objs[0].frame.x + 1.0, 45.0 * 4.0 / 3.0), "{:?}", objs[0].frame);
    // Mirrored rectangle: x' = 200 - x, so it spans 140..180 pt.
    assert!(near(objs[1].frame.x + 1.0, 140.0 * 4.0 / 3.0) && near(objs[1].frame.w - 2.0, 40.0 * 4.0 / 3.0), "{:?}", objs[1].frame);
}

#[test]
fn master_items_overridden_on_a_page_are_left_out_of_that_pages_master() {
    let master = spread_xml(
        "MasterSpread",
        "uM1",
        "Name=\"A-Master\" ShowMasterItems=\"true\" PageCount=\"1\" ItemTransform=\"1 0 0 1 0 0\"",
        &[("uM1R", "A", "1 0 0 1 0 -200", "n")],
        &item("Rectangle", "uMr", "FillColor=\"Color/u1\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(10.0, 150.0, 60.0, 190.0), ""),
    );
    let pages = "<Page Self=\"uPg1\" GeometricBounds=\"0 0 400 300\" ItemTransform=\"1 0 0 1 0 -200\" Name=\"1\" AppliedMaster=\"uM1\" OverrideList=\"\"/>";
    let files = mini_pages(pages, "", &[], "", &[("uM1", master.clone())]);
    let im = import_owned(&files);
    assert_eq!(im.project.book.masters.len(), 1);
    assert_eq!(im.project.book.masters[0].below.len(), 1);
    // Same master, but the page has overridden the master's rectangle.
    let pages = "<Page Self=\"uPg1\" GeometricBounds=\"0 0 400 300\" ItemTransform=\"1 0 0 1 0 -200\" Name=\"1\" AppliedMaster=\"MasterSpread/uM1\" OverrideList=\"uMr\"/>";
    let local = item("Rectangle", "uLoc", "FillColor=\"Color/u2\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(10.0, 150.0, 60.0, 190.0), "");
    let files = mini_pages(pages, &local, &[], "", &[("uM1", master)]);
    let im = import_owned(&files);
    let m = &im.project.book.masters[0];
    assert!(m.below.is_empty(), "the overridden rectangle must not show twice");
    assert!(m.name.ends_with("(overrides)"), "{}", m.name);
    assert_eq!(im.project.book.pages[0].objects.len(), 1);
}

#[test]
fn text_frames_keep_columns_vertical_alignment_and_fills() {
    let kids = "<TextFramePreference TextColumnCount=\"2\" TextColumnGutter=\"15\" VerticalJustification=\"CenterAlign\"/>";
    let f = item("TextFrame", "uTf", "ParentStory=\"uS1\" PreviousTextFrame=\"n\" NextTextFrame=\"n\" FillColor=\"Tint/u4\" StrokeColor=\"Color/Black\" StrokeWeight=\"1\" TopLeftCornerOption=\"RoundedCorner\" TopLeftCornerRadius=\"6\" TopRightCornerOption=\"RoundedCorner\" TopRightCornerRadius=\"6\" BottomLeftCornerOption=\"RoundedCorner\" BottomLeftCornerRadius=\"6\" BottomRightCornerOption=\"RoundedCorner\" BottomRightCornerRadius=\"6\" ItemTransform=\"1 0 0 1 0 0\"", &path(20.0, -180.0, 280.0, 0.0), kids);
    let im = import_owned(&mini(&f, &[("uS1", psr("Body", "<Content>Hello</Content><Br/>"))], ""));
    let o = &im.project.book.pages[0].objects[0];
    let Kind::Text(t) = &o.kind else { panic!() };
    assert_eq!(t.columns, 2);
    assert!(near(t.column_gap, 20.0));
    assert_eq!(t.valign, colophon_core::VAlign::Middle);
    assert!(near(o.appearance.radius, 8.0 + 0.667), "{}", o.appearance.radius);
    // 50 % tint of cyan.
    assert_eq!(o.appearance.fill, Some(colophon_core::Color::rgb(128, 215, 247)));
    assert!(o.appearance.border.is_some());
}

#[test]
fn linked_pictures_are_found_in_the_package_next_to_it_or_at_their_original_path() {
    let pic = |id: &str, uri: &str| {
        item("Rectangle", id, "ContentType=\"GraphicType\" FillColor=\"Swatch/None\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(10.0, -190.0, 110.0, -115.0), &format!("<Image Self=\"{id}i\" ItemTransform=\"1 0 0 1 10 -190\"><Properties><GraphicBounds Left=\"0\" Top=\"0\" Right=\"100\" Bottom=\"75\"/></Properties><Link Self=\"{id}k\" LinkResourceURI=\"{uri}\"/></Image>"))
    };
    let items = format!("{}{}", pic("uA", "file:///Users/me/Pictures/in-package.png"), pic("uB", "file:///Users/me/Pictures/beside.png"));
    let mut files = mini(&items, &[], "");
    let dir = tempfile::tempdir().unwrap();
    // `Links/in-package.png` inside the zip: written with the package builder below.
    let beside = dir.path().join("Links");
    std::fs::create_dir_all(&beside).unwrap();
    std::fs::write(beside.join("beside.png"), png(10, 10)).unwrap();
    let src = dir.path().join("doc.idml");
    {
        use zip::write::{SimpleFileOptions, ZipWriter};
        let mut zw = ZipWriter::new(std::fs::File::create(&src).unwrap());
        let opt = SimpleFileOptions::default();
        for (n, b) in files.drain(..) {
            zw.start_file(n, opt).unwrap();
            zw.write_all(b.as_bytes()).unwrap();
        }
        zw.start_file("Links/in-package.png", opt).unwrap();
        zw.write_all(&png(20, 15)).unwrap();
        zw.finish().unwrap();
    }
    let dest = dir.path().join("out.colophon");
    let report = import(&src, &dest).unwrap();
    let book = Project::open(&dest).unwrap().book;
    assert_eq!(report.assets, 2, "{:?}", report.warnings);
    let srcs: Vec<String> = book.pages[0].objects.iter().filter_map(|o| if let Kind::Image(i) = &o.kind { Some(i.src.clone()) } else { None }).collect();
    assert_eq!(srcs, vec!["images/in-package.png".to_string(), "images/beside.png".to_string()]);
}

#[test]
fn placed_movies_become_media_objects_and_missing_ones_a_placeholder() {
    let movie = |id: &str, uri: &str| {
        item("Rectangle", id, "ContentType=\"Unassigned\" FillColor=\"Swatch/None\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(10.0, -190.0, 110.0, -115.0), &format!("<Movie Self=\"{id}m\"><Link Self=\"{id}k\" LinkResourceURI=\"{uri}\"/></Movie>"))
    };
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("doc.idml");
    {
        use zip::write::{SimpleFileOptions, ZipWriter};
        let mut zw = ZipWriter::new(std::fs::File::create(&src).unwrap());
        let opt = SimpleFileOptions::default();
        for (n, b) in mini(&format!("{}{}", movie("uV", "file:/C:/clips/dissection.mp4"), movie("uW", "file:/C:/clips/gone.mp4")), &[], "") {
            zw.start_file(n, opt).unwrap();
            zw.write_all(b.as_bytes()).unwrap();
        }
        zw.start_file("Links/dissection.mp4", opt).unwrap();
        zw.write_all(b"not really a video").unwrap();
        zw.finish().unwrap();
    }
    let dest = dir.path().join("out.colophon");
    let report = import(&src, &dest).unwrap();
    let objs = Project::open(&dest).unwrap().book.pages[0].objects.clone();
    assert!(matches!(&objs[0].kind, Kind::Media(m) if m.src == "media/dissection.mp4" && m.controls));
    assert!(matches!(&objs[1].kind, Kind::Text(t) if t.html.contains("Media missing")));
    assert!(report.warnings.iter().any(|w| w.contains("gone.mp4")), "{:?}", report.warnings);
}

#[test]
fn tiff_pictures_are_converted_to_png() {
    let mut tiff = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(8, 6, image::Rgb([200, 40, 40])).write_to(&mut tiff, image::ImageFormat::Tiff).unwrap();
    let pic = item("Rectangle", "uT", "ContentType=\"GraphicType\" FillColor=\"Swatch/None\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(10.0, -190.0, 110.0, -115.0), &format!("<Image Self=\"uTi\" ItemTransform=\"1 0 0 1 10 -190\"><Properties><GraphicBounds Left=\"0\" Top=\"0\" Right=\"8\" Bottom=\"6\"/><Contents><![CDATA[{}]]></Contents></Properties><Link Self=\"uTk\" LinkResourceURI=\"file:/C:/scans/plate%201.tif\"/></Image>", b64(&tiff.into_inner())));
    let im = import_owned(&mini(&pic, &[], ""));
    let Kind::Image(i) = &im.project.book.pages[0].objects[0].kind else { panic!("{:?}", im.report.warnings) };
    assert_eq!(i.src, "images/plate-1.png");
    assert_eq!(colophon_core::assets::image_size(&im.project.asset_path(&i.src)), Some((8, 6)));
}

#[test]
fn pictures_a_book_cannot_show_are_replaced_by_a_placeholder_that_says_why() {
    let pic = item("Rectangle", "uP", "ContentType=\"GraphicType\" FillColor=\"Swatch/None\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(10.0, -190.0, 110.0, -115.0), &format!("<Image Self=\"uPi\" ItemTransform=\"1 0 0 1 10 -190\"><Properties><GraphicBounds Left=\"0\" Top=\"0\" Right=\"100\" Bottom=\"75\"/><Contents><![CDATA[{}]]></Contents></Properties><Link Self=\"uPk\" LinkResourceURI=\"file:/C:/x/layout.psd\"/></Image>", b64(b"8BPS\x00\x01 not really a psd")));
    let im = import_owned(&mini(&pic, &[], ""));
    assert!(im.report.warnings.iter().any(|w| w.contains("layout.psd") && w.contains("PSD")), "{:?}", im.report.warnings);
    assert!(matches!(&im.project.book.pages[0].objects[0].kind, Kind::Text(_)));
}

#[test]
fn show_hide_buttons_target_groups_through_their_tag() {
    let g = format!(
        "<Group Self=\"uGp\" Name=\"Answer\" ItemLayer=\"uL1\" Visible=\"false\" ItemTransform=\"1 0 0 1 0 0\">{}</Group>",
        item("Rectangle", "uGi", "FillColor=\"Color/u1\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(10.0, -100.0, 60.0, -60.0), "")
    );
    let btn = item(
        "Button",
        "uBt",
        "Name=\"Reveal\" ItemTransform=\"1 0 0 1 0 0\"",
        &path(10.0, -190.0, 90.0, -160.0),
        "<ShowHideFieldsBehavior Self=\"uSh\" Enabled=\"true\" BehaviorEvent=\"MouseUp\"><Properties><FieldsToToggle type=\"list\"><ListItem type=\"object\">Group/uGp</ListItem></FieldsToToggle></Properties></ShowHideFieldsBehavior><GotoNextPageBehavior Self=\"uNp\" Enabled=\"true\" BehaviorEvent=\"MouseUp\"/><AnimationBehavior Self=\"uAb\" Enabled=\"true\" BehaviorEvent=\"MouseUp\"/>",
    );
    let im = import_owned(&mini(&format!("{g}{btn}"), &[], ""));
    let objs = &im.project.book.pages[0].objects;
    let b = objs.iter().find(|o| o.name == "Reveal").unwrap();
    let acts: Vec<&Action> = b.bindings.iter().flat_map(|b| &b.actions).collect();
    assert!(matches!(acts.as_slice(), [Action::Toggle { targets, .. }, Action::NextPage] if targets == &[Target::Tag("group-answer".into())]), "{acts:?}");
    assert!(objs.iter().any(|o| o.hidden && o.tags == vec!["group-answer".to_string()]));
    assert!(im.report.unsupported.keys().any(|k| k.contains("button action Animation")), "{:?}", im.report.unsupported);
}

#[test]
fn unreadable_swatches_and_missing_stories_become_warnings_not_failures() {
    let r = item("Rectangle", "uR", "FillColor=\"Color/DoesNotExist\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(10.0, -190.0, 60.0, -150.0), "");
    let f = frame("uGone", "");
    let im = import_owned(&mini(&format!("{r}{f}"), &[], ""));
    assert!(im.report.warnings.iter().any(|w| w.contains("Color/DoesNotExist") || w.contains("could not be read")), "{:?}", im.report.warnings);
    // An unlinked frame whose story file is absent has nothing to show and is dropped.
    assert_eq!(im.project.book.pages[0].objects.len(), 1);
}

#[test]
fn objects_on_the_pasteboard_are_counted_and_left_out() {
    let off = item("Rectangle", "uOff", "FillColor=\"Color/u1\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(400.0, -100.0, 450.0, -60.0), "");
    let on = item("Rectangle", "uOn", "FillColor=\"Color/u1\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(10.0, -100.0, 60.0, -60.0), "");
    let im = import_owned(&mini(&format!("{off}{on}"), &[], ""));
    assert_eq!(im.project.book.pages[0].objects.len(), 1);
    assert!(im.report.warnings.iter().any(|w| w.contains("pasteboard")), "{:?}", im.report.warnings);
}

#[test]
#[ignore = "writes the sample package to $COLOPHON_IDML_SAMPLE_OUT for manual inspection"]
fn write_sample_package() {
    if let Ok(out) = std::env::var("COLOPHON_IDML_SAMPLE_OUT") {
        std::fs::write(out, zip_of(&sample_files())).unwrap();
    }
}

#[test]
fn a_missing_link_falls_back_to_the_previews_the_indd_converter_provides() {
    let files = sample_files();
    let bytes = zip_of(&files);
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out.colophon");
    let report = import_bytes(bytes, None, "From INDD", vec![(vec!["uI2".to_string()], png(70, 40))], &dest).unwrap();
    let book = Project::open(&dest).unwrap().book;
    let imgs: Vec<&str> = book.pages[0].objects.iter().filter_map(|o| if let Kind::Image(i) = &o.kind { Some(i.src.as_str()) } else { None }).collect();
    assert!(imgs.contains(&"images/lost-figure-preview.png"), "{imgs:?}");
    assert!(report.warnings.iter().any(|w| w.contains("lost figure.psd") && w.contains("preview")), "{:?}", report.warnings);
    assert!(!book.pages[0].objects.iter().any(|o| matches!(&o.kind, Kind::Text(t) if t.html.contains("Picture missing"))));
}
