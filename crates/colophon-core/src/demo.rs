//! A small showcase book that uses every object type and action. It is the project the
//! editor offers as a starting template and the fixture the exporter is checked against.

use crate::geom::{Color, Rect};
use crate::model::*;
use crate::project::{Project, Result};
use std::path::PathBuf;

fn svg(title: &str, hue: u32, label: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 600" width="800" height="600">
<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="hsl({hue},65%,78%)"/><stop offset="1" stop-color="hsl({},60%,38%)"/></linearGradient></defs>
<rect width="800" height="600" fill="url(#g)"/>
<ellipse cx="400" cy="300" rx="260" ry="200" fill="hsl({hue},50%,92%)" stroke="hsl({hue},60%,30%)" stroke-width="6"/>
<path d="M400 100 C380 200 420 260 400 340 S420 460 400 500" fill="none" stroke="hsl({hue},60%,30%)" stroke-width="5"/>
<path d="M220 230 C300 200 330 280 400 260 M580 230 C500 200 470 280 400 260 M240 380 C320 350 350 420 400 400 M560 380 C480 350 450 420 400 400" fill="none" stroke="hsl({hue},45%,45%)" stroke-width="4"/>
<text x="400" y="560" font-family="Helvetica,Arial,sans-serif" font-size="34" text-anchor="middle" fill="#fff">{title}</text>
<text x="400" y="52" font-family="Helvetica,Arial,sans-serif" font-size="26" text-anchor="middle" fill="#fff" opacity=".85">{label}</text>
</svg>
"##,
        (hue + 40) % 360
    )
}

struct B {
    book: Book,
}

impl B {
    fn id(&mut self) -> String {
        self.book.new_id("o")
    }

    fn text(&mut self, name: &str, r: Rect, html: &str) -> Object {
        let id = self.id();
        Object::new(id, name, r, Kind::Text(TextBox::new(html)))
    }

    fn button(&mut self, title: &str, r: Rect, fill: Color, actions: Vec<Action>) -> Object {
        let id = self.id();
        let mut o = Object::new(
            id,
            title,
            r,
            Kind::Button(Button { title: title.into(), font_family: None, font_size: Some(18.0), color: Some(Color::WHITE) }),
        );
        o.appearance.fill = Some(fill);
        o.appearance.radius = 10.0;
        o.appearance.border = None;
        o.bindings.push(Binding { on: Trigger::Tap, actions });
        o
    }

    fn rect(&mut self, name: &str, r: Rect, fill: Color, radius: f32) -> Object {
        let id = self.id();
        let mut o = Object::new(id, name, r, Kind::Shape(ShapeBox::default()));
        o.appearance.fill = Some(fill);
        o.appearance.radius = radius;
        o
    }
}

const TEAL: Color = Color::rgb(0x0b, 0x6e, 0x7a);
const INK: Color = Color::rgb(0x1f, 0x2d, 0x3a);

/// Creates the showcase project in `root` (which must not already hold a project).
pub fn create(root: impl Into<PathBuf>) -> Result<Project> {
    let mut p = Project::create(root, "Colophon Showcase")?;
    let mut imgs = vec![];
    for (i, (title, label)) in [("Sagittal view", "Slide 1"), ("Coronal view", "Slide 2"), ("Axial view", "Slide 3"), ("Detail", "Slide 4")].iter().enumerate() {
        let name = format!("slice-{}.svg", i + 1);
        imgs.push(p.add_asset_bytes(&name, svg(title, 190 + 45 * i as u32, label).as_bytes())?);
    }

    let mut b = B { book: std::mem::replace(&mut p.book, Book::new("")) };
    b.book.meta.title = "Colophon Showcase".into();
    b.book.meta.authors = vec!["Colophon".into()];
    b.book.meta.description = "Every object type and action in one small book.".into();
    b.book.pages.clear();
    b.book.css = "h1,h2,h3{font-weight:700;letter-spacing:-.01em}\n.lead{font-size:26px;line-height:1.35}\n".into();

    // Master: a thin footer on every page.
    let footer_bar = b.rect("Footer bar", Rect::new(0.0, 738.0, 1024.0, 30.0), Color::rgb(0xee, 0xf3, 0xf4), 0.0);
    let mut footer = b.text("Footer text", Rect::new(24.0, 742.0, 600.0, 24.0), "<p style=\"font-size:14px;color:#5b6b75;margin:0\">Colophon showcase · fixed-layout EPUB 3</p>");
    footer.decorative = true;
    let mut bar = footer_bar;
    bar.decorative = true;
    let mut number = b.text("Page number", Rect::new(824.0, 742.0, 176.0, 24.0), "<p style=\"font-size:14px;color:#5b6b75;margin:0;text-align:right\">Page <span data-field=\"page\">1</span> of <span data-field=\"pages\">1</span></p>");
    number.decorative = true;
    b.book.masters.push(Master { id: "m-main".into(), name: "Main".into(), background: None, below: vec![bar, footer], above: vec![number] });
    b.book.default_master = Some("m-main".into());

    // 1. Cover (no master).
    let mut cover = b.book.blank_page("Cover");
    cover.id = "cover".into();
    cover.no_master = true;
    cover.chapter = Some("Cover".into());
    cover.background = Some(TEAL);
    let mut title = b.text("Title", Rect::new(80.0, 190.0, 860.0, 250.0), "<h1 style=\"font-size:84px;color:#fff;margin:0\">Colophon</h1><p class=\"lead\" style=\"color:#d3eef1;margin:.3em 0 0\">An open book authoring suite — this page and the next five are made of nothing but its objects.</p>");
    title.tags.push("cover".into());
    let go = b.button("Start reading", Rect::new(80.0, 470.0, 220.0, 56.0), Color::rgb(0xf2, 0xa9, 0x3b), vec![Action::NextPage]);
    cover.objects = vec![title, go];

    // 2. Text, shapes, appearance.
    let mut pg = b.book.blank_page("Text & shapes");
    pg.id = "text".into();
    pg.chapter = Some("Text & shapes".into());
    let mut h = b.text("Heading", Rect::new(60.0, 40.0, 900.0, 80.0), "<h1 style=\"font-size:48px;margin:0;color:#1f2d3a\">Text, shapes and styling</h1>");
    h.alt = String::new();
    let mut cols = b.text(
        "Two columns",
        Rect::new(60.0, 140.0, 560.0, 200.0),
        "<p>Text boxes hold rich text and flow into columns, scroll when they overflow, and align to the top, middle or bottom of their frame.</p><p>Everything here is a plain object with a frame, an appearance and optional actions — no hidden state, no scripts to maintain.</p><p>Quiz answers, captions and rationales use the same rich-text engine, which always produces well-formed XHTML.</p>",
    );
    if let Kind::Text(t) = &mut cols.kind {
        t.columns = 2;
        t.column_gap = 28.0;
        t.font_size = Some(20.0);
    }
    let mut card = b.rect("Card", Rect::new(660.0, 150.0, 300.0, 220.0), Color::rgb(0xff, 0xf4, 0xd6), 18.0);
    card.appearance.border = Some(Border { color: Color::rgb(0xf2, 0xa9, 0x3b), width: 3.0, style: BorderStyle::Solid });
    card.appearance.shadow = Some(Shadow { color: Color::rgba(0, 0, 0, 60), dx: 0.0, dy: 8.0, blur: 18.0, spread: 0.0 });
    let mut ell = b.rect("Ellipse", Rect::new(700.0, 400.0, 220.0, 220.0), Color::rgba(0x0b, 0x6e, 0x7a, 0xc0), 0.0);
    ell.kind = Kind::Shape(ShapeBox { geometry: ShapeGeometry::Ellipse, pattern: None });
    let mut tilt = b.text("Rotated label", Rect::new(90.0, 530.0, 460.0, 70.0), "<p style=\"font-size:30px;font-weight:700;color:#0b6e7a;margin:0\">Rotation &amp; opacity work too</p>");
    tilt.rotation = -4.0;
    let mut quote = b.text("Vertical middle", Rect::new(60.0, 370.0, 560.0, 110.0), "<p style=\"font-size:24px;font-style:italic;color:#fff;text-align:center;margin:0\">“Authors should never need to touch HTML.”</p>");
    quote.appearance.fill = Some(INK);
    quote.appearance.radius = 14.0;
    if let Kind::Text(t) = &mut quote.kind {
        t.valign = VAlign::Middle;
        t.padding = 24.0;
    }
    let nav = b.button("Next ›", Rect::new(850.0, 680.0, 130.0, 44.0), TEAL, vec![Action::NextPage]);
    pg.objects = vec![h, cols, card, ell, quote, tilt, nav];

    // 3. Reveal / deck: tagged cards switched by buttons, plus a rationale that fades in.
    let mut pg3 = b.book.blank_page("Reveal & decks");
    pg3.id = "reveal".into();
    pg3.chapter = Some("Reveal & decks".into());
    let h3 = b.text("Heading", Rect::new(60.0, 40.0, 900.0, 80.0), "<h1 style=\"font-size:48px;margin:0;color:#1f2d3a\">Show, hide and decks</h1>");
    let lead = b.text("Intro", Rect::new(60.0, 110.0, 900.0, 80.0), "<p class=\"lead\" style=\"margin:0\">Buttons target objects by id or by tag. A “deck” is just three cards that share a tag.</p>");
    let mut cards = vec![];
    let mut ids = vec![];
    for (i, (txt, hue)) in [("Slide one — the cortex", "#d9f0f2"), ("Slide two — the thalamus", "#fbe3c4"), ("Slide three — the brainstem", "#e4dcf7")].iter().enumerate() {
        let mut c = b.text(&format!("Slide {}", i + 1), Rect::new(60.0, 270.0, 520.0, 300.0), &format!("<h2 style=\"margin:0\">{txt}</h2><p>Only one card of the deck is visible at a time.</p>"));
        c.appearance.fill = Some(Color::parse(hue).unwrap());
        c.appearance.radius = 16.0;
        if let Kind::Text(t) = &mut c.kind {
            t.padding = 28.0;
        }
        c.tags = vec!["deck".into()];
        c.hidden = i != 0;
        ids.push(c.id.clone());
        cards.push(c);
    }
    let mut buttons = vec![];
    for (i, id) in ids.iter().enumerate() {
        let actions = vec![
            Action::Hide { targets: vec![Target::Tag("deck".into())], effect: Effect::default() },
            Action::Show { targets: vec![Target::Object(id.clone())], effect: Effect { kind: EffectKind::Fade, duration_ms: 350 } },
        ];
        buttons.push(b.button(&format!("Slide {}", i + 1), Rect::new(60.0 + 150.0 * i as f32, 200.0, 130.0, 44.0), TEAL, actions));
    }
    let mut rationale = b.text(
        "Rationale card",
        Rect::new(620.0, 270.0, 340.0, 220.0),
        "<h3 style=\"margin:0 0 .3em\">Why this works</h3><p>This card starts hidden. The “Please explain” button below toggles it with a fade — no script, no extra widget.</p>",
    );
    rationale.hidden = true;
    rationale.appearance.fill = Some(Color::rgb(0xff, 0xf4, 0xd6));
    rationale.appearance.border = Some(Border { color: Color::rgb(0xf2, 0xa9, 0x3b), width: 2.0, style: BorderStyle::Solid });
    rationale.appearance.radius = 14.0;
    if let Kind::Text(t) = &mut rationale.kind {
        t.padding = 20.0;
    }
    let rid = rationale.id.clone();
    let explain = b.button(
        "Please explain",
        Rect::new(620.0, 510.0, 340.0, 50.0),
        Color::rgb(0xc2, 0x6a, 0x00),
        vec![Action::Toggle { targets: vec![Target::Object(rid)], effect: Effect { kind: EffectKind::Fade, duration_ms: 300 } }],
    );
    let nav3 = b.button("Next ›", Rect::new(850.0, 680.0, 130.0, 44.0), TEAL, vec![Action::NextPage]);
    pg3.objects = [vec![h3, lead], cards, buttons, vec![rationale, explain, nav3]].concat();

    // 4. Gallery.
    let mut pg4 = b.book.blank_page("Gallery");
    pg4.id = "gallery".into();
    pg4.chapter = Some("Gallery".into());
    let h4 = b.text("Heading", Rect::new(60.0, 40.0, 900.0, 80.0), "<h1 style=\"font-size:48px;margin:0;color:#1f2d3a\">Image gallery</h1>");
    let gid = b.id();
    let gallery = Gallery {
        title: "Brain views".into(),
        items: imgs
            .iter()
            .enumerate()
            .map(|(i, src)| GalleryItem { src: src.clone(), caption: format!("<p>Figure {} — swipe, use the arrows or tap a thumbnail. Tap the image for full screen.</p>", i + 1), alt: String::new() })
            .collect(),
        accent: Some(TEAL),
        ..Default::default()
    };
    let g = Object::new(gid, "Gallery", Rect::new(60.0, 140.0, 620.0, 560.0), Kind::Gallery(gallery));
    let side = b.text("Notes", Rect::new(720.0, 150.0, 250.0, 300.0), "<p>Galleries need no library: one small runtime handles swiping, thumbnails, captions and the full-screen viewer.</p>");
    let nav4 = b.button("Next ›", Rect::new(850.0, 680.0, 130.0, 44.0), TEAL, vec![Action::NextPage]);
    pg4.objects = vec![h4, g, side, nav4];

    // 5. Quiz with built-in rationale.
    let mut pg5 = b.book.blank_page("Quiz");
    pg5.id = "quiz".into();
    pg5.chapter = Some("Quiz".into());
    let h5 = b.text("Heading", Rect::new(60.0, 40.0, 900.0, 80.0), "<h1 style=\"font-size:48px;margin:0;color:#1f2d3a\">Quiz with rationales</h1>");
    let qid = b.id();
    let ans = |id: &str, text: &str, correct: bool, fb: &str| Answer { id: id.into(), text: text.into(), correct, feedback: fb.into() };
    let quiz = Quiz {
        title: "Check your understanding".into(),
        questions: vec![
            Question {
                id: "q1".into(),
                text: "<p>Which structure divides the two cerebral hemispheres?</p>".into(),
                answers: vec![
                    ans("a1", "Central sulcus", false, "The central sulcus separates frontal and parietal lobes."),
                    ans("a2", "Longitudinal fissure", true, "Correct — it runs along the midline."),
                    ans("a3", "Lateral sulcus", false, "The lateral sulcus separates temporal from frontal and parietal lobes."),
                ],
                explanation: "<p>The <b>longitudinal fissure</b> is the deep midline groove between the hemispheres.</p>".into(),
            },
            Question {
                id: "q2".into(),
                text: "<p>Select <b>all</b> that are lobes of the cerebrum.</p>".into(),
                answers: vec![
                    ans("b1", "Frontal", true, ""),
                    ans("b2", "Cerebellar", false, "The cerebellum is a separate structure."),
                    ans("b3", "Temporal", true, ""),
                    ans("b4", "Occipital", true, ""),
                ],
                explanation: "<p>The cerebrum has frontal, parietal, temporal and occipital lobes.</p>".into(),
            },
        ],
        accent: Some(TEAL),
        ..Default::default()
    };
    let q = Object::new(qid, "Quiz", Rect::new(60.0, 140.0, 620.0, 560.0), Kind::Quiz(quiz));
    let side5 = b.text("Notes", Rect::new(720.0, 150.0, 250.0, 300.0), "<p>Each answer can carry its own feedback and each question an explanation. They appear after <b>Check</b>, which replaces the old “Please explain” button-and-card recipe.</p>");
    let nav5 = b.button("Next ›", Rect::new(850.0, 680.0, 130.0, 44.0), TEAL, vec![Action::NextPage]);
    pg5.objects = vec![h5, q, side5, nav5];

    // 6. Pan & zoom + links.
    let mut pg6 = b.book.blank_page("Pan & zoom");
    pg6.id = "zoom".into();
    pg6.chapter = Some("Pan & zoom".into());
    let h6 = b.text("Heading", Rect::new(60.0, 40.0, 900.0, 80.0), "<h1 style=\"font-size:48px;margin:0;color:#1f2d3a\">Pan, zoom and links</h1>");
    let zid = b.id();
    let mut z = Object::new(zid, "Zoomable image", Rect::new(60.0, 140.0, 620.0, 460.0), Kind::PanZoom(PanZoom { src: imgs[3].clone(), pan: true, zoom: true, max_zoom: 5.0 }));
    z.alt = "Detail view of the brain, zoomable".into();
    z.appearance.border = Some(Border { color: Color::rgb(0xbf, 0xbf, 0xbf), width: 1.0, style: BorderStyle::Solid });
    let note = b.text("Notes", Rect::new(720.0, 150.0, 250.0, 300.0), "<p>Scroll, pinch, drag or double-tap the image. The buttons make it keyboard accessible.</p>");
    let home = b.button("Back to cover", Rect::new(60.0, 640.0, 220.0, 50.0), INK, vec![Action::GoToPage { page: "cover".into() }]);
    let site = b.button("Open a link", Rect::new(300.0, 640.0, 200.0, 50.0), Color::rgb(0x5a, 0x4f, 0xcf), vec![Action::OpenUrl { url: "https://www.w3.org/TR/epub-33/".into() }]);
    pg6.objects = vec![h6, z, note, home, site];

    b.book.pages = vec![cover, pg, pg3, pg4, pg5, pg6];
    p.book = b.book;
    p.book.cover = None;
    p.save()?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::{Severity, validate};

    #[test]
    fn showcase_is_valid_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let p = create(dir.path().join("demo.colophon")).unwrap();
        let issues = validate(&p.book, Some(&p.assets_dir()));
        let errors: Vec<_> = issues.iter().filter(|i| i.severity == Severity::Error).collect();
        assert!(errors.is_empty(), "{errors:#?}");
        let again = Project::open(dir.path().join("demo.colophon")).unwrap();
        assert_eq!(again.book.pages.len(), 6);
        assert_eq!(again.book.pages, p.book.pages);
    }
}
