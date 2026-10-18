//! The book model: what an author edits and what the exporters consume.
//!
//! Design rules:
//! * Everything is plain data (serde), so the editor, the CLI, importers and scripts all
//!   speak the same language and a project is diff-friendly JSON.
//! * Objects live on fixed-size pages at absolute positions (the iBooks Author / PubCoder
//!   mental model) and are stacked by their order in `Page::objects` (last = on top).
//! * Interactivity is data too: an object has [`Binding`]s (`on tap -> actions`) rather than
//!   embedded scripts, so the editor can show, validate and refactor it.

use crate::geom::{Color, Rect, Size};
use serde::{Deserialize, Serialize};

pub const FORMAT_VERSION: u32 = 1;

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}
fn yes() -> bool {
    true
}
fn is_true(v: &bool) -> bool {
    *v
}
fn one() -> f32 {
    1.0
}
fn is_one(v: &f32) -> bool {
    (*v - 1.0).abs() < f32::EPSILON
}

// ---------------------------------------------------------------------------------------
// Book
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Book {
    pub format_version: u32,
    pub meta: Metadata,
    #[serde(default)]
    pub page_size: Size,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<FontFace>,
    /// Book-wide CSS appended after the built-in stylesheet (text styles live here).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub css: String,
    /// Book-wide JavaScript appended to the runtime.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub js: String,
    /// Master applied to every page that does not choose its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_master: Option<String>,
    /// Asset path of the cover image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masters: Vec<Master>,
    #[serde(default)]
    pub pages: Vec<Page>,
    /// Counter behind [`Book::new_id`]; persisted so ids never repeat.
    #[serde(default)]
    pub next_id: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Metadata {
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(default = "default_lang")]
    pub language: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub publisher: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rights: String,
    /// Stable publication identifier (a UUID is generated on first save when empty).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub identifier: String,
}

fn default_lang() -> String {
    "en".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FontFace {
    pub family: String,
    #[serde(default = "default_weight")]
    pub weight: u16,
    #[serde(default, skip_serializing_if = "is_default")]
    pub italic: bool,
    /// Asset path of the font file.
    pub src: String,
}

fn default_weight() -> u16 {
    400
}

impl Book {
    pub fn new(title: &str) -> Self {
        let mut book = Book {
            format_version: FORMAT_VERSION,
            meta: Metadata {
                title: title.to_string(),
                language: default_lang(),
                ..Default::default()
            },
            page_size: Size::default(),
            fonts: vec![],
            css: String::new(),
            js: String::new(),
            default_master: None,
            cover: None,
            masters: vec![],
            pages: vec![],
            next_id: 0,
        };
        let page = book.blank_page("Page 1");
        book.pages.push(page);
        book
    }

    /// A fresh, empty page with a unique id.
    pub fn blank_page(&mut self, title: &str) -> Page {
        Page {
            id: self.new_id("p"),
            title: title.to_string(),
            chapter: None,
            master: None,
            no_master: false,
            background: None,
            objects: vec![],
        }
    }

    /// Generates an id (`o12`, `p3`, ...) that is unique within the book.
    pub fn new_id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}{}", self.next_id)
    }

    /// Makes sure `next_id` is above every numeric id suffix already in use
    /// (needed after hand-editing or importing).
    pub fn sync_next_id(&mut self) {
        let mut max = self.next_id;
        let mut note = |id: &str| {
            let digits: String = id.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<Vec<_>>().into_iter().rev().collect();
            if let Ok(n) = digits.parse::<u64>() {
                max = max.max(n);
            }
        };
        for p in &self.pages {
            note(&p.id);
            walk_all(&p.objects, &mut |o| note(&o.id));
        }
        for m in &self.masters {
            note(&m.id);
            walk_all(&m.below, &mut |o| note(&o.id));
            walk_all(&m.above, &mut |o| note(&o.id));
        }
        self.next_id = max;
    }

    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages.iter().find(|p| p.id == id)
    }

    pub fn page_mut(&mut self, id: &str) -> Option<&mut Page> {
        self.pages.iter_mut().find(|p| p.id == id)
    }

    pub fn master(&self, id: &str) -> Option<&Master> {
        self.masters.iter().find(|m| m.id == id)
    }

    /// The master that applies to a page, honouring `no_master` and the book default.
    pub fn master_for(&self, page: &Page) -> Option<&Master> {
        if page.no_master {
            return None;
        }
        let id = page.master.as_deref().or(self.default_master.as_deref())?;
        self.master(id)
    }
}

// ---------------------------------------------------------------------------------------
// Pages and masters
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: String,
    /// Shown in the table of contents and the page navigator.
    #[serde(default)]
    pub title: String,
    /// When set, this page starts a table-of-contents entry with this label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter: Option<String>,
    /// Master override (otherwise the book's default master).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub no_master: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
    /// Bottom-to-top stacking order.
    #[serde(default)]
    pub objects: Vec<Object>,
}

/// Shared page furniture: headers, footers, page numbers, backgrounds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Master {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
    /// Drawn under the page's own objects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub below: Vec<Object>,
    /// Drawn over the page's own objects (page numbers, watermarks).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub above: Vec<Object>,
}

// ---------------------------------------------------------------------------------------
// Objects
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Object {
    /// Unique within the book; actions refer to objects by this id.
    pub id: String,
    /// Label shown in the layers panel.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub frame: Rect,
    #[serde(default, skip_serializing_if = "is_default")]
    pub rotation: f32,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
    /// Starts hidden; revealed by a Show/Toggle action.
    #[serde(default, skip_serializing_if = "is_default")]
    pub hidden: bool,
    /// Editor only: the object cannot be selected on the canvas.
    #[serde(default, skip_serializing_if = "is_default")]
    pub locked: bool,
    /// Group names that actions can address (`Target::Tag`), e.g. every item of one slide.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Alternative text for assistive technology.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alt: String,
    /// Purely decorative: hidden from assistive technology.
    #[serde(default, skip_serializing_if = "is_default")]
    pub decorative: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub appearance: Appearance,
    /// Extra CSS classes (escape hatch for power users).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub class: String,
    /// Extra inline CSS declarations (escape hatch for power users).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub css: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<Binding>,
    pub kind: Kind,
}

impl Object {
    pub fn new(id: impl Into<String>, name: impl Into<String>, frame: Rect, kind: Kind) -> Self {
        Object {
            id: id.into(),
            name: name.into(),
            frame,
            rotation: 0.0,
            opacity: 1.0,
            hidden: false,
            locked: false,
            tags: vec![],
            alt: String::new(),
            decorative: false,
            appearance: Appearance::default(),
            class: String::new(),
            css: String::new(),
            bindings: vec![],
            kind,
        }
    }

    pub fn children(&self) -> &[Object] {
        match &self.kind {
            Kind::Group(g) => &g.children,
            _ => &[],
        }
    }
}

/// Visits an object list and every descendant, depth first.
pub fn walk_all(objects: &[Object], f: &mut impl FnMut(&Object)) {
    for o in objects {
        f(o);
        walk_all(o.children(), f);
    }
}

/// Box styling available on every object.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Appearance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub radius: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Shadow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Border {
    pub color: Color,
    pub width: f32,
    #[serde(default)]
    pub style: BorderStyle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BorderStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    pub color: Color,
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub spread: f32,
}

// ---------------------------------------------------------------------------------------
// Object kinds
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    Text(TextBox),
    Image(ImageBox),
    Shape(ShapeBox),
    Button(Button),
    Gallery(Gallery),
    Quiz(Quiz),
    Media(Media),
    PanZoom(PanZoom),
    /// Raw HTML (+ script) for anything the built-in widgets do not cover.
    Html(HtmlEmbed),
    Group(Group),
}

impl Kind {
    /// Short human name used in the editor's layers panel and in diagnostics.
    pub fn label(&self) -> &'static str {
        match self {
            Kind::Text(_) => "Text",
            Kind::Image(_) => "Image",
            Kind::Shape(_) => "Shape",
            Kind::Button(_) => "Button",
            Kind::Gallery(_) => "Gallery",
            Kind::Quiz(_) => "Quiz",
            Kind::Media(_) => "Media",
            Kind::PanZoom(_) => "Pan & Zoom",
            Kind::Html(_) => "HTML",
            Kind::Group(_) => "Group",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextBox {
    /// Rich text as an HTML fragment (normalised to XHTML on export).
    pub html: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub valign: VAlign,
    #[serde(default, skip_serializing_if = "is_default")]
    pub padding: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<f32>,
    #[serde(default = "one_u8", skip_serializing_if = "is_one_u8")]
    pub columns: u8,
    #[serde(default, skip_serializing_if = "is_default")]
    pub column_gap: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_rule: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_align: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_indent: Option<f32>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub hyphens: bool,
    /// Overflowing text scrolls inside the box instead of being clipped.
    #[serde(default, skip_serializing_if = "is_default")]
    pub scrollable: bool,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub selectable: bool,
    /// When set, overflowing text flows into this linked text box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_box: Option<String>,
}

fn one_u8() -> u8 {
    1
}
fn is_one_u8(v: &u8) -> bool {
    *v == 1
}

impl TextBox {
    pub fn new(html: impl Into<String>) -> Self {
        TextBox {
            html: html.into(),
            valign: VAlign::Top,
            padding: 0.0,
            font_family: None,
            font_size: None,
            color: None,
            line_height: None,
            letter_spacing: None,
            columns: 1,
            column_gap: 0.0,
            column_rule: None,
            text_align: None,
            text_indent: None,
            hyphens: false,
            scrollable: false,
            selectable: true,
            next_box: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// Whole image visible inside the box.
    #[default]
    Contain,
    /// Image fills the box; overflow is cropped.
    Cover,
    /// Image is stretched to the box.
    Fill,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageBox {
    /// Asset path.
    pub src: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub fit: Fit,
    /// Extra zoom applied inside the frame (1 = none), with a pan offset in frame pixels.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub zoom: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub pan_x: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub pan_y: f32,
    /// Tap to open the image full screen.
    #[serde(default, skip_serializing_if = "is_default")]
    pub magnify: bool,
}

impl ImageBox {
    pub fn new(src: impl Into<String>) -> Self {
        ImageBox { src: src.into(), fit: Fit::Contain, zoom: 1.0, pan_x: 0.0, pan_y: 0.0, magnify: false }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeGeometry {
    #[default]
    Rect,
    Ellipse,
}

/// A plain box/ellipse; its look comes from the object's [`Appearance`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ShapeBox {
    #[serde(default, skip_serializing_if = "is_default")]
    pub geometry: ShapeGeometry,
    /// Repeating background image (asset path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GalleryItem {
    pub src: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub caption: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alt: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gallery {
    pub items: Vec<GalleryItem>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub arrows: bool,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub thumbnails: bool,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub captions: bool,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub fullscreen: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
}

impl Default for Gallery {
    fn default() -> Self {
        Gallery {
            items: vec![],
            title: String::new(),
            arrows: true,
            thumbnails: true,
            captions: true,
            fullscreen: true,
            accent: None,
            text_color: None,
            font_family: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuizLayout {
    /// One question at a time with previous/next arrows.
    #[default]
    Paged,
    /// All questions in one scrolling column.
    Scroll,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub correct: bool,
    /// Shown after the learner checks the quiz (why this answer is right or wrong).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub feedback: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    /// HTML.
    pub text: String,
    pub answers: Vec<Answer>,
    /// Rationale shown for the question as a whole after checking.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub explanation: String,
}

impl Question {
    /// More than one correct answer turns radio buttons into check boxes.
    pub fn is_multi(&self) -> bool {
        self.answers.iter().filter(|a| a.correct).count() > 1
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quiz {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub layout: QuizLayout,
    pub questions: Vec<Question>,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub show_missed: bool,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub allow_reset: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
}

impl Default for Quiz {
    fn default() -> Self {
        Quiz {
            title: String::new(),
            layout: QuizLayout::Paged,
            questions: vec![],
            show_missed: true,
            allow_reset: true,
            accent: None,
            text_color: None,
            font_family: None,
            font_size: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    #[default]
    Video,
    Audio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Media {
    #[serde(default, skip_serializing_if = "is_default")]
    pub media: MediaKind,
    pub src: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<String>,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub controls: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub autoplay: bool,
    #[serde(default, rename = "loop", skip_serializing_if = "is_default")]
    pub looping: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanZoom {
    pub src: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub pan: bool,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub zoom: bool,
    #[serde(default = "default_max_zoom")]
    pub max_zoom: f32,
}

fn default_max_zoom() -> f32 {
    4.0
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HtmlEmbed {
    pub html: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub scrollable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Group {
    /// Frames of children are relative to the group's frame.
    pub children: Vec<Object>,
}

// ---------------------------------------------------------------------------------------
// Interactivity
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// Tap / click on the object.
    Tap,
    /// The page finished loading.
    Load,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub on: Trigger,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// The object that owns the binding.
    This,
    Object(String),
    /// Every object on the page (or its master) carrying this tag.
    Tag(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    #[default]
    None,
    Fade,
    Zoom,
    SlideUp,
    SlideDown,
    SlideLeft,
    SlideRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effect {
    #[serde(default)]
    pub kind: EffectKind,
    #[serde(default = "default_duration")]
    pub duration_ms: u32,
}

fn default_duration() -> u32 {
    300
}

impl Default for Effect {
    fn default() -> Self {
        Effect { kind: EffectKind::None, duration_ms: default_duration() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    Show {
        targets: Vec<Target>,
        #[serde(default)]
        effect: Effect,
    },
    Hide {
        targets: Vec<Target>,
        #[serde(default)]
        effect: Effect,
    },
    Toggle {
        targets: Vec<Target>,
        #[serde(default)]
        effect: Effect,
    },
    GoToPage {
        page: String,
    },
    NextPage,
    PrevPage,
    OpenUrl {
        url: String,
    },
    /// JavaScript, for what the declarative actions cannot express.
    Script {
        code: String,
    },
}
