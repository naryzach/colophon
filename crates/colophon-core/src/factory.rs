//! Default objects: what "Insert > Text/Image/Quiz/..." creates.
//!
//! Keeping this in the core means every front end (desktop app, browser editor, scripts)
//! inserts exactly the same thing.

use crate::geom::{Color, Rect};
use crate::model::*;

/// An asset the new object should show, with its pixel size when known.
#[derive(Debug, Clone)]
pub struct AssetRef {
    pub path: String,
    pub size: Option<(u32, u32)>,
}

pub const KINDS: &[&str] = &["text", "rect", "ellipse", "image", "button", "gallery", "quiz", "media", "panzoom", "html"];

/// Scales (w, h) to fit inside (max_w, max_h) without enlarging past `max_*`.
fn fit(size: Option<(u32, u32)>, max_w: f32, max_h: f32) -> (f32, f32) {
    match size {
        Some((w, h)) if w > 0 && h > 0 => {
            let s = (max_w / w as f32).min(max_h / h as f32).min(1.0);
            ((w as f32 * s).round(), (h as f32 * s).round())
        }
        _ => (max_w, max_h * 0.75),
    }
}

fn centered(book: &Book, w: f32, h: f32) -> Rect {
    Rect::new(((book.page_size.w - w) / 2.0).round(), ((book.page_size.h - h) / 2.0).round(), w, h)
}

fn label(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file).replace(['-', '_'], " ")
}

/// Creates a new, centered object of the given kind with a fresh id.
/// `assets` supplies the image/video/audio files for the kinds that need them.
pub fn new_object(book: &mut Book, kind: &str, assets: &[AssetRef]) -> Result<Object, String> {
    let need = |n: usize| -> Result<(), String> {
        if assets.len() >= n { Ok(()) } else { Err(format!("a {kind} needs a file (choose one first)")) }
    };
    let id = book.new_id("o");
    let (name, frame, k) = match kind {
        "text" => (
            "Text",
            centered(book, 420.0, 120.0),
            Kind::Text(TextBox::new("<p>Double-click to edit this text.</p>")),
        ),
        "rect" | "ellipse" => {
            let geometry = if kind == "ellipse" { ShapeGeometry::Ellipse } else { ShapeGeometry::Rect };
            let name = if kind == "ellipse" { "Ellipse" } else { "Rectangle" };
            (name, centered(book, 240.0, if kind == "ellipse" { 240.0 } else { 140.0 }), Kind::Shape(ShapeBox { geometry, pattern: None }))
        }
        "image" => {
            need(1)?;
            let a = &assets[0];
            let (w, h) = fit(a.size, 640.0, 480.0);
            (
                "Image",
                centered(book, w, h),
                Kind::Image(ImageBox::new(a.path.clone())),
            )
        }
        "button" => (
            "Button",
            centered(book, 180.0, 52.0),
            Kind::Button(Button { title: "Button".into(), font_family: None, font_size: Some(18.0), color: Some(Color::WHITE) }),
        ),
        "gallery" => {
            need(1)?;
            let items = assets.iter().map(|a| GalleryItem { src: a.path.clone(), caption: String::new(), alt: label(&a.path) }).collect();
            ("Gallery", centered(book, 560.0, 480.0), Kind::Gallery(Gallery { items, ..Default::default() }))
        }
        "quiz" => {
            let ans = |n: u32, text: &str, correct: bool| Answer { id: format!("a{n}"), text: text.into(), correct, feedback: String::new() };
            let quiz = Quiz {
                title: "Quiz".into(),
                questions: vec![Question {
                    id: "q1".into(),
                    text: "<p>Question text goes here.</p>".into(),
                    answers: vec![ans(1, "Correct answer", true), ans(2, "Another answer", false), ans(3, "A third answer", false)],
                    explanation: String::new(),
                }],
                ..Default::default()
            };
            ("Quiz", centered(book, 560.0, 420.0), Kind::Quiz(quiz))
        }
        "media" => {
            need(1)?;
            let a = &assets[0];
            let audio = matches!(crate::assets::kind_of(&a.path), crate::assets::AssetKind::Audio);
            let (w, h) = if audio { (420.0, 54.0) } else { fit(a.size.or(Some((16, 9))), 640.0, 360.0) };
            let media = Media {
                media: if audio { MediaKind::Audio } else { MediaKind::Video },
                src: a.path.clone(),
                poster: None,
                controls: true,
                autoplay: false,
                looping: false,
                muted: false,
            };
            ("Media", centered(book, w, h), Kind::Media(media))
        }
        "panzoom" => {
            need(1)?;
            let a = &assets[0];
            let (w, h) = fit(a.size, 640.0, 480.0);
            ("Pan & Zoom", centered(book, w, h), Kind::PanZoom(PanZoom { src: a.path.clone(), pan: true, zoom: true, max_zoom: 4.0 }))
        }
        "html" => (
            "HTML",
            centered(book, 420.0, 200.0),
            Kind::Html(HtmlEmbed { html: "<div style=\"padding:16px\">Custom HTML</div>".into(), scrollable: false }),
        ),
        other => return Err(format!("unknown object kind {other:?}")),
    };
    let mut o = Object::new(id, name, frame, k);
    match kind {
        "rect" | "ellipse" => o.appearance.fill = Some(Color::rgb(0xd9, 0xe2, 0xe6)),
        "button" => {
            o.appearance.fill = Some(Color::rgb(0x0b, 0x6e, 0x7a));
            o.appearance.radius = 10.0;
        }
        "image" | "panzoom" => {
            if let Some(a) = assets.first() {
                o.name = label(&a.path);
                o.alt = label(&a.path);
            }
        }
        _ => {}
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_builds_and_validates() {
        let mut b = Book::new("T");
        let img = [AssetRef { path: "images/a-b.png".into(), size: Some((2000, 1000)) }];
        for kind in KINDS {
            let o = new_object(&mut b, kind, &img).unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert!(o.frame.w > 0.0 && o.frame.h > 0.0);
            assert!(!o.frame.overflows(b.page_size), "{kind} should start inside the page");
            let json = serde_json::to_string(&o).unwrap();
            assert_eq!(serde_json::from_str::<Object>(&json).unwrap(), o);
        }
    }

    #[test]
    fn images_keep_their_aspect_ratio_and_ids_are_unique() {
        let mut b = Book::new("T");
        let a = [AssetRef { path: "images/wide.png".into(), size: Some((3000, 1000)) }];
        let o1 = new_object(&mut b, "image", &a).unwrap();
        let o2 = new_object(&mut b, "image", &a).unwrap();
        assert_ne!(o1.id, o2.id);
        assert_eq!((o1.frame.w, o1.frame.h), (640.0, 213.0));
        assert_eq!(o1.alt, "wide");
    }

    #[test]
    fn asset_kinds_need_files() {
        let mut b = Book::new("T");
        assert!(new_object(&mut b, "image", &[]).is_err());
        assert!(new_object(&mut b, "nonsense", &[]).is_err());
    }
}
