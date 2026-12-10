//! Tests for the IDML importer. The packages are built here from the shapes of real InDesign
//! output (element and attribute names follow the IDML specification and files written by
//! InDesign and by DesignCraft); none comes from a real InDesign export.

use super::*;
use colophon_core::{Kind, Project};
use std::io::Write;
use tempfile::TempDir;

pub(crate) const NS: &str = "http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging";
pub(crate) const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";

// ---------------------------------------------------------------------------------------
// Builders
// ---------------------------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for b in data {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// A solid gray RGB PNG, built by hand (stored deflate blocks).
pub(crate) fn png(w: u32, h: u32) -> Vec<u8> {
    let mut raw = vec![];
    for _ in 0..h {
        raw.push(0);
        raw.extend(std::iter::repeat_n(0x80u8, (w * 3) as usize));
    }
    let mut z = vec![0x78, 0x01];
    z.push(1);
    z.extend((raw.len() as u16).to_le_bytes());
    z.extend((!(raw.len() as u16)).to_le_bytes());
    z.extend(&raw);
    let (mut a, mut b) = (1u32, 0u32);
    for x in &raw {
        a = (a + u32::from(*x)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let chunk = |kind: &[u8; 4], body: &[u8]| {
        let mut c = vec![];
        c.extend((body.len() as u32).to_be_bytes());
        c.extend(kind);
        c.extend(body);
        let mut crc_in = kind.to_vec();
        crc_in.extend(body);
        c.extend(crc32(&crc_in).to_be_bytes());
        c
    };
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = vec![];
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    out.extend(chunk(b"IHDR", &ihdr));
    out.extend(chunk(b"IDAT", &z));
    out.extend(chunk(b"IEND", &[]));
    out
}

pub(crate) fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

pub(crate) fn zip_of(files: &[(&str, String)]) -> Vec<u8> {
    use zip::write::{SimpleFileOptions, ZipWriter};
    let mut zw = ZipWriter::new(std::io::Cursor::new(vec![]));
    let opt = SimpleFileOptions::default();
    zw.start_file("mimetype", opt.compression_method(zip::CompressionMethod::Stored)).unwrap();
    zw.write_all(b"application/vnd.adobe.indesign-idml-package").unwrap();
    for (name, body) in files {
        zw.start_file(*name, opt).unwrap();
        zw.write_all(body.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

/// Four-anchor rectangle path (top-left, bottom-left, bottom-right, top-right).
pub(crate) fn path(l: f64, t: f64, r: f64, b: f64) -> String {
    let pt = |x: f64, y: f64| format!("<PathPointType Anchor=\"{x} {y}\" LeftDirection=\"{x} {y}\" RightDirection=\"{x} {y}\"/>");
    format!("<Properties><PathGeometry><GeometryPathType PathOpen=\"false\"><PathPointArray>{}{}{}{}</PathPointArray></GeometryPathType></PathGeometry></Properties>", pt(l, t), pt(l, b), pt(r, b), pt(r, t))
}

pub(crate) fn item(tag: &str, id: &str, attrs: &str, geometry: &str, children: &str) -> String {
    format!("<{tag} Self=\"{id}\" ItemLayer=\"uL1\" Visible=\"true\" Locked=\"false\" {attrs}>{geometry}{children}</{tag}>")
}

pub(crate) fn spread_xml(root: &str, id: &str, attrs: &str, pages: &[(&str, &str, &str, &str)], items: &str) -> String {
    let pages: String = pages
        .iter()
        .map(|(self_id, name, transform, master)| format!("<Page Self=\"{self_id}\" GeometricBounds=\"0 0 400 300\" ItemTransform=\"{transform}\" Name=\"{name}\" AppliedMaster=\"{master}\" OverrideList=\"\"/>"))
        .collect();
    format!("{XML}<idPkg:{root} xmlns:idPkg=\"{NS}\" DOMVersion=\"10.0\"><{root} Self=\"{id}\" {attrs}>{pages}{items}</{root}></idPkg:{root}>")
}

pub(crate) fn story_xml(id: &str, body: &str) -> String {
    format!("{XML}<idPkg:Story xmlns:idPkg=\"{NS}\" DOMVersion=\"10.0\"><Story Self=\"{id}\" AppliedTOCStyle=\"n\" TrackChanges=\"false\" StoryTitle=\"$ID/\"><StoryPreference OpticalMarginAlignment=\"false\"/>{body}</Story></idPkg:Story>")
}

pub(crate) fn psr(style: &str, content: &str) -> String {
    format!("<ParagraphStyleRange AppliedParagraphStyle=\"ParagraphStyle/{style}\"><CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/$ID/[No character style]\">{content}</CharacterStyleRange></ParagraphStyleRange>")
}

const GRAPHIC_XML: &str = r##"<idPkg:Graphic xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="10.0">
<Color Self="Color/Black" Name="Black" Model="Process" Space="CMYK" ColorValue="0 0 0 100"/>
<Color Self="Color/Paper" Name="Paper" Model="Process" Space="CMYK" ColorValue="0 0 0 0"/>
<Color Self="Color/u1" Name="Red" Model="Process" Space="CMYK" ColorValue="0 100 100 0"/>
<Color Self="Color/u2" Name="Cyan" Model="Process" Space="CMYK" ColorValue="100 0 0 0"/>
<Color Self="Color/Brand" Name="Brand" Model="Process" Space="RGB" ColorValue="1 164 189"/>
<Gradient Self="Gradient/u3" Name="Fade" Type="Linear"><GradientStop Self="s1" StopColor="Color/u1" Location="0"/><GradientStop Self="s2" StopColor="Color/u2" Location="100" Midpoint="50"/></Gradient>
<Tint Self="Tint/u4" Name="Half cyan" BaseColor="Color/u2" TintValue="50"/>
<Swatch Self="Swatch/None" Name="None"/>
</idPkg:Graphic>"##;

const STYLES_XML: &str = r##"<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="10.0">
<RootCharacterStyleGroup Self="u65">
 <CharacterStyle Self="CharacterStyle/$ID/[No character style]" Name="$ID/[No character style]"/>
 <CharacterStyle Self="CharacterStyle/Emphasis" Name="Emphasis" FontStyle="Italic"/>
 <CharacterStyle Self="CharacterStyle/Hyperlink" Name="Hyperlink" FillColor="Color/u2" Underline="true"/>
</RootCharacterStyleGroup>
<RootParagraphStyleGroup Self="u64">
 <ParagraphStyle Self="ParagraphStyle/$ID/[No paragraph style]" Name="$ID/[No paragraph style]" PointSize="12" FillColor="Color/Black" Justification="LeftAlign" AutoLeading="120" FontStyle="Regular">
  <Properties><Leading type="enumeration">Auto</Leading><AppliedFont type="string">Minion Pro</AppliedFont></Properties>
 </ParagraphStyle>
 <ParagraphStyle Self="ParagraphStyle/$ID/NormalParagraphStyle" Name="$ID/NormalParagraphStyle"><Properties><BasedOn type="object">ParagraphStyle/$ID/[No paragraph style]</BasedOn></Properties></ParagraphStyle>
 <ParagraphStyle Self="ParagraphStyle/Body" Name="Body" SpaceAfter="6" Justification="FullyJustified"><Properties><BasedOn type="object">ParagraphStyle/$ID/NormalParagraphStyle</BasedOn></Properties></ParagraphStyle>
 <ParagraphStyle Self="ParagraphStyle/Heading%201" Name="Heading 1" PointSize="24" FontStyle="Bold" SpaceAfter="12" FillColor="Color/u1"><Properties><BasedOn type="object">ParagraphStyle/$ID/NormalParagraphStyle</BasedOn><Leading type="unit">28</Leading></Properties></ParagraphStyle>
 <ParagraphStyle Self="ParagraphStyle/Bullet" Name="Bullet" LeftIndent="18" FirstLineIndent="-18" BulletsAndNumberingListType="BulletList"><Properties><BasedOn type="object">ParagraphStyle/Body</BasedOn><BulletChar BulletCharacterType="UnicodeOnly" BulletCharacterValue="8226"/></Properties></ParagraphStyle>
 <ParagraphStyle Self="ParagraphStyle/Folio" Name="Folio" PointSize="9" Justification="RightAlign"><Properties><BasedOn type="object">ParagraphStyle/$ID/NormalParagraphStyle</BasedOn></Properties></ParagraphStyle>
</RootParagraphStyleGroup>
<RootObjectStyleGroup Self="u75"><ObjectStyle Self="ObjectStyle/$ID/[None]" Name="$ID/[None]" FillColor="Swatch/None" StrokeWeight="0" StrokeColor="Swatch/None"/>
<ObjectStyle Self="ObjectStyle/$ID/[Normal Graphics Frame]" Name="[Normal Graphics Frame]" FillColor="Swatch/None" StrokeColor="Color/Black" StrokeWeight="1"><Properties><BasedOn type="object">ObjectStyle/$ID/[None]</BasedOn></Properties></ObjectStyle>
<ObjectStyle Self="ObjectStyle/$ID/[Normal Text Frame]" Name="[Normal Text Frame]" FillColor="Swatch/None" StrokeColor="Swatch/None" StrokeWeight="0"><Properties><BasedOn type="object">ObjectStyle/$ID/[None]</BasedOn></Properties></ObjectStyle>
</RootObjectStyleGroup>
</idPkg:Styles>"##;

pub(crate) fn graphic() -> &'static str {
    GRAPHIC_XML
}

pub(crate) fn styles() -> &'static str {
    STYLES_XML
}

pub(crate) fn designmap(extra: &str, spreads: &[&str], masters: &[&str], stories: &[&str]) -> String {
    let spreads: String = spreads.iter().map(|s| format!("<idPkg:Spread src=\"Spreads/Spread_{s}.xml\"/>")).collect();
    let masters: String = masters.iter().map(|s| format!("<idPkg:MasterSpread src=\"MasterSpreads/MasterSpread_{s}.xml\"/>")).collect();
    let stories: String = stories.iter().map(|s| format!("<idPkg:Story src=\"Stories/Story_{s}.xml\"/>")).collect();
    format!(
        "{XML}<Document xmlns:idPkg=\"{NS}\" DOMVersion=\"10.0\" Self=\"d\" StoryList=\"{}\" Name=\"Field Guide.indd\"><idPkg:Graphic src=\"Resources/Graphic.xml\"/><idPkg:Fonts src=\"Resources/Fonts.xml\"/><idPkg:Styles src=\"Resources/Styles.xml\"/><idPkg:Preferences src=\"Resources/Preferences.xml\"/><Layer Self=\"uL1\" Name=\"Layer 1\" Visible=\"true\" Locked=\"false\"/><Layer Self=\"uL2\" Name=\"Notes\" Visible=\"false\" Locked=\"false\"/>{masters}{spreads}{stories}{extra}</Document>",
        stories.len()
    )
}

/// The reference document: one master, three pages (one alone, then a facing pair).
pub(crate) fn sample_files() -> Vec<(&'static str, String)> {
    let long_text = (0..260).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ");
    // Page 1 (right side, spread x = page x). Spread y = page y - 200.
    let p1_items = [
        // A red rectangle with a 2 pt black stroke.
        item("Rectangle", "uR1", "ContentType=\"GraphicType\" FillColor=\"Color/u1\" StrokeColor=\"Color/Black\" StrokeWeight=\"2\" ItemTransform=\"1 0 0 1 0 0\"", &path(30.0, -160.0, 130.0, -100.0), ""),
        // An ellipse with a gradient and a drop shadow.
        item(
            "Oval",
            "uO1",
            "FillColor=\"Gradient/u3\" GradientFillAngle=\"-90\" GradientFillStart=\"0 -150\" GradientFillLength=\"60\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"",
            &path(150.0, -170.0, 220.0, -110.0),
            "<TransparencySetting><DropShadowSetting Mode=\"Drop\" XOffset=\"3\" YOffset=\"3\" Size=\"4\" Opacity=\"50\" EffectColor=\"Color/Black\"/></TransparencySetting>",
        ),
        // Heading + body + bullets in one frame.
        item("TextFrame", "uT1", "ParentStory=\"uS1\" PreviousTextFrame=\"n\" NextTextFrame=\"n\" ContentType=\"TextType\" ItemTransform=\"1 0 0 1 0 0\"", &path(20.0, -80.0, 280.0, 20.0), "<TextFramePreference TextColumnCount=\"1\"><Properties><InsetSpacing type=\"list\"><ListItem type=\"unit\">4</ListItem><ListItem type=\"unit\">4</ListItem><ListItem type=\"unit\">4</ListItem><ListItem type=\"unit\">4</ListItem></InsetSpacing></Properties></TextFramePreference>"),
        // A story that runs through two frames.
        item("TextFrame", "uT2", "ParentStory=\"uS2\" PreviousTextFrame=\"n\" NextTextFrame=\"uT3\" ContentType=\"TextType\" ItemTransform=\"1 0 0 1 0 0\"", &path(20.0, 30.0, 140.0, 100.0), ""),
        item("TextFrame", "uT3", "ParentStory=\"uS2\" PreviousTextFrame=\"uT2\" NextTextFrame=\"n\" ContentType=\"TextType\" ItemTransform=\"1 0 0 1 0 0\"", &path(160.0, 30.0, 280.0, 100.0), ""),
        // A picture with an embedded PNG: 40 x 30 graphic scaled x5 and shifted inside a 100 x 75 frame.
        item(
            "Rectangle",
            "uP1",
            "ContentType=\"GraphicType\" FillColor=\"Swatch/None\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 40 -40\"",
            &path(0.0, 0.0, 100.0, 75.0),
            &format!("<Image Self=\"uI1\" ItemTransform=\"5 0 0 5 -20 -10\"><Properties><GraphicBounds Left=\"0\" Top=\"0\" Right=\"40\" Bottom=\"30\"/><Contents><![CDATA[{}]]></Contents></Properties><Link Self=\"uK1\" LinkResourceURI=\"file:/C:/Pics/brain%20stem.png\" StoredState=\"Embedded\"/></Image>", b64(&png(40, 30))),
        ),
        // A triangle: not a rectangle, so it becomes an SVG path.
        item(
            "Polygon",
            "uG1",
            "FillColor=\"Color/Brand\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"",
            "<Properties><PathGeometry><GeometryPathType PathOpen=\"false\"><PathPointArray><PathPointType Anchor=\"200 -60\" LeftDirection=\"200 -60\" RightDirection=\"200 -60\"/><PathPointType Anchor=\"250 -20\" LeftDirection=\"250 -20\" RightDirection=\"250 -20\"/><PathPointType Anchor=\"200 -20\" LeftDirection=\"200 -20\" RightDirection=\"200 -20\"/></PathPointArray></GeometryPathType></PathGeometry></Properties>",
            "",
        ),
        // A rectangle rotated 30 degrees counter-clockwise about its center (100, -100 + 100 = 0 on the spread).
        item("Rectangle", "uRot", "FillColor=\"Color/u2\" StrokeColor=\"Swatch/None\" ItemTransform=\"0.8660254037844387 -0.49999999999999994 0.49999999999999994 0.8660254037844387 85.0 -10.0\"", &path(-50.0, -10.0, 50.0, 10.0), ""),
        // A group of two shapes, moved as a whole.
        format!(
            "<Group Self=\"uGr\" Name=\"Legend\" ItemLayer=\"uL1\" Visible=\"true\" ItemTransform=\"1 0 0 1 10 5\">{}{}</Group>",
            item("Rectangle", "uGa", "FillColor=\"Color/u1\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(0.0, 150.0, 20.0, 170.0), ""),
            item("Rectangle", "uGb", "FillColor=\"Color/u2\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(30.0, 150.0, 50.0, 170.0), "")
        ),
        // Hidden by its own flag, and one on a hidden layer.
        item("Rectangle", "uHid", "FillColor=\"Color/u1\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\" Visible=\"false\"", &path(60.0, 150.0, 80.0, 170.0), "").replace("Visible=\"true\"", ""),
        item("Rectangle", "uLay", "FillColor=\"Color/u1\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(90.0, 150.0, 110.0, 170.0), "").replace("uL1", "uL2"),
        // A linked picture that is not in the package.
        item("Rectangle", "uMiss", "ContentType=\"GraphicType\" FillColor=\"Swatch/None\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(130.0, 150.0, 200.0, 190.0), "<Image Self=\"uI2\" ItemTransform=\"1 0 0 1 130 150\"><Properties><GraphicBounds Left=\"0\" Top=\"0\" Right=\"70\" Bottom=\"40\"/></Properties><Link Self=\"uK2\" LinkResourceURI=\"file:/C:/Nowhere/lost%20figure.psd\" StoredState=\"Missing\"/></Image>"),
        // A button that opens a web page and reveals a card; the card starts hidden.
        item(
            "Button",
            "uBtn",
            "Name=\"More\" ItemTransform=\"1 0 0 1 0 0\"",
            &path(210.0, 150.0, 270.0, 180.0),
            "<GotoURLBehavior Self=\"uBh1\" Name=\"\" Enabled=\"true\" BehaviorEvent=\"MouseUp\" URL=\"https://example.org/more\"/><ShowHideFieldsBehavior Self=\"uBh2\" Name=\"\" Enabled=\"true\" BehaviorEvent=\"MouseUp\"><Properties><FieldsToShow type=\"list\"><ListItem type=\"object\">Rectangle/uCard</ListItem></FieldsToShow></Properties></ShowHideFieldsBehavior>",
        ),
        item("Rectangle", "uCard", "FillColor=\"Tint/u4\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\" Visible=\"false\"", &path(210.0, 100.0, 270.0, 140.0), "").replace("Visible=\"true\"", ""),
    ]
    .concat();
    let spread1 = spread_xml("Spread", "uSp1", "BindingLocation=\"1\" PageCount=\"1\" ShowMasterItems=\"true\" ItemTransform=\"1 0 0 1 0 0\"", &[("uPg1", "1", "1 0 0 1 0 -200", "MasterSpread/uM1")], &p1_items);
    // Pages 2 and 3: a facing pair. A banner crosses the spine; a text frame sits on page 3.
    let p23_items = [
        item("Rectangle", "uBan", "FillColor=\"Color/u2\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(-60.0, -190.0, 60.0, -150.0), ""),
        item("TextFrame", "uT4", "ParentStory=\"uS3\" PreviousTextFrame=\"n\" NextTextFrame=\"n\" ContentType=\"TextType\" ItemTransform=\"1 0 0 1 0 0\"", &path(20.0, -100.0, 200.0, -40.0), ""),
    ]
    .concat();
    let spread2 = spread_xml("Spread", "uSp2", "BindingLocation=\"1\" PageCount=\"2\" ShowMasterItems=\"true\" ItemTransform=\"1 0 0 1 0 500\"", &[("uPg2", "2", "1 0 0 1 -300 -200", "MasterSpread/uM1"), ("uPg3", "3", "1 0 0 1 0 -200", "MasterSpread/uM1")], &p23_items);
    // Master: folio on the left and right pages, a rule on the right only.
    let m_items = [
        item("TextFrame", "uMfl", "ParentStory=\"uSL\" PreviousTextFrame=\"n\" NextTextFrame=\"n\" ContentType=\"TextType\" ItemTransform=\"1 0 0 1 0 0\"", &path(-280.0, 170.0, -200.0, 190.0), ""),
        item("TextFrame", "uMfr", "ParentStory=\"uSR\" PreviousTextFrame=\"n\" NextTextFrame=\"n\" ContentType=\"TextType\" ItemTransform=\"1 0 0 1 0 0\"", &path(200.0, 170.0, 280.0, 190.0), ""),
        item("Rectangle", "uMrule", "FillColor=\"Color/u1\" StrokeColor=\"Swatch/None\" ItemTransform=\"1 0 0 1 0 0\"", &path(20.0, 160.0, 280.0, 162.0), ""),
    ]
    .concat();
    let master = spread_xml("MasterSpread", "uM1", "Name=\"A-Master\" NamePrefix=\"A\" BaseName=\"Master\" ShowMasterItems=\"true\" PageCount=\"2\" ItemTransform=\"1 0 0 1 0 0\"", &[("uM1L", "A", "1 0 0 1 -300 -200", "n"), ("uM1R", "B", "1 0 0 1 0 -200", "n")], &m_items);

    let link = "<CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/Hyperlink\"><HyperlinkTextSource Self=\"HyperlinkTextSource/uS1x\" Name=\"h1\" Hidden=\"false\"><Content>example.org</Content></HyperlinkTextSource></CharacterStyleRange>";
    let link2 = "<CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/Hyperlink\"><HyperlinkTextSource Self=\"HyperlinkTextSource/uS2x\" Name=\"h2\" Hidden=\"false\"><Content>see page 3</Content></HyperlinkTextSource></CharacterStyleRange>";
    let s1 = story_xml(
        "uS1",
        &[
            psr("Heading%201", "<Content>Brain &amp; Stem</Content><Br/>"),
            format!("<ParagraphStyleRange AppliedParagraphStyle=\"ParagraphStyle/Body\"><CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/$ID/[No character style]\"><Content>Plain, then </Content></CharacterStyleRange><CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/Emphasis\"><Content>emphasized</Content></CharacterStyleRange><CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/$ID/[No character style]\" FontStyle=\"Bold\" FillColor=\"Color/u1\"><Content> bold red</Content><Content>&#x2028;after a line break. </Content></CharacterStyleRange>{link}<CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/$ID/[No character style]\"><Content> and </Content></CharacterStyleRange>{link2}<CharacterStyleRange AppliedCharacterStyle=\"CharacterStyle/$ID/[No character style]\"><Br/></CharacterStyleRange></ParagraphStyleRange>"),
            psr("Bullet", "<Content>First point</Content><Br/><Content>Second point</Content><Br/>"),
        ]
        .concat(),
    );
    let s2 = story_xml("uS2", &psr("Body", &format!("<Content>{long_text}</Content><Br/>")));
    let s3 = story_xml("uS3", &psr("Body", "<Content>Facing page text.</Content><Br/>"));
    let sl = story_xml("uSL", &psr("Folio", "<Content>Left folio <?ACE 18?></Content><Br/>"));
    let sr = story_xml("uSR", &psr("Folio", "<Content><?ACE 18?> right folio</Content><Br/>"));
    let extra = [
        "<HyperlinkURLDestination Self=\"HyperlinkURLDestination/http%3a//example.org\" Name=\"example\" DestinationURL=\"http://example.org\" Hidden=\"false\"/>",
        "<HyperlinkPageDestination Self=\"HyperlinkPageDestination/uPD\" Name=\"to page 3\" DestinationPage=\"Page/uPg3\" Hidden=\"false\"/>",
        "<Hyperlink Self=\"uH1\" Name=\"h1\" Source=\"HyperlinkTextSource/uS1x\" Visible=\"false\" Hidden=\"false\"><Properties><Destination type=\"object\">HyperlinkURLDestination/http%3a//example.org</Destination></Properties></Hyperlink>",
        "<Hyperlink Self=\"uH2\" Name=\"h2\" Source=\"HyperlinkTextSource/uS2x\" Visible=\"false\" Hidden=\"false\"><Properties><Destination type=\"object\">HyperlinkPageDestination/uPD</Destination></Properties></Hyperlink>",
    ]
    .concat();
    vec![
        ("designmap.xml", designmap(&extra, &["uSp1", "uSp2"], &["uM1"], &["uS1", "uS2", "uS3", "uSL", "uSR"])),
        ("Resources/Graphic.xml", format!("{XML}{GRAPHIC_XML}")),
        ("Resources/Styles.xml", format!("{XML}{STYLES_XML}")),
        ("Spreads/Spread_uSp1.xml", spread1),
        ("Spreads/Spread_uSp2.xml", spread2),
        ("MasterSpreads/MasterSpread_uM1.xml", master),
        ("Stories/Story_uS1.xml", s1),
        ("Stories/Story_uS2.xml", s2),
        ("Stories/Story_uS3.xml", s3),
        ("Stories/Story_uSL.xml", sl),
        ("Stories/Story_uSR.xml", sr),
    ]
}

pub(crate) struct Imported {
    pub _dir: TempDir,
    pub project: Project,
    pub report: ImportReport,
}

pub(crate) fn import_files(files: &[(&str, String)]) -> Imported {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("book.idml");
    std::fs::write(&src, zip_of(files)).unwrap();
    let dest = dir.path().join("out.colophon");
    let report = import(&src, &dest).unwrap_or_else(|e| panic!("import failed: {e}"));
    let project = Project::open(&dest).unwrap();
    Imported { _dir: dir, project, report }
}

pub(crate) fn text_of(o: &Object) -> &str {
    match &o.kind {
        Kind::Text(t) => &t.html,
        _ => panic!("{} is not text", o.id),
    }
}

pub(crate) fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.6
}

pub(crate) fn find(objs: &[Object], pred: impl Fn(&Object) -> bool) -> &Object {
    objs.iter().find(|o| pred(o)).unwrap_or_else(|| panic!("no matching object in {:?}", objs.iter().map(|o| (&o.id, o.kind.label())).collect::<Vec<_>>()))
}

// ---------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------

#[test]
fn pages_sizes_and_titles() {
    let im = import_files(&sample_files());
    let b = &im.project.book;
    assert_eq!(b.meta.title, "Field Guide");
    assert_eq!(b.pages.len(), 3);
    assert_eq!((b.page_size.w, b.page_size.h), (400.0, 533.0));
    assert_eq!(im.report.pages, 3);
    assert_eq!(b.pages[0].id, "p1");
    // The heading on page 1 becomes its title; the others fall back to the page label.
    assert_eq!(b.pages[0].title, "Brain & Stem");
    assert_eq!(b.pages[1].title, "Page 2");
}

#[test]
fn shapes_get_frames_fills_strokes_and_effects() {
    let im = import_files(&sample_files());
    let p1 = &im.project.book.pages[0];
    // 30..130 pt x, page-local y 40..100 pt; a 2 pt (2.667 px) centered stroke grows the frame by half of it.
    let r = find(&p1.objects, |o| matches!(o.kind, Kind::Shape(_)) && o.appearance.fill == Some(colophon_core::Color::rgb(237, 28, 36)) && o.appearance.border.is_some());
    assert!(near(r.frame.x, 40.0 - 1.333) && near(r.frame.y, 53.333 - 1.333), "{:?}", r.frame);
    assert!(near(r.frame.w, 133.333 + 2.667) && near(r.frame.h, 80.0 + 2.667), "{:?}", r.frame);
    let border = r.appearance.border.as_ref().unwrap();
    assert!(near(border.width, 2.667) && border.color == colophon_core::Color::rgb(0, 0, 0));
    // Ellipse with a gradient and a shadow.
    let e = find(&p1.objects, |o| matches!(&o.kind, Kind::Shape(s) if s.geometry == colophon_core::ShapeGeometry::Ellipse));
    assert!(e.css.contains("linear-gradient(180deg"), "{}", e.css);
    assert!(e.css.contains("rgb") || e.css.contains('#'), "{}", e.css);
    let sh = e.appearance.shadow.as_ref().expect("drop shadow");
    assert!(near(sh.dx, 4.0) && near(sh.dy, 4.0) && near(sh.blur, 5.333), "{sh:?}");
    assert_eq!(sh.color.a, 128);
}

#[test]
fn rotation_matrix_becomes_a_css_rotation_about_the_same_center() {
    let im = import_files(&sample_files());
    let p1 = &im.project.book.pages[0];
    let r = find(&p1.objects, |o| o.appearance.fill == Some(colophon_core::Color::rgb(0, 174, 239)) && o.rotation != 0.0);
    // InDesign +30 (counter-clockwise) is CSS -30.
    assert!((r.rotation + 30.0).abs() < 0.01, "{}", r.rotation);
    // Unrotated size 100 x 20 pt; center at page-local (85, 190) pt.
    assert!(near(r.frame.w, 133.333) && near(r.frame.h, 26.667), "{:?}", r.frame);
    let (cx, cy) = (r.frame.x + r.frame.w / 2.0, r.frame.y + r.frame.h / 2.0);
    assert!(near(cx, 85.0 * 4.0 / 3.0) && near(cy, 190.0 * 4.0 / 3.0), "{cx} {cy}");
}

#[test]
fn text_keeps_its_styles_and_links() {
    let im = import_files(&sample_files());
    let p1 = &im.project.book.pages[0];
    let t = find(&p1.objects, |o| matches!(&o.kind, Kind::Text(t) if t.html.contains("Brain &amp; Stem")));
    let h = text_of(t);
    // Heading: semantic tag, 24 pt = 32 px, bold, the style's red, 28 pt leading, 12 pt space after.
    assert!(h.starts_with("<h1 style=\""), "{h}");
    assert!(h.contains("font-size:32px") && h.contains("font-weight:700") && h.contains("color:#ed1c24") && h.contains("line-height:37.33px"), "{h}");
    assert!(h.contains("margin:0px 0 16px;"), "first paragraph in a frame has no space before: {h}");
    // Body: justified, Minion Pro, 12 pt = 16 px, black.
    assert!(h.contains("text-align:justify") && h.contains("'Minion Pro',serif") && h.contains("font-size:16px") && h.contains("color:#000000"), "{h}");
    // Runs: italic from a character style, bold + red as local formatting, a forced line break.
    assert!(h.contains("font-style:italic;\">emphasized</span>"), "{h}");
    assert!(h.contains("font-weight:700;") && h.contains(" bold red"), "{h}");
    assert!(h.contains("<br/><span style=\"color:#ed1c24;font-weight:700;\">after a line break. </span>"), "{h}");
    // Hyperlinks: a web address and a link to page 3.
    assert!(h.contains("<a href=\"http://example.org\"><span style=\"color:#00aeef;text-decoration:underline;\">example.org</span></a>"), "{h}");
    assert!(h.contains("<a href=\"p3.xhtml\">"), "{h}");
    // Bullets.
    assert!(h.contains(">\u{2022}</span>First point") && h.contains(">\u{2022}</span>Second point"), "{h}");
    assert!(h.contains("padding-left:24px") && h.contains("text-indent:-24px"), "{h}");
    // The frame's 4 pt insets become 5.33 px padding.
    let Kind::Text(tb) = &t.kind else { unreachable!() };
    assert!(near(tb.padding, 5.333), "{}", tb.padding);
}

#[test]
fn a_threaded_story_is_split_across_its_frames_without_losing_words() {
    let im = import_files(&sample_files());
    let p1 = &im.project.book.pages[0];
    let texts: Vec<&Object> = p1.objects.iter().filter(|o| matches!(&o.kind, Kind::Text(t) if t.html.contains("word0") || t.html.contains("word259"))).collect();
    assert_eq!(texts.len(), 2, "both frames carry text");
    let all: String = texts.iter().map(|o| colophon_core::xhtml::plain_text(text_of(o))).collect::<Vec<_>>().join(" ");
    for i in 0..260 {
        assert!(all.split(' ').any(|w| w == format!("word{i}")), "word{i} missing");
    }
    assert!(text_of(texts[0]).contains("word0") && !text_of(texts[0]).contains("word259"));
    assert!(text_of(texts[1]).contains("word259"));
    assert!(im.report.warnings.iter().any(|w| w.contains("linked frames")), "{:?}", im.report.warnings);
}

#[test]
fn embedded_picture_becomes_an_asset_with_its_crop_as_zoom_and_pan() {
    let im = import_files(&sample_files());
    let p1 = &im.project.book.pages[0];
    let o = find(&p1.objects, |o| matches!(o.kind, Kind::Image(_)));
    let Kind::Image(img) = &o.kind else { unreachable!() };
    assert_eq!(img.src, "images/brain-stem.png");
    assert!(im.project.asset_path(&img.src).is_file());
    assert_eq!(colophon_core::assets::image_size(&im.project.asset_path(&img.src)), Some((40, 30)));
    // Frame 100 x 75 pt at page-local (40, 160).
    assert!(near(o.frame.x, 53.333) && near(o.frame.w, 133.333) && near(o.frame.h, 100.0), "{:?}", o.frame);
    // The 40 x 30 graphic is shown 200 x 150 pt, offset (-20, -10) from the frame's corner: zoom 2, pan (40, 36.7) px.
    assert_eq!(img.fit, colophon_core::Fit::Cover);
    assert!((img.zoom - 2.0).abs() < 0.01, "{}", img.zoom);
    assert!(near(img.pan_x, 40.0) && near(img.pan_y, 36.667), "{} {}", img.pan_x, img.pan_y);
    assert_eq!(im.report.assets, 1);
}

#[test]
fn a_missing_link_leaves_a_visible_placeholder_and_a_warning_that_names_the_file() {
    let im = import_files(&sample_files());
    let p1 = &im.project.book.pages[0];
    let o = find(&p1.objects, |o| matches!(&o.kind, Kind::Text(t) if t.html.contains("Picture missing")));
    assert!(text_of(o).contains("lost figure.psd"), "{}", text_of(o));
    assert!(im.report.warnings.iter().any(|w| w.contains("lost figure.psd")), "{:?}", im.report.warnings);
    assert!(im.report.unsupported.keys().any(|k| k.contains("picture that could not be placed")));
}

#[test]
fn free_form_shapes_become_svg_with_the_transform_baked_in() {
    let im = import_files(&sample_files());
    let p1 = &im.project.book.pages[0];
    let o = find(&p1.objects, |o| matches!(o.kind, Kind::Html(_)));
    let Kind::Html(h) = &o.kind else { unreachable!() };
    assert!(h.html.contains("<svg") && h.html.contains("<path d=\"M") && h.html.contains("Z\"") && h.html.contains("fill=\"#01a4bd\""), "{}", h.html);
    // The triangle spans x 200..250, y 140..180 (page-local, pt).
    assert!(near(o.frame.x + 4.0, 200.0 * 4.0 / 3.0 - 0.0) || o.frame.x < 270.0, "{:?}", o.frame);
}

#[test]
fn groups_are_flattened_with_their_transform_and_a_tag() {
    let im = import_files(&sample_files());
    let p1 = &im.project.book.pages[0];
    let tagged: Vec<&Object> = p1.objects.iter().filter(|o| o.tags.iter().any(|t| t == "group-legend")).collect();
    assert_eq!(tagged.len(), 2, "{:?}", p1.objects.iter().map(|o| &o.tags).collect::<Vec<_>>());
    // Group moved by (10, 5): first child at x 10..30, page y 355..375 pt.
    assert!(near(tagged[0].frame.x, 10.0 * 4.0 / 3.0) && near(tagged[0].frame.y, 355.0 * 4.0 / 3.0), "{:?}", tagged[0].frame);
    assert!(near(tagged[0].frame.w, 26.667));
}

#[test]
fn hidden_items_and_hidden_layers_are_kept_but_hidden() {
    let im = import_files(&sample_files());
    let p1 = &im.project.book.pages[0];
    let hidden: Vec<&Object> = p1.objects.iter().filter(|o| o.hidden).collect();
    // The item with Visible=false, the one on the hidden layer, and the card the button reveals.
    assert_eq!(hidden.len(), 3, "{:?}", hidden.iter().map(|o| (&o.id, &o.frame)).collect::<Vec<_>>());
}

#[test]
fn buttons_become_overlays_with_actions_targeting_imported_objects() {
    let im = import_files(&sample_files());
    let p1 = &im.project.book.pages[0];
    let btn = find(&p1.objects, |o| o.name == "More");
    assert!(near(btn.frame.x, 280.0) && near(btn.frame.w, 80.0), "{:?}", btn.frame);
    let actions: Vec<&colophon_core::Action> = btn.bindings.iter().flat_map(|b| &b.actions).collect();
    assert!(actions.iter().any(|a| matches!(a, colophon_core::Action::OpenUrl { url } if url == "https://example.org/more")), "{actions:?}");
    let card = find(&p1.objects, |o| o.hidden && o.appearance.fill.is_some_and(|c| c.r > 100 && c.b > 200));
    assert!(actions.iter().any(|a| matches!(a, colophon_core::Action::Show { targets, .. } if targets == &[colophon_core::Target::Object(card.id.clone())])), "{actions:?}");
}

#[test]
fn masters_keep_the_page_number_field_and_apply_per_side() {
    let im = import_files(&sample_files());
    let b = &im.project.book;
    assert_eq!(b.masters.len(), 2, "{:?}", b.masters.iter().map(|m| &m.name).collect::<Vec<_>>());
    let left = b.masters.iter().find(|m| m.name.ends_with("(left)")).expect("left master");
    let right = b.masters.iter().find(|m| m.name.ends_with("(right)")).expect("right master");
    let lt = text_of(left.below.iter().find(|o| matches!(o.kind, Kind::Text(_))).unwrap());
    assert!(lt.contains("Left folio <span data-field=\"page\">#</span>"), "{lt}");
    let rt = text_of(right.below.iter().find(|o| matches!(o.kind, Kind::Text(_))).unwrap());
    assert!(rt.contains("<span data-field=\"page\">#</span> right folio"), "{rt}");
    assert!(right.below.len() == 2 && left.below.len() == 1, "the rule is on the right master only");
    // Page 1 is alone on the right; of the pair, page 2 is left and page 3 right.
    assert_eq!(b.pages[0].master.as_deref(), Some(right.id.as_str()));
    assert_eq!(b.pages[1].master.as_deref(), Some(left.id.as_str()));
    assert_eq!(b.pages[2].master.as_deref(), Some(right.id.as_str()));
    // The master rule sits at page y 360 pt.
    let rule = right.below.iter().find(|o| matches!(o.kind, Kind::Shape(_))).unwrap();
    assert!(near(rule.frame.y, 360.0 * 4.0 / 3.0) && near(rule.frame.x, 20.0 * 4.0 / 3.0), "{:?}", rule.frame);
}

#[test]
fn objects_crossing_the_spine_appear_on_both_pages_but_text_goes_to_one() {
    let im = import_files(&sample_files());
    let b = &im.project.book;
    let banner = |p: &Page| p.objects.iter().filter(|o| o.appearance.fill == Some(colophon_core::Color::rgb(0, 174, 239))).count();
    assert_eq!(banner(&b.pages[1]), 1);
    assert_eq!(banner(&b.pages[2]), 1);
    let on_left = &b.pages[1].objects[0];
    // The whole 120 pt banner is placed; the page clips the half that sticks out past the spine.
    assert!(near(on_left.frame.x, 240.0 * 4.0 / 3.0) && near(on_left.frame.w, 120.0 * 4.0 / 3.0), "{:?}", on_left.frame);
    let on_right = &b.pages[2].objects.iter().find(|o| o.appearance.fill.is_some()).unwrap();
    assert!(near(on_right.frame.x, -60.0 * 4.0 / 3.0) && near(on_right.frame.w, 160.0), "{:?}", on_right.frame);
    assert_eq!(b.pages[2].objects.iter().filter(|o| matches!(o.kind, Kind::Text(_))).count(), 1);
    assert_eq!(b.pages[1].objects.iter().filter(|o| matches!(o.kind, Kind::Text(_))).count(), 0);
}

#[test]
fn the_imported_book_validates_without_errors() {
    let im = import_files(&sample_files());
    let issues = colophon_core::validate(&im.project.book, Some(&im.project.assets_dir()));
    let errors: Vec<_> = issues.iter().filter(|i| i.severity == colophon_core::Severity::Error).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn fonts_and_unsupported_features_are_reported() {
    let im = import_files(&sample_files());
    assert!(im.report.warnings.iter().any(|w| w.contains("fonts are not embedded") && w.contains("Minion Pro")), "{:?}", im.report.warnings);
    assert!(im.report.objects > 15);
}

#[test]
fn binary_indd_and_non_idml_files_are_refused_with_a_clear_message() {
    let dir = tempfile::tempdir().unwrap();
    let indd = dir.path().join("book.indd");
    let mut bytes = vec![0x06, 0x06, 0xED, 0xF5, 0xD8, 0x1D, 0x46, 0xE5, 0xBD, 0x31, 0xEF, 0xE7, 0xFE, 0x74, 0xB7, 0x1D];
    bytes.extend_from_slice(b"DOCUMENT........");
    std::fs::write(&indd, bytes).unwrap();
    let err = import(&indd, &dir.path().join("a.colophon")).unwrap_err().to_string();
    assert!(err.contains("binary InDesign document") && err.contains("IDML"), "{err}");
    assert!(!dir.path().join("a.colophon").exists());

    let junk = dir.path().join("x.idml");
    std::fs::write(&junk, b"not a zip at all").unwrap();
    let err = import(&junk, &dir.path().join("b.colophon")).unwrap_err().to_string();
    assert!(err.contains("not an IDML package"), "{err}");

    let empty = dir.path().join("e.idml");
    std::fs::write(&empty, zip_of(&[("readme.txt", "hi".into())])).unwrap();
    let err = import(&empty, &dir.path().join("c.colophon")).unwrap_err().to_string();
    assert!(err.contains("designmap.xml"), "{err}");
    assert!(!dir.path().join("c.colophon").exists());
}

#[test]
fn very_large_pages_are_scaled_down_and_say_so() {
    let mut files = sample_files();
    // A 36 x 48 inch poster: 2592 x 3456 pt.
    for (name, body) in &mut files {
        if name.starts_with("Spreads/") || name.starts_with("MasterSpreads/") {
            *body = body.replace("GeometricBounds=\"0 0 400 300\"", "GeometricBounds=\"0 0 3456 2592\"");
        }
    }
    let im = import_files(&files);
    assert!(im.project.book.page_size.h <= 2400.0 && im.project.book.page_size.h > 2000.0, "{:?}", im.project.book.page_size);
    assert!(im.report.warnings.iter().any(|w| w.contains("scaled")), "{:?}", im.report.warnings);
}
