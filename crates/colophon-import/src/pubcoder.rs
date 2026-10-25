//! PubCoder (`.pubcoder`) importer.
//!
//! A `.pubcoder` file is a zip holding `Contents/project.xml` (every page and object as
//! `<SCProperty name type><val>` bags), `Contents/assets.sqlite` (asset id -> file path) and
//! `Contents/Resources/...` (the files). This reads them into a Colophon project folder.
//!
//! What is converted: pages, the default overlay (as a master), text, rectangles, images, buttons,
//! galleries, quizzes, movies, pan/zoom images, HTML "smart objects" (a page-number object
//! becomes a real page-number field), show/hide/toggle actions and the common jQuery
//! `$(".x").css("display", ...)` scripts (as tag actions), fonts and the book CSS.
//! Anything else becomes a visible placeholder and is listed in the report.

use colophon_core::assets::{kind_of, sanitize_file_name};
use colophon_core::geom::{Color, Rect};
use colophon_core::*;
use roxmltree::{Document, Node};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Msg(String),
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("not a PubCoder project: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("project.xml: {0}")]
    Xml(#[from] roxmltree::Error),
    #[error("assets.sqlite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Project(#[from] colophon_core::project::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub use crate::report::ImportReport;

type Props<'a> = HashMap<&'a str, &'a str>;

fn child<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

fn resolve_val<'a>(p: Node<'a, '_>) -> &'a str {
    let vals: Vec<Node<'a, '_>> = p.children().filter(|c| c.is_element() && c.tag_name().name() == "val").collect();
    if vals.is_empty() {
        return "";
    }
    // 1. Prefer val with o="2" (landscape/configured orientation) that has non-empty text
    if let Some(v) = vals.iter().find(|v| v.attribute("o") == Some("2") && v.text().is_some_and(|t| !t.trim().is_empty())) {
        return v.text().unwrap_or("");
    }
    // 2. If another val has non-empty text (e.g. animation properties set on o="0"), prefer it
    if let Some(v) = vals.iter().find(|v| v.text().is_some_and(|t| !t.trim().is_empty())) {
        return v.text().unwrap_or("");
    }
    // 3. If o="2" exists (even if empty), use it
    if let Some(v) = vals.iter().find(|v| v.attribute("o") == Some("2")) {
        return v.text().unwrap_or("");
    }
    // 4. Fall back to the first val
    vals[0].text().unwrap_or("")
}

fn props<'a>(n: Node<'a, '_>) -> Props<'a> {
    let mut m = HashMap::new();
    if let Some(sp) = child(n, "SCProperties") {
        for p in sp.children().filter(|c| c.is_element()) {
            if let Some(name) = p.attribute("name") {
                let v = resolve_val(p);
                m.entry(name).or_insert(v);
            }
        }
    }
    m
}

/// A simple `<properties><name>text</name>` value.
fn plain<'a>(n: Node<'a, '_>, name: &str) -> &'a str {
    child(n, "properties").and_then(|p| child(p, name)).and_then(|c| c.text()).unwrap_or("")
}

fn contained<'a, 'b>(n: Node<'a, 'b>) -> Vec<Node<'a, 'b>> {
    child(n, "contained-objects").map(|c| c.children().filter(|x| x.is_element()).collect()).unwrap_or_default()
}

/// Nodes of `list` ordered by an id list such as `"487,488,489"`.
fn ordered<'a, 'b>(list: &[Node<'a, 'b>], ids: &str) -> Vec<Node<'a, 'b>> {
    let wanted: Vec<&str> = ids.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if wanted.is_empty() {
        return list.to_vec();
    }
    wanted.iter().filter_map(|id| list.iter().find(|n| n.attribute("objectID") == Some(*id)).copied()).collect()
}

/// `"-33@1"` -> -33.0 (the part after `@` is a PubCoder layout flag).
fn num(s: &str) -> Option<f32> {
    s.split('@').next()?.trim().parse::<f32>().ok()
}

fn getf(p: &Props, key: &str) -> Option<f32> {
    p.get(key).and_then(|v| num(v))
}

fn flag(p: &Props, key: &str) -> bool {
    matches!(p.get(key).map(|s| s.trim()), Some("1" | "true"))
}

/// PubCoder colours are `RRGGBBTT` where the last byte is *transparency*.
fn color(s: &str) -> Option<Color> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 8 {
        return Color::parse(s);
    }
    let c = Color::parse(s)?;
    let alpha = 255 - c.a;
    (alpha > 0).then_some(Color::rgba(c.r, c.g, c.b, alpha))
}

fn opt_color(p: &Props, key: &str) -> Option<Color> {
    p.get(key).and_then(|v| color(v))
}

fn nonempty(s: Option<&&str>) -> Option<String> {
    s.map(|v| v.trim()).filter(|v| !v.is_empty()).map(String::from)
}

/// Plain strings become a paragraph; strings that already contain markup pass through.
fn rich(s: &str) -> String {
    if s.contains('<') {
        s.to_string()
    } else {
        format!("<p>{}</p>", colophon_core::xhtml::escape_text(s))
    }
}

fn effect(anim: &str, secs: &str) -> Effect {
    let a = anim.to_ascii_lowercase();
    let kind = if a.contains("fade") {
        EffectKind::Fade
    } else if a.contains("zoom") {
        EffectKind::Zoom
    } else if a.contains("up") {
        EffectKind::SlideUp
    } else if a.contains("down") {
        EffectKind::SlideDown
    } else if a.contains("left") {
        EffectKind::SlideLeft
    } else if a.contains("right") {
        EffectKind::SlideRight
    } else {
        EffectKind::None
    };
    let ms = secs.trim().parse::<f32>().map(|s| (s * 1000.0).round() as u32).unwrap_or(300);
    Effect { kind, duration_ms: ms.max(50) }
}

/// Converts `$(".a").css("display","none"); $(".b").css("display","block");` into tag actions.
/// Returns `None` when the script does anything else.
pub fn jquery_display_actions(code: &str) -> Option<Vec<Action>> {
    let mut out = vec![];
    for stmt in code.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let rest = stmt.strip_prefix("$(")?;
        let (sel, rest) = quoted(rest)?;
        let rest = rest.strip_prefix(')')?.trim_start().strip_prefix(".css(")?;
        let (prop, rest) = quoted(rest)?;
        let rest = rest.trim_start().strip_prefix(',')?.trim_start();
        let (val, rest) = quoted(rest)?;
        if prop != "display" || rest.trim() != ")" {
            return None;
        }
        let tag = sel.strip_prefix('.')?.to_string();
        if tag.is_empty() || tag.contains(|c: char| c.is_whitespace() || c == '.' || c == '#') {
            return None;
        }
        let targets = vec![Target::Tag(tag)];
        out.push(match val.as_str() {
            "none" => Action::Hide { targets, effect: Effect::default() },
            "block" | "flex" | "inline-block" => Action::Show { targets, effect: Effect::default() },
            _ => return None,
        });
    }
    (!out.is_empty()).then_some(out)
}

/// Reads a `'..'` or `".."` literal; returns it and the text after it.
fn quoted(s: &str) -> Option<(String, &str)> {
    let s = s.trim_start();
    let q = s.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let body = &s[1..];
    let end = body.find(q)?;
    Some((body[..end].to_string(), &body[end + 1..]))
}

#[derive(Debug, Clone)]
struct AssetRow {
    name: String,
    category: String,
    path: String,
    in_package: bool,
}

struct Importer<R: Read + Seek> {
    zip: ZipArchive<R>,
    rows: HashMap<String, AssetRow>,
    /// PubCoder asset id -> asset path in the new project.
    used: HashMap<String, String>,
    taken: HashSet<String>,
    assets_dir: PathBuf,
    report: ImportReport,
}

impl<R: Read + Seek> Importer<R> {
    /// Copies an asset into the project the first time it is used and returns its asset path.
    /// Like [`asset`](Self::asset), but looked up by the catalog path (`images/x.png`).
    fn asset_by_path(&mut self, path: &str) -> Option<String> {
        let id = self.rows.iter().find(|(_, r)| r.path == path).map(|(id, _)| id.clone())?;
        self.asset(&id)
    }

    fn asset(&mut self, id: &str) -> Option<String> {
        let id = id.trim();
        if id.is_empty() {
            return None;
        }
        if let Some(p) = self.used.get(id) {
            return Some(p.clone());
        }
        let Some(row) = self.rows.get(id).cloned() else {
            self.report.warn(format!("asset {id} is not in assets.sqlite"));
            return None;
        };
        let name = sanitize_file_name(&row.name);
        let dir = kind_of(&name).dir();
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (name.clone(), String::new()),
        };
        let mut rel = format!("{dir}/{name}");
        let mut n = 1;
        while self.taken.contains(&rel) {
            n += 1;
            rel = format!("{dir}/{stem}-{n}{ext}");
        }
        let target = self.assets_dir.join(&rel);
        if let Some(parent) = target.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                self.report.warn(format!("cannot create {}: {e}", parent.display()));
                return None;
            }
        }
        let entry = format!("Contents/Resources/{}", row.path);
        match self.zip.by_name(&entry) {
            Ok(mut f) => match File::create(&target).and_then(|mut out| io::copy(&mut f, &mut out)) {
                Ok(bytes) => {
                    self.report.assets += 1;
                    self.report.asset_bytes += bytes;
                }
                Err(e) => {
                    self.report.warn(format!("could not write {rel}: {e}"));
                    return None;
                }
            },
            Err(_) => {
                self.report.warn(format!("{} is missing from the project file", row.path));
                return None;
            }
        }
        self.taken.insert(rel.clone());
        self.used.insert(id.to_string(), rel.clone());
        Some(rel)
    }

    fn appearance(&self, p: &Props) -> Appearance {
        let mut a = Appearance::default();
        a.fill = opt_color(p, "viewBackgroundColor");
        if flag(p, "viewBorderEnabled") {
            if let Some(c) = opt_color(p, "viewBorderColor") {
                let w = getf(p, "viewBorderWidth").unwrap_or(1.0);
                if w > 0.0 {
                    a.border = Some(Border { color: c, width: w, style: BorderStyle::Solid });
                }
            }
            a.radius = getf(p, "viewBorderCornerRadius").unwrap_or(0.0);
        }
        if flag(p, "viewShadowOuterEnabled") {
            if let Some(c) = opt_color(p, "viewShadowOuterColor") {
                a.shadow = Some(Shadow {
                    color: c,
                    dx: getf(p, "viewShadowOuterDX").unwrap_or(0.0),
                    dy: getf(p, "viewShadowOuterDY").unwrap_or(0.0),
                    blur: getf(p, "viewShadowOuterBlur").unwrap_or(0.0),
                    spread: getf(p, "viewShadowOuterSpread").unwrap_or(0.0),
                });
            }
        }
        a
    }

    fn actions(&mut self, node: Node, onto: &mut Object) {
        for list in node.children().filter(|c| c.is_element() && c.tag_name().name() == "action-lists") {
            for al in list.children().filter(|c| c.is_element() && c.tag_name().name() == "SCActionList") {
                let handler = al.attribute("handlerName").unwrap_or("");
                let lp = props(al);
                let items = ordered(&contained(al), lp.get("actionsArray").copied().unwrap_or(""));
                let mut actions = vec![];
                for a in items {
                    let ap = props(a);
                    let tag = a.tag_name().name();
                    let target = |p: &Props| -> Target {
                        match p.get("actionTarget").map(|s| s.trim()) {
                            None | Some("") | Some("self") => Target::This,
                            Some(id) => Target::Object(format!("o{id}")),
                        }
                    };
                    match tag {
                        "SCActionShow" => actions.push(Action::Show {
                            targets: vec![target(&ap)],
                            effect: effect(ap.get("animationType").copied().unwrap_or(""), ap.get("effectDuration").copied().unwrap_or("0.3")),
                        }),
                        "SCActionHide" => actions.push(Action::Hide {
                            targets: vec![target(&ap)],
                            effect: effect(ap.get("animationType").copied().unwrap_or(""), ap.get("effectDuration").copied().unwrap_or("0.3")),
                        }),
                        "SCActionToggleVisibility" => actions.push(Action::Toggle {
                            targets: vec![target(&ap)],
                            effect: effect(ap.get("showAnimationType").copied().unwrap_or(""), ap.get("showEffectDuration").copied().unwrap_or("0.3")),
                        }),
                        "SCActionGotoPage" => match ap.get("targetPage").map(|t| t.trim()) {
                            Some(t) if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) => actions.push(Action::GoToPage { page: format!("p{t}") }),
                            _ => self.report.warn(format!("object {}: a go-to-page action has no target page and was skipped", onto.id)),
                        },
                        "SCActionRunJavaScript" => {
                            let code = ap.get("code").copied().unwrap_or("").trim();
                            if code.is_empty() {
                                continue;
                            }
                            match jquery_display_actions(code) {
                                Some(mut converted) => actions.append(&mut converted),
                                None => {
                                    self.report.warn(format!("object {}: a JavaScript action was kept as a script (it may rely on jQuery, which Colophon does not ship)", onto.id));
                                    actions.push(Action::Script { code: code.to_string() });
                                }
                            }
                        }
                        other => {
                            self.report.warn(format!("action type {other} is not supported and was skipped"));
                            *self.report.unsupported.entry(other.to_string()).or_default() += 1;
                        }
                    }
                }
                if actions.is_empty() {
                    continue;
                }
                let on = match handler {
                    "onTap" => Trigger::Tap,
                    "onLoad" => Trigger::Load,
                    other => {
                        self.report.warn(format!("event {other} is not supported; its actions were skipped"));
                        continue;
                    }
                };
                onto.bindings.push(Binding { on, actions });
            }
        }
    }

    fn object(&mut self, n: Node) -> Option<Object> {
        let tag = n.tag_name().name();
        let p = props(n);
        let id = format!("o{}", n.attribute("objectID").unwrap_or("0"));
        let label = plain(n, "label");
        let frame = Rect::new(getf(&p, "x").unwrap_or(0.0), getf(&p, "y").unwrap_or(0.0), getf(&p, "w").unwrap_or(100.0).max(1.0), getf(&p, "h").unwrap_or(50.0).max(1.0));

        let kind = match tag {
            "SCText" => {
                let mut t = TextBox::new(p.get("htmlText").copied().unwrap_or(""));
                t.valign = match p.get("vAlign").copied().unwrap_or("") {
                    "SCTextVAlignMiddle" => VAlign::Middle,
                    "SCTextVAlignBottom" => VAlign::Bottom,
                    _ => VAlign::Top,
                };
                t.padding = getf(&p, "padding").unwrap_or(0.0);
                t.font_family = nonempty(p.get("boxFontFamily"));
                t.font_size = getf(&p, "boxFontSize");
                t.color = opt_color(&p, "boxTextColor");
                t.line_height = getf(&p, "lineHeight3").filter(|v| *v > 0.0);
                t.letter_spacing = getf(&p, "letterSpacing").filter(|v| *v != 0.0);
                t.columns = getf(&p, "columnCount").map_or(1, |c| c.max(1.0) as u8);
                t.column_gap = getf(&p, "columnSpacing").unwrap_or(0.0);
                t.scrollable = flag(&p, "scrollable");
                t.selectable = p.get("selectable").is_none_or(|v| *v != "0");
                Kind::Text(t)
            }
            "SCRectangle" => Kind::Shape(ShapeBox { geometry: ShapeGeometry::Rect, pattern: nonempty(p.get("patternImageFile")).and_then(|a| self.asset(&a)) }),
            "SCImage" if p.get("image").is_none_or(|v| v.trim().is_empty()) => {
                // An image box with no picture in it (a template placeholder).
                *self.report.unsupported.entry("empty SCImage".to_string()).or_default() += 1;
                Kind::Shape(ShapeBox::default())
            }
            "SCImage" => {
                let src = self.asset(p.get("image").copied().unwrap_or("")).unwrap_or_default();
                let mut i = ImageBox::new(src);
                i.fit = if p.get("autoCropMode").is_some_and(|m| m.contains("fill")) { Fit::Cover } else { Fit::Contain };
                i.magnify = flag(&p, "isToMagnify");
                Kind::Image(i)
            }
            "SCPanZoomImage" => {
                let src = self.asset(p.get("image").copied().unwrap_or("")).unwrap_or_default();
                Kind::PanZoom(PanZoom { src, pan: p.get("enablePan").is_none_or(|v| *v != "0"), zoom: p.get("enableZoom").is_none_or(|v| *v != "0"), max_zoom: 4.0 })
            }
            "SCButton" => Kind::Button(Button {
                title: p.get("buttonTitle").copied().unwrap_or("").to_string(),
                font_family: nonempty(p.get("buttonTitleFontFamily")),
                font_size: getf(&p, "buttonTitleFontSize"),
                color: opt_color(&p, "buttonTitleTextColor"),
            }),
            "SCImageGallery" => {
                let items_nodes = ordered(&contained(n), p.get("imageGalleryItemArray").copied().unwrap_or(""));
                let mut items = vec![];
                for it in items_nodes {
                    let ip = props(it);
                    let Some(src) = self.asset(ip.get("image").copied().unwrap_or("")) else { continue };
                    let caption = ip.get("caption").copied().unwrap_or("").trim();
                    items.push(GalleryItem { src, caption: if caption.is_empty() { String::new() } else { rich(caption) }, alt: String::new() });
                }
                Kind::Gallery(Gallery {
                    items,
                    title: p.get("title").copied().unwrap_or("").to_string(),
                    arrows: p.get("showArrows").is_none_or(|v| *v != "0"),
                    thumbnails: p.get("showThumbnails").is_none_or(|v| *v != "0"),
                    captions: p.get("showCaptions").is_none_or(|v| *v != "0"),
                    fullscreen: p.get("showFullscreenControls").is_none_or(|v| *v != "0"),
                    accent: None,
                    text_color: opt_color(&p, "titleColor"),
                    font_family: nonempty(p.get("captionFont")),
                })
            }
            "SCQuiz" => {
                let qnodes = ordered(&contained(n), p.get("quizQuestionsArray").copied().unwrap_or(""));
                let mut questions = vec![];
                for (qi, qn) in qnodes.iter().enumerate() {
                    let qp = props(*qn);
                    let anodes = ordered(&contained(*qn), qp.get("quizAnswersArray").copied().unwrap_or(""));
                    let answers = anodes
                        .iter()
                        .map(|an| {
                            let ap = props(*an);
                            Answer {
                                id: format!("a{}", an.attribute("objectID").unwrap_or("0")),
                                text: rich(ap.get("QuizQuestionAnswerText").copied().unwrap_or("")),
                                correct: flag(&ap, "QuizQuestionAnswerIsCorrect"),
                                feedback: String::new(),
                            }
                        })
                        .collect();
                    questions.push(Question { id: format!("q{}-{}", n.attribute("objectID").unwrap_or("0"), qi + 1), text: rich(qp.get("quizQuestionText").copied().unwrap_or("")), answers, explanation: String::new() });
                }
                Kind::Quiz(Quiz {
                    title: p.get("QuizMultiTitle").copied().unwrap_or("").to_string(),
                    layout: if p.get("quizLayout").is_some_and(|l| *l == "paged") { QuizLayout::Paged } else { QuizLayout::Scroll },
                    questions,
                    show_missed: p.get("quizShowMissedAnswers").is_none_or(|v| *v != "0"),
                    allow_reset: p.get("quizEnableReset").is_none_or(|v| *v != "0"),
                    accent: None,
                    text_color: opt_color(&p, "quizTextColor"),
                    font_family: nonempty(p.get("QuizFontFamily")),
                    font_size: getf(&p, "QuizFontSize"),
                })
            }
            "SCMovie" => {
                let src = self.asset(p.get("movie").copied().unwrap_or("")).unwrap_or_default();
                let audio = kind_of(&src) == colophon_core::assets::AssetKind::Audio;
                Kind::Media(Media {
                    media: if audio { MediaKind::Audio } else { MediaKind::Video },
                    src,
                    poster: nonempty(p.get("moviePosterImage")).and_then(|a| self.asset(&a)),
                    controls: p.get("showMovieControls").is_none_or(|v| *v != "0"),
                    autoplay: flag(&p, "autoplay"),
                    looping: flag(&p, "loop"),
                    muted: flag(&p, "muted"),
                })
            }
            "SCSmartObject" => {
                let src = p.get("source").copied().unwrap_or("");
                if label == "PageNumber" || src.contains("page-num-display") {
                    // PubCoder draws page numbers with a script; Colophon has a real field.
                    let style = src.split("style=\"").nth(1).and_then(|s| s.split('"').next()).unwrap_or("text-align:right;font-size:18px;color:#333;font-weight:bold");
                    let mut t = TextBox::new(format!("<p style=\"margin:0;{style}\"><span data-field=\"page\">#</span></p>"));
                    t.selectable = false;
                    Kind::Text(t)
                } else {
                    Kind::Html(HtmlEmbed { html: src.to_string(), scrollable: flag(&p, "scrollable") })
                }
            }
            other => {
                *self.report.unsupported.entry(other.to_string()).or_default() += 1;
                self.report.warn(format!("{other} (object {id}) is not supported; a placeholder was added"));
                let mut t = TextBox::new(format!("<p style=\"margin:0;color:#b3261e\"><b>Not imported:</b> PubCoder {}{}</p>", colophon_core::xhtml::escape_text(other), if label.is_empty() { String::new() } else { format!(" “{}”", colophon_core::xhtml::escape_text(label)) }));
                t.padding = 8.0;
                Kind::Text(t)
            }
        };

        let mut o = Object::new(id, label, frame, kind);
        o.rotation = getf(&p, "rotation").unwrap_or(0.0);
        let op = getf(&p, "opacity").unwrap_or(1.0);
        o.opacity = if (0.0..1.0).contains(&op) { op } else { 1.0 };
        o.hidden = flag(&p, "hidden");
        o.locked = flag(&p, "isLocked");
        o.alt = p.get("alternativeText").copied().unwrap_or("").trim().to_string();
        o.decorative = flag(&p, "isDecorative");
        o.appearance = self.appearance(&p);
        o.css = p.get("customCssStyles").copied().unwrap_or("").trim().to_string();

        // Own styling that PubCoder keeps in dedicated properties.
        match tag {
            "SCRectangle" => {
                o.appearance.fill = opt_color(&p, "fillColor").or(o.appearance.fill);
                if let Some(c) = opt_color(&p, "rectBorderColor") {
                    let w = getf(&p, "rectBorderWidth").unwrap_or(0.0);
                    if w > 0.0 {
                        o.appearance.border = Some(Border { color: c, width: w, style: BorderStyle::Solid });
                    }
                }
                o.appearance.radius = getf(&p, "rectCornerRadius").unwrap_or(o.appearance.radius);
            }
            "SCButton" => {
                o.appearance.fill = opt_color(&p, "fillColor").or(o.appearance.fill);
                if let Some(c) = opt_color(&p, "rectBorderColor") {
                    let w = getf(&p, "rectBorderWidth").unwrap_or(0.0);
                    if w > 0.0 {
                        o.appearance.border = Some(Border { color: c, width: w, style: BorderStyle::Solid });
                    }
                }
                o.appearance.radius = getf(&p, "rectCornerRadius").unwrap_or(o.appearance.radius);
            }
            "SCQuiz" => {
                o.appearance.fill = opt_color(&p, "QuizBgColor").or(o.appearance.fill);
                if let Some(c) = opt_color(&p, "quizBorderColor") {
                    let w = getf(&p, "quizBorderWidth").unwrap_or(0.0);
                    if w > 0.0 {
                        o.appearance.border = Some(Border { color: c, width: w, style: BorderStyle::Solid });
                    }
                }
                o.appearance.radius = getf(&p, "quizCornerRadius").unwrap_or(0.0);
            }
            "SCImageGallery" => {
                o.appearance.fill = opt_color(&p, "backgroundColor").or(o.appearance.fill);
                if let Some(c) = opt_color(&p, "borderColor") {
                    o.appearance.border = Some(Border { color: c, width: 1.0, style: BorderStyle::Solid });
                }
            }
            _ => {}
        }

        if tag == "SCImage" && matches!(o.kind, Kind::Shape(_)) {
            o.appearance.fill = Some(Color::rgba(128, 128, 128, 40));
            o.appearance.border = Some(Border { color: Color::rgba(128, 128, 128, 160), width: 1.0, style: BorderStyle::Dashed });
            if o.name.is_empty() {
                o.name = "Empty image".into();
            }
        }

        // CSS classes double as tags, which is how decks (`dk-horiz`, `dk-horiz-s3`) are addressed.
        let classes = p.get("customCssClasses").copied().unwrap_or("").trim();
        if !classes.is_empty() {
            o.class = classes.to_string();
            o.tags = classes.split_whitespace().map(String::from).collect();
        }
        self.actions(n, &mut o);
        Some(o)
    }

    fn objects(&mut self, page: Node) -> Vec<Object> {
        let Some(objs) = child(page, "objects") else { return vec![] };
        let mut out = vec![];
        for n in objs.children().filter(|c| c.is_element()) {
            if let Some(o) = self.object(n) {
                self.report.objects += 1;
                out.push(o);
            }
        }
        out
    }
}

/// Imports `src` (a `.pubcoder` file) into a new project folder `dest`.
pub fn import(src: &Path, dest: &Path) -> Result<ImportReport> {
    let file = File::open(src).map_err(|source| Error::Io { path: src.to_path_buf(), source })?;
    let mut zip = ZipArchive::new(BufReader::new(file))?;

    let mut xml = String::new();
    zip.by_name("Contents/project.xml")
        .map_err(|_| Error::Msg("Contents/project.xml is missing; this does not look like a PubCoder project".into()))?
        .read_to_string(&mut xml)
        .map_err(|source| Error::Io { path: src.to_path_buf(), source })?;

    // assets.sqlite must be a real file for SQLite.
    let tmp = tempfile::tempdir().map_err(|source| Error::Io { path: src.to_path_buf(), source })?;
    let db_path = tmp.path().join("assets.sqlite");
    {
        let mut entry = zip.by_name("Contents/assets.sqlite").map_err(|_| Error::Msg("Contents/assets.sqlite is missing".into()))?;
        let mut out = File::create(&db_path).map_err(|source| Error::Io { path: db_path.clone(), source })?;
        io::copy(&mut entry, &mut out).map_err(|source| Error::Io { path: db_path.clone(), source })?;
    }
    let mut rows = HashMap::new();
    {
        let db = rusqlite::Connection::open_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut q = db.prepare("select assetid, name, category, path, includeInPackage from asset")?;
        let it = q.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                AssetRow { name: r.get::<_, Option<String>>(1)?.unwrap_or_default(), category: r.get::<_, Option<String>>(2)?.unwrap_or_default(), path: r.get::<_, Option<String>>(3)?.unwrap_or_default(), in_package: r.get::<_, Option<i64>>(4)?.unwrap_or(0) != 0 },
            ))
        })?;
        for r in it {
            let (id, row) = r?;
            rows.insert(id, row);
        }
    }

    let doc = Document::parse(&xml)?;
    let root = doc.root_element();
    let rp = props(root);
    let rattrs = child(root, "properties");

    // Project folder.
    let title = rp.get("bookTitle").copied().unwrap_or("Imported book").to_string();
    let mut project = Project::create(dest, &title)?;
    let mut book = Book::new(&title);
    book.pages.clear();

    // Page size from the current target device.
    let cur_dev = rattrs.and_then(|p| child(p, "currentTargetDeviceID")).and_then(|c| c.text()).unwrap_or("1");
    let mut size = (1024.0, 768.0);
    if let Some(devs) = child(root, "targets").and_then(|t| child(t, "devices")) {
        let dev = devs.children().filter(|c| c.is_element()).find(|d| plain(*d, "id") == cur_dev).or_else(|| devs.children().find(|c| c.is_element()));
        if let Some(d) = dev {
            if let (Ok(w), Ok(h)) = (plain(d, "screenWidth").parse::<f32>(), plain(d, "screenHeight").parse::<f32>()) {
                size = (w, h);
            }
        }
    }
    book.page_size = colophon_core::Size { w: size.0, h: size.1 };

    book.meta.title = title.clone();
    book.meta.authors = rp.get("bookAuthor").map(|a| a.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    book.meta.publisher = rp.get("bookPublisher").copied().unwrap_or("").to_string();
    book.meta.description = rp.get("bookDescription").copied().filter(|d| *d != "Powered by PubCoder").unwrap_or("").to_string();
    book.meta.rights = rp.get("bookRights").copied().unwrap_or("").to_string();
    if let Some(l) = rp.get("bookLanguage").filter(|l| !l.trim().is_empty()) {
        book.meta.language = l.trim().to_string();
    }
    book.css = rp.get("customCssStyles").copied().unwrap_or("").to_string();

    let mut imp = Importer { zip, rows, used: HashMap::new(), taken: HashSet::new(), assets_dir: project.assets_dir(), report: ImportReport::default() };
    imp.report.title = title;
    imp.report.page_size = size;
    if !rp.get("customJavascript").copied().unwrap_or("").trim().is_empty() {
        imp.report.warn("the project has custom JavaScript, which was not imported");
    }

    // Overlays become masters; the default overlay applies to every page.
    for (i, ov) in child(root, "overlayPages").map(|o| o.children().filter(|c| c.is_element()).collect::<Vec<_>>()).unwrap_or_default().into_iter().enumerate() {
        let objects = imp.objects(ov);
        if objects.is_empty() {
            continue;
        }
        let name = if plain(ov, "name").is_empty() { format!("Overlay {}", i + 1) } else { plain(ov, "name").to_string() };
        let id = format!("m{}", ov.attribute("objectID").unwrap_or("0"));
        let is_default = ov.attribute("objectID") == Some("1") || name == "Default Overlay";
        if is_default || book.default_master.is_none() {
            book.default_master.get_or_insert(id.clone());
        }
        book.masters.push(Master { id, name, background: None, below: objects, above: vec![] });
        if !is_default {
            imp.report.warn("an overlay other than the default one was imported as a master but is not applied to any page");
        }
    }

    // Pages.
    for pg in child(root, "pages").map(|p| p.children().filter(|c| c.is_element()).collect::<Vec<_>>()).unwrap_or_default() {
        let pp = props(pg);
        let name = plain(pg, "name");
        let mut title = pp.get("pageTitle").copied().unwrap_or("").trim().to_string();
        if title.is_empty() {
            title = name.to_string();
        }
        let page = Page {
            id: format!("p{}", pg.attribute("objectID").unwrap_or("0")),
            title,
            chapter: nonempty(pp.get("chapterName")),
            master: None,
            no_master: false,
            background: None,
            objects: imp.objects(pg),
        };
        book.pages.push(page);
        imp.report.pages += 1;
    }
    if book.pages.is_empty() {
        return Err(Error::Msg("the project has no pages".into()));
    }

    // Files that are only mentioned inside rich text, embedded HTML or the book CSS (not by an object's
    // picture field) still belong to the book: bring them along so nothing dangles after a round trip.
    for rel in book.asset_refs() {
        if !imp.assets_dir.join(&rel).is_file() {
            imp.asset_by_path(&rel);
        }
    }

    // The cover and the exact font families that Colophon itself wrote (PubCoder's catalog has no place for them).
    if let Some(id) = rp.get("colophonCover").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        book.cover = imp.asset(id);
    }
    let mut fonts_restored = false;
    if let Some(list) = rp.get("colophonFonts").and_then(|j| serde_json::from_str::<Vec<serde_json::Value>>(j).ok()) {
        for f in list {
            let Some(id) = f["id"].as_str() else { continue };
            if let Some(src) = imp.asset(id) {
                book.fonts.push(FontFace {
                    family: f["family"].as_str().unwrap_or("").to_string(),
                    weight: f["weight"].as_u64().unwrap_or(400) as u16,
                    italic: f["italic"].as_bool().unwrap_or(false),
                    src,
                });
                fonts_restored = true;
            }
        }
    }

    // Fonts: those the package ships, plus any whose name the project uses.
    let rows: Vec<(String, AssetRow)> = imp.rows.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut fonts: Vec<(String, String)> = vec![];
    for (id, row) in rows.iter().filter(|(_, r)| r.category == "font" && !fonts_restored) {
        let stem = row.name.rsplit_once('.').map_or(row.name.as_str(), |(s, _)| s).to_string();
        if (row.in_package || xml.contains(&stem) || book.css.contains(&stem)) && !stem.is_empty() {
            fonts.push((id.clone(), stem));
        }
    }
    fonts.sort_by(|a, b| a.1.cmp(&b.1));
    for (id, stem) in fonts {
        if let Some(src) = imp.asset(&id) {
            book.fonts.push(FontFace { family: stem, weight: 400, italic: false, src });
        }
    }

    // Cover: the first image of the first page, if it is a full-page picture.
    book.sync_next_id();
    let report = imp.report;
    project.book = book;
    project.save()?;
    drop(tmp);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_colours() {
        assert_eq!(num("-33@1"), Some(-33.0));
        assert_eq!(num("12.5"), Some(12.5));
        assert_eq!(num(""), None);
        // Last byte is transparency: 00 = opaque, FF = invisible.
        assert_eq!(color("01A4BD00"), Some(Color::rgb(1, 164, 189)));
        assert_eq!(color("000000FF"), None);
        assert_eq!(color("FFFFFF80").unwrap().a, 127);
    }

    #[test]
    fn jquery_display_scripts_become_tag_actions() {
        let a = jquery_display_actions(r#"$(".dk-horiz").css("display","none"); $(".dk-horiz-s14").css("display","block");"#).unwrap();
        assert_eq!(a.len(), 2);
        assert_eq!(a[0], Action::Hide { targets: vec![Target::Tag("dk-horiz".into())], effect: Effect::default() });
        assert_eq!(a[1], Action::Show { targets: vec![Target::Tag("dk-horiz-s14".into())], effect: Effect::default() });
        // Anything else stays a script.
        assert!(jquery_display_actions(r#"$(".x").css("color","red");"#).is_none());
        assert!(jquery_display_actions(r#"alert(1);"#).is_none());
        assert!(jquery_display_actions(r##"$("#id").css("display","none");"##).is_none());
        assert!(jquery_display_actions("").is_none());
    }

    #[test]
    fn effects_and_rich_text() {
        assert_eq!(effect("fadeIn", "0.4"), Effect { kind: EffectKind::Fade, duration_ms: 400 });
        assert_eq!(effect("", "1").kind, EffectKind::None);
        assert_eq!(rich("a & b"), "<p>a &amp; b</p>");
        assert_eq!(rich("<b>x</b>"), "<b>x</b>");
    }
}
