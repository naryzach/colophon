//! Tests of the Keynote deck conversion on a hand-made bundle (no real PDF art needed).

use super::keynote::*;
use colophon_core::geom::Rect;
use testkit::*;

/// A hand-made bundle: a few one-colour PDF pages and slide JSON that uses them.
pub(super) mod testkit {
    use serde_json::{Value, json};
    use std::collections::HashMap;

    /// A PDF whose pages are filled with one colour (`(width, height, "r g b")`, components 0..1).
    pub fn pdf(pages: &[(u32, u32, &str)]) -> Vec<u8> {
        let mut body = String::from("%PDF-1.4\n");
        let mut offsets: Vec<usize> = vec![];
        let n = pages.len();
        let mut add = |body: &mut String, text: String| {
            offsets.push(body.len());
            body.push_str(&text);
        };
        add(&mut body, "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".into());
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + 2 * i)).collect();
        add(&mut body, format!("2 0 obj\n<< /Type /Pages /Kids [{}] /Count {n} >>\nendobj\n", kids.join(" ")));
        for (i, (w, h, rgb)) in pages.iter().enumerate() {
            let content = format!("{rgb} rg 0 0 {w} {h} re f");
            add(&mut body, format!("{} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents {} 0 R >>\nendobj\n", 3 + 2 * i, 4 + 2 * i));
            add(&mut body, format!("{} 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj\n", 4 + 2 * i, content.len()));
        }
        let xref = body.len();
        body.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1));
        for o in &offsets {
            body.push_str(&format!("{o:010} 00000 n \n"));
        }
        body.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1));
        body.into_bytes()
    }

    /// The pages every test deck uses: red, blue and green slides of 200 x 100.
    pub fn pages() -> Vec<u8> {
        pdf(&[(200, 100, "1 0 0"), (200, 100, "0 0 1"), (200, 100, "0 1 0")])
    }

    pub fn layer(pos: (f64, f64), size: (f64, f64), texture: Option<&str>, children: Vec<Value>, state: Value) -> Value {
        let mut st = json!({
            "position": {"pointX": pos.0, "pointY": pos.1}, "width": size.0, "height": size.1,
            "anchorPoint": {"pointX": 0.5, "pointY": 0.5}, "opacity": 1, "hidden": false, "masksToBounds": false,
            "contentsRect": {"x": 0, "y": 0, "width": 1, "height": 1}, "affineTransform": [1, 0, 0, 1, 0, 0]
        });
        for (k, v) in state.as_object().into_iter().flatten() {
            st[k] = v.clone();
        }
        let mut l = json!({"initialState": st, "layers": children, "animations": []});
        if let Some(t) = texture {
            l["texture"] = json!(t);
        }
        l
    }

    /// `assets` entries for textures named `red`, `blue`, `green` (pages 0, 1, 2).
    pub fn assets() -> Value {
        json!({
            "red": {"type": "texture", "index": 0, "url": "global/shared.pdf", "width": 200, "height": 100},
            "blue": {"type": "texture", "index": 1, "url": "global/shared.pdf", "width": 200, "height": 100},
            "green": {"type": "texture", "index": 2, "url": "global/shared.pdf", "width": 200, "height": 100},
        })
    }

    /// A slide with a build event first and the finished state last (the one that counts).
    pub fn slide(root: Value, hyperlinks: Value, accessibility: Value) -> Value {
        json!({
            "assets": assets(),
            "events": [
                {"automaticPlay": true, "hyperlinks": [], "accessibility": [], "effects": [], "baseLayer": layer((100.0, 50.0), (200.0, 100.0), None, vec![], json!({}))},
                {"automaticPlay": false, "hyperlinks": hyperlinks, "accessibility": accessibility, "effects": [], "baseLayer": root},
            ]
        })
    }

    /// The files of a bundle as a `Source`.
    #[derive(Default)]
    pub struct Files(pub HashMap<String, Vec<u8>>);

    impl Files {
        pub fn put(&mut self, path: &str, data: impl Into<Vec<u8>>) {
            self.0.insert(path.to_string(), data.into());
        }
    }

    impl crate::ibooks::keynote::Source for Files {
        fn read_text(&mut self, path: &str) -> Option<String> {
            self.0.get(path).map(|b| String::from_utf8_lossy(b).into_owned())
        }
    }

    /// A deck of three slides (ids `sa`, `sb`, `sc`), 200 x 100, with its PDF at `global/shared.pdf`.
    pub fn deck_files(bundle: &str) -> Files {
        let mut f = Files::default();
        f.put(&format!("{bundle}/header.json"), json!({"slideWidth": 200, "slideHeight": 100, "slideCount": 3, "slideList": ["sa", "sb", "sc"]}).to_string());
        // A: red background, a blue quarter bottom right (a 200x100 page squeezed into 100x50), a hidden green layer.
        let a = layer(
            (100.0, 50.0),
            (200.0, 100.0),
            None,
            vec![
                layer((100.0, 50.0), (200.0, 100.0), Some("red"), vec![], json!({})),
                layer((150.0, 75.0), (100.0, 50.0), Some("blue"), vec![], json!({})),
                layer((100.0, 50.0), (200.0, 100.0), Some("green"), vec![], json!({"hidden": true})),
            ],
            json!({}),
        );
        let links = json!([
            {"url": "?slideid=sb", "targetRectangle": {"x": 0, "y": 0, "width": 50, "height": 50}, "events": {"sb": {}}},
            {"url": "https://example.org/x", "targetRectangle": {"x": 150, "y": 50, "width": 50, "height": 50}},
            {"url": "?slide=first", "targetRectangle": {"x": 60, "y": 0, "width": 20, "height": 20}},
            {"url": "?slideid=sa", "targetRectangle": {"x": 100, "y": 0, "width": 20, "height": 20}},
            {"url": "?slideid=nowhere", "targetRectangle": {"x": 120, "y": 0, "width": 20, "height": 20}},
            {"url": "foo://bar", "targetRectangle": {"x": 140, "y": 0, "width": 20, "height": 20}},
            {"url": "?slideid=sc", "targetRectangle": {"x": 180, "y": 80, "width": 50, "height": 50}},
            {"url": "?slideid=sc", "targetRectangle": {"x": 500, "y": 500, "width": 5, "height": 5}}
        ]);
        let spoken = json!([{"text": "Next", "targetRectangle": {"x": 0, "y": 0, "width": 60, "height": 60}}, {"text": "A picture", "targetRectangle": {"x": 100, "y": 50, "width": 100, "height": 50}}]);
        f.put(&format!("{bundle}/sa/sa.json"), slide(a, links, spoken).to_string());
        // B: a layer showing only the right half of its texture (contentsRect), over the left half of the slide.
        let b = layer(
            (100.0, 50.0),
            (200.0, 100.0),
            None,
            vec![layer((50.0, 50.0), (100.0, 100.0), Some("blue"), vec![], json!({"contentsRect": {"x": 0.5, "y": 0, "width": 0.5, "height": 1}}))],
            json!({}),
        );
        f.put(&format!("{bundle}/sb/sb.json"), slide(b, json!([{"url": "?slide=first", "targetRectangle": {"x": 0, "y": 0, "width": 40, "height": 40}}]), json!([])).to_string());
        // C: blue at half opacity over the white page.
        let c = layer((100.0, 50.0), (200.0, 100.0), None, vec![layer((100.0, 50.0), (200.0, 100.0), Some("blue"), vec![], json!({"opacity": 0.5}))], json!({}));
        f.put(&format!("{bundle}/sc/sc.json"), slide(c, json!([]), json!([])).to_string());
        f.put(&format!("{bundle}/global/shared.pdf"), pages());
        f
    }
}

fn raw(rgb: &[u8], _w: u16, _h: u16) -> Result<Vec<u8>, String> {
    Ok(rgb.to_vec())
}

fn px(img: &[u8], w: usize, x: usize, y: usize) -> [u8; 3] {
    let i = (y * w + x) * 3;
    [img[i], img[i + 1], img[i + 2]]
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 4)
}

#[test]
fn layers_compose_with_position_scale_hidden_crop_and_opacity() {
    let mut files = deck_files("deck.kpf");
    let deck = load(&mut files, "deck.kpf").unwrap();
    assert_eq!((deck.width, deck.height, deck.slides.len()), (200.0, 100.0, 3));
    let pdf = files.0["deck.kpf/global/shared.pdf"].clone();
    let shots = render_deck(&deck, pdf.clone(), 200, 100, &raw).unwrap();
    assert_eq!(shots.len(), 3);
    let img = |i: usize| &shots[i].as_ref().unwrap().data;
    let (red, blue, white) = ([255, 0, 0], [0, 0, 255], [255, 255, 255]);

    // A: red except the bottom-right quarter, which holds the squeezed blue page; the hidden green layer is not drawn
    assert!(near(px(img(0), 200, 10, 10), red));
    assert!(near(px(img(0), 200, 50, 75), red));
    assert!(near(px(img(0), 200, 150, 75), blue));
    assert!(near(px(img(0), 200, 195, 95), blue));
    assert!(near(px(img(0), 200, 99, 49), red), "the quarter starts at (100, 50)");
    // B: the layer covers the left half of the slide and shows the (blue) right half of its texture
    assert!(near(px(img(1), 200, 10, 10), blue));
    assert!(near(px(img(1), 200, 150, 50), white));
    // C: half-transparent blue over white
    assert!(near(px(img(2), 200, 100, 50), [128, 128, 255]), "{:?}", px(img(2), 200, 100, 50));

    // twice the pixels: the same picture
    let big = render_deck(&deck, pdf, 400, 200, &raw).unwrap();
    let a2 = &big[0].as_ref().unwrap().data;
    assert_eq!(a2.len(), 400 * 200 * 3);
    assert!(near(px(a2, 400, 300, 150), blue) && near(px(a2, 400, 100, 40), red) && near(px(a2, 400, 199, 99), red) && near(px(a2, 400, 200, 100), blue));
}

#[test]
fn slides_are_encoded_as_jpeg() {
    let mut files = deck_files("deck.kpf");
    let deck = load(&mut files, "deck.kpf").unwrap();
    let shots = render_deck(&deck, files.0["deck.kpf/global/shared.pdf"].clone(), 100, 50, &encode_jpeg).unwrap();
    let data = &shots[0].as_ref().unwrap().data;
    assert_eq!(&data[..3], &[0xff, 0xd8, 0xff]);
    assert!(data.len() < 2000, "a flat picture stays tiny: {}", data.len());
}

#[test]
fn links_come_from_the_last_event_and_are_cleaned_up() {
    let mut files = deck_files("deck.kpf");
    let deck = load(&mut files, "deck.kpf").unwrap();
    let a = &deck.slides[0];
    assert!(a.builds && deck.slides[1].builds, "two events: the first is a build");
    // `foo://` is not a link at all
    assert_eq!(deck.unknown_links, 1);
    let links: Vec<&Link> = a.taps.iter().map(|t| &t.link).collect();
    assert_eq!(links[0], &Link::Slide("sb".into()));
    assert_eq!(links[1], &Link::Url("https://example.org/x".into()));
    assert_eq!(links[2], &Link::First);
    // the rectangle poking out of the slide is clamped; the one entirely outside is dropped
    let clamped = a.taps.iter().find(|t| t.link == Link::Slide("sc".into())).unwrap();
    assert_eq!(clamped.rect, Rect::new(180.0, 80.0, 20.0, 20.0));
    assert_eq!(a.taps.iter().filter(|t| t.link == Link::Slide("sc".into())).count(), 1);
    // spoken names: the text whose rectangle holds the tap's centre
    assert_eq!(a.taps[0].label, "Next");
    assert_eq!(a.taps[1].label, "A picture");
    assert_eq!(a.alt, "Next, A picture");
}

#[test]
fn broken_bundles_are_refused_with_a_reason() {
    let mut f = Files::default();
    assert!(load(&mut f, "x.kpf").unwrap_err().contains("header.json"));
    f.put("x.kpf/header.json", r#"{"slideWidth": 200, "slideHeight": 100, "slideList": []}"#);
    assert!(load(&mut f, "x.kpf").unwrap_err().contains("no slides"));
    f.put("x.kpf/header.json", r#"{"slideWidth": 0, "slideHeight": 100, "slideList": ["a"]}"#);
    assert!(load(&mut f, "x.kpf").unwrap_err().contains("slide size"));
    // an unreadable slide file only costs that slide
    f.put("x.kpf/header.json", r#"{"slideWidth": 200, "slideHeight": 100, "slideList": ["a"]}"#);
    let deck = load(&mut f, "x.kpf").unwrap();
    assert!(deck.slides[0].error.is_some());
    let shots = render_deck(&deck, pages(), 20, 10, &raw).unwrap();
    assert!(shots[0].is_err());
    // and a PDF that is not one stops the deck
    assert!(render_deck(&deck, b"not a pdf".to_vec(), 20, 10, &raw).is_err());
}
