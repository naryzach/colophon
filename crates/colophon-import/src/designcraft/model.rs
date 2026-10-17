//! The subset of DesignCraft's `document.json` that the importer reads.
//!
//! These are Colophon's own, deliberately forgiving declarations of the public schema: every
//! field has a default and unknown fields are ignored, so documents from newer DesignCraft
//! releases keep importing (what the importer does not understand is reported, not fatal).
//!
//! Field names and the shape of the data follow the serde model published by DesignCraft
//! (`crates/doc`, `crates/color`, `crates/geom`, `crates/format` at
//! <https://github.com/storytold/designcraft>, commit fc36957fe05f38a6976df4734d52b9250cd54a2c,
//! format version 3). DesignCraft is Copyright (c) 2026 ArtCraft Team and the DesignCraft
//! contributors, licensed under MIT OR Apache-2.0. No DesignCraft code is copied here; only the
//! names of the persisted fields are mirrored so that its files can be read.

use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::collections::BTreeMap;

/// Reads a field, falling back to its default when the stored value has an unexpected shape
/// (a newer DesignCraft may change the representation of something this importer only skims).
fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let v = Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

fn one_f32() -> f32 {
    1.0
}
fn one_f64() -> f64 {
    1.0
}
fn identity() -> [f64; 6] {
    [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
}
fn none_swatch() -> String {
    "[None]".into()
}
fn black_swatch() -> String {
    "[Black]".into()
}
fn solid_weight() -> f64 {
    1.0
}
fn auto_leading_default() -> f64 {
    1.2
}

// ---------------------------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Document {
    pub title: String,
    pub settings: Settings,
    pub spreads: Vec<Spread>,
    pub parents: Vec<Spread>,
    pub layers: Vec<Layer>,
    pub stories: BTreeMap<String, Story>,
    pub styles: Styles,
    pub swatches: Vec<Swatch>,
    pub sections: Vec<Section>,
    pub assets: BTreeMap<String, Asset>,
    pub hyperlinks: Vec<Hyperlink>,
    pub bookmarks: Vec<Bookmark>,
    pub conditions: Vec<Condition>,
    pub footnote_options: FootnoteOptions,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub page_width: f64,
    pub page_height: f64,
    /// `print`, `web` or `mobile`.
    pub intent: String,
    pub global_light: f64,
    pub right_to_left_binding: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Layer {
    pub id: u64,
    pub name: String,
    pub visible: bool,
}

impl Default for Layer {
    fn default() -> Self {
        Layer { id: 0, name: String::new(), visible: true }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Condition {
    pub name: String,
    pub visible: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FootnoteOptions {
    /// Number style of the reference marks (`arabic`, `lowerRoman`, ...).
    pub style: String,
    pub start_at: u32,
    pub prefix: String,
    pub suffix: String,
    /// Where the prefix and suffix apply: `none`, `reference`, `text`, `both`.
    pub affix_in: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Section {
    pub start: usize,
    pub start_number: Option<u32>,
    pub style: String,
    pub prefix: String,
    pub marker: String,
    pub include_prefix: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Asset {
    pub id: u64,
    pub name: String,
    pub mime: String,
}

// ---------------------------------------------------------------------------------------------
// Spreads, pages
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Spread {
    pub id: u64,
    pub pages: Vec<Page>,
    pub items: Vec<Item>,
    pub parent: Option<ParentInfo>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ParentInfo {
    pub prefix: String,
    pub name: String,
    pub based_on: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Page {
    pub id: u64,
    pub width: f64,
    pub height: f64,
    /// Left edge of the page in spread coordinates.
    pub x: f64,
    pub parent: Option<u64>,
    /// `single`, `left` or `right`.
    pub side: String,
    pub overridden: Vec<u64>,
    pub show_parent_items: bool,
}

impl Default for Page {
    fn default() -> Self {
        Page { id: 0, width: 612.0, height: 792.0, x: 0.0, parent: None, side: "single".into(), overridden: vec![], show_parent_items: true }
    }
}

// ---------------------------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Item {
    pub id: u64,
    pub name: String,
    pub layer: u64,
    /// `rectangle`, `oval`, `polygon`, `graphicLine`, `path` or `group`.
    pub shape: String,
    pub path: PathData,
    #[serde(default = "identity")]
    pub xf: [f64; 6],
    pub fill: Fill,
    #[serde(default = "Stroke::none")]
    pub stroke: Stroke,
    #[serde(deserialize_with = "lenient")]
    pub corners: Corners,
    #[serde(default = "one_f32")]
    pub opacity: f32,
    /// `Normal`, `Multiply`, ... (kept as raw JSON so an unknown representation cannot fail the import).
    pub blend: Value,
    #[serde(deserialize_with = "lenient")]
    pub effects: Effects,
    #[serde(deserialize_with = "lenient")]
    pub wrap: Wrap,
    pub hidden: bool,
    pub nonprinting: bool,
    pub content: Content,
    pub overrides: Option<u64>,
    pub label: String,
    pub alt_text: String,
    #[serde(deserialize_with = "lenient")]
    pub export_options: ExportOptions,
    pub form_field: Option<Value>,
    pub media: Option<Media>,
    /// A button's On Release action; interpreted by the importer so unknown kinds can be reported.
    pub button: Option<Value>,
    pub states: Vec<String>,
    pub active_state: usize,
    pub flex: Option<Value>,
}

impl Default for Item {
    fn default() -> Self {
        Item {
            id: 0,
            name: String::new(),
            layer: 0,
            shape: "rectangle".into(),
            path: PathData::default(),
            xf: identity(),
            fill: Fill::default(),
            stroke: Stroke::none(),
            corners: Corners::default(),
            opacity: 1.0,
            blend: Value::Null,
            effects: Effects::default(),
            wrap: Wrap::default(),
            hidden: false,
            nonprinting: false,
            content: Content::Unassigned,
            overrides: None,
            label: String::new(),
            alt_text: String::new(),
            export_options: ExportOptions::default(),
            form_field: None,
            media: None,
            button: None,
            states: vec![],
            active_state: 0,
            flex: None,
        }
    }
}

impl Item {
    pub fn children(&self) -> &[Item] {
        match &self.content {
            Content::Group { items } => items,
            _ => &[],
        }
    }

    pub fn is_group(&self) -> bool {
        self.shape == "group" && matches!(self.content, Content::Group { .. })
    }

    pub fn blend_is_normal(&self) -> bool {
        match &self.blend {
            Value::Null => true,
            Value::String(s) => s.eq_ignore_ascii_case("normal"),
            _ => false,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PathData {
    pub subpaths: Vec<SubPath>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SubPath {
    pub anchors: Vec<Anchor>,
    pub closed: bool,
}

/// One anchor with absolute handle positions; a missing handle sits on the point itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub p: [f64; 2],
    pub h_in: [f64; 2],
    pub h_out: [f64; 2],
}

impl<'de> Deserialize<'de> for Anchor {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let pt = |v: Option<&Value>| -> Option<[f64; 2]> {
            let v = v?;
            if let Some(a) = v.as_array() {
                return Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?]);
            }
            Some([v.get("x")?.as_f64()?, v.get("y")?.as_f64()?])
        };
        let p = pt(v.get("p")).ok_or_else(|| serde::de::Error::custom("anchor without a point"))?;
        Ok(Anchor { p, h_in: pt(v.get("in")).unwrap_or(p), h_out: pt(v.get("out")).unwrap_or(p) })
    }
}

impl Anchor {
    pub fn has_handles(&self) -> bool {
        self.h_in != self.p || self.h_out != self.p
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Fill {
    pub swatch: String,
    pub tint: f32,
    pub gradient_angle: Option<f64>,
    pub gradient_vector: Option<[f64; 4]>,
}

impl Default for Fill {
    fn default() -> Self {
        Fill { swatch: none_swatch(), tint: 1.0, gradient_angle: None, gradient_vector: None }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stroke {
    pub swatch: String,
    pub tint: f32,
    #[serde(default = "solid_weight")]
    pub weight: f64,
    #[serde(rename = "type", deserialize_with = "lenient")]
    pub kind: StrokeType,
    /// `center`, `inside` or `outside`.
    pub align: String,
    pub cap: String,
    pub join: String,
    pub miter_limit: f64,
    pub start: String,
    pub end: String,
    pub gradient_angle: Option<f64>,
    pub gradient_vector: Option<[f64; 4]>,
}

impl Default for Stroke {
    /// The default of a stroke object that is present but sparse is DesignCraft's: 1 pt black.
    fn default() -> Self {
        Stroke {
            swatch: black_swatch(),
            tint: 1.0,
            weight: 1.0,
            kind: StrokeType::Solid,
            align: "center".into(),
            cap: "butt".into(),
            join: "miter".into(),
            miter_limit: 4.0,
            start: "none".into(),
            end: "none".into(),
            gradient_angle: None,
            gradient_vector: None,
        }
    }
}

impl Stroke {
    pub fn none() -> Self {
        Stroke { swatch: none_swatch(), ..Stroke::default() }
    }

    pub fn is_none(&self) -> bool {
        self.swatch == "[None]" || self.weight <= 0.0 || !self.weight.is_finite()
    }

    pub fn has_arrowheads(&self) -> bool {
        !(self.start.is_empty() || self.start == "none") || !(self.end.is_empty() || self.end == "none")
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StrokeType {
    #[default]
    Solid,
    Dashed {
        #[serde(default)]
        pattern: Vec<f64>,
    },
    Dotted,
    /// Thick-thin, wavy, hashed, stripes and named custom styles.
    #[serde(other)]
    Other,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Corners {
    pub corners: Vec<Corner>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Corner {
    /// `none`, `rounded`, `inverseRounded`, `inset`, `bevel`, `fancy`.
    pub shape: String,
    pub size: f64,
}

impl Corner {
    pub fn is_none(&self) -> bool {
        self.shape.is_empty() || self.shape == "none" || self.size <= 0.0
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Effects {
    pub drop_shadow: DropShadow,
    pub feather: f64,
    pub inner_shadow: OnFlag,
    pub outer_glow: OnFlag,
    pub gradient_feather: OnFlag,
    pub inner_glow: OnFlag,
    pub bevel: OnFlag,
    pub satin: OnFlag,
    pub directional_feather: OnFlag,
}

impl Effects {
    /// Names of the enabled effects Colophon cannot draw.
    pub fn unsupported(&self) -> Vec<&'static str> {
        let mut v = vec![];
        if self.feather > 0.0 {
            v.push("feather");
        }
        for (flag, name) in [
            (&self.inner_shadow, "inner shadow"),
            (&self.outer_glow, "outer glow"),
            (&self.gradient_feather, "gradient feather"),
            (&self.inner_glow, "inner glow"),
            (&self.bevel, "bevel and emboss"),
            (&self.satin, "satin"),
            (&self.directional_feather, "directional feather"),
        ] {
            if flag.on {
                v.push(name);
            }
        }
        v
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct OnFlag {
    pub on: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DropShadow {
    pub on: bool,
    pub color: String,
    pub opacity: f32,
    pub angle: f64,
    pub global_light: bool,
    pub distance: f64,
    pub size: f64,
    pub spread: f64,
}

impl Default for DropShadow {
    fn default() -> Self {
        DropShadow { on: false, color: black_swatch(), opacity: 0.75, angle: 120.0, global_light: false, distance: 7.0, size: 5.0, spread: 0.0 }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Wrap {
    /// `none`, `boundingBox`, `contour`, `jumpObject`, `jumpToNextColumn`.
    pub mode: String,
}

impl Default for Wrap {
    fn default() -> Self {
        Wrap { mode: "none".into() }
    }
}

impl Wrap {
    pub fn active(&self) -> bool {
        !self.mode.is_empty() && self.mode != "none"
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExportOptions {
    /// Tagged PDF: the object is decoration, not content.
    pub artifact: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Media {
    pub play_on_page_load: bool,
    #[serde(rename = "loop")]
    pub looping: bool,
    pub controls: bool,
    pub poster: Option<u64>,
}

// ---------------------------------------------------------------------------------------------
// Frame content
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Content {
    #[default]
    Unassigned,
    Text(TextFrame),
    Graphic(Graphic),
    Group {
        #[serde(default)]
        items: Vec<Item>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextFrame {
    pub story: u64,
    pub options: TextFrameOptions,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextFrameOptions {
    pub columns: u32,
    pub gutter: f64,
    pub balance_columns: bool,
    /// Top, left, bottom, right.
    pub inset: [f64; 4],
    /// `top`, `center`, `bottom` or `justify`.
    pub vertical_justification: String,
    pub column_rule: bool,
    /// Type on a path.
    pub path: Option<Value>,
}

impl Default for TextFrameOptions {
    fn default() -> Self {
        TextFrameOptions { columns: 1, gutter: 12.0, balance_columns: false, inset: [0.0; 4], vertical_justification: "top".into(), column_rule: false, path: None }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Graphic {
    pub asset: u64,
    /// Natural size in points.
    pub size: (f64, f64),
    /// Graphic space to frame inner space.
    #[serde(default = "identity")]
    pub xf: [f64; 6],
    pub clip: Option<Value>,
}

// ---------------------------------------------------------------------------------------------
// Stories and text attributes
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Story {
    pub id: u64,
    pub text: String,
    pub paras: Vec<ParaFormat>,
    pub chars: Vec<CharRun>,
    /// Text frames in thread order.
    pub frames: Vec<u64>,
    pub vertical: bool,
    pub direction: String,
    pub tables: BTreeMap<String, Value>,
    pub notes: Vec<Footnote>,
    pub objects: Vec<Value>,
    pub xrefs: Vec<Value>,
    pub index_refs: Vec<Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Footnote {
    pub id: u64,
    pub text: Story,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct ParaFormat {
    pub style: String,
    pub para: ParaAttrs,
    pub chars: CharAttrs,
    pub table: Option<u64>,
}

impl Default for ParaFormat {
    fn default() -> Self {
        ParaFormat { style: "[Basic Paragraph]".into(), para: ParaAttrs::default(), chars: CharAttrs::default(), table: None }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct CharRun {
    /// Length in bytes of the story text.
    pub len: usize,
    pub style: String,
    pub over: CharAttrs,
}

impl Default for CharRun {
    fn default() -> Self {
        CharRun { len: 0, style: "[None]".into(), over: CharAttrs::default() }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum Leading {
    #[default]
    Auto,
    Points(f64),
}

/// Sparse character attributes (a style, or the overrides of one run).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CharAttrs {
    pub font_family: Option<String>,
    pub font_style: Option<String>,
    pub size: Option<f64>,
    #[serde(deserialize_with = "lenient_opt")]
    pub leading: Option<Leading>,
    pub tracking: Option<f64>,
    pub h_scale: Option<f64>,
    pub v_scale: Option<f64>,
    pub baseline_shift: Option<f64>,
    pub skew: Option<f64>,
    pub fill: Option<String>,
    pub fill_tint: Option<f32>,
    pub stroke: Option<String>,
    pub capitalization: Option<String>,
    pub position: Option<String>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    pub ligatures: Option<bool>,
    pub no_break: Option<bool>,
    pub language: Option<String>,
    pub ruby: Option<String>,
    pub kenten: Option<bool>,
    pub warichu: Option<bool>,
    pub tate_chu_yoko: Option<bool>,
    pub conditions: Option<Vec<String>>,
    /// Track changes: `none`, `inserted`, `deleted`.
    pub change: Option<String>,
}

fn lenient_opt<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let v = Value::deserialize(d)?;
    Ok(serde_json::from_value(v).ok())
}

/// Sparse paragraph attributes.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ParaAttrs {
    pub align: Option<String>,
    pub direction: Option<String>,
    pub left_indent: Option<f64>,
    pub right_indent: Option<f64>,
    pub first_line_indent: Option<f64>,
    pub space_before: Option<f64>,
    pub space_after: Option<f64>,
    pub drop_cap_lines: Option<u32>,
    pub drop_cap_chars: Option<u32>,
    pub hyphenate: Option<bool>,
    pub auto_leading: Option<f64>,
    pub list_type: Option<String>,
    pub list_name: Option<String>,
    pub bullet_char: Option<String>,
    pub number_style: Option<String>,
    pub number_expression: Option<String>,
    pub start_at: Option<Option<u32>>,
    pub restart_numbers: Option<bool>,
    pub rule_above: Option<Rule>,
    pub rule_below: Option<Rule>,
    pub shading_on: Option<bool>,
    pub shading_color: Option<String>,
    pub shading_tint: Option<f32>,
    pub border_on: Option<bool>,
    pub span_columns: Option<Value>,
    pub keep_with_next: Option<u32>,
    /// `anywhere`, `nextColumn`, `nextFrame`, `nextPage`, `nextOddPage`, `nextEvenPage`.
    pub start_paragraph: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Rule {
    pub on: bool,
    pub weight: f64,
    /// A swatch name, or `Text Color`.
    pub color: String,
    pub tint: f32,
    pub column_width: bool,
    pub offset: f64,
    pub left_indent: f64,
    pub right_indent: f64,
}

impl Default for Rule {
    fn default() -> Self {
        Rule { on: false, weight: 1.0, color: "Text Color".into(), tint: 1.0, column_width: true, offset: 0.0, left_indent: 0.0, right_indent: 0.0 }
    }
}

// ---------------------------------------------------------------------------------------------
// Styles
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Styles {
    pub paragraph: Vec<ParagraphStyle>,
    pub character: Vec<CharacterStyle>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ParagraphStyle {
    pub name: String,
    pub based_on: Option<String>,
    pub para: ParaAttrs,
    pub chars: CharAttrs,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CharacterStyle {
    pub name: String,
    pub based_on: Option<String>,
    pub chars: CharAttrs,
}

// ---------------------------------------------------------------------------------------------
// Swatches and colour
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Swatch {
    pub name: String,
    pub value: SwatchValue,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SwatchValue {
    #[default]
    None,
    Paper {
        #[serde(default)]
        color: ColorValue,
    },
    Registration,
    Color {
        #[serde(default)]
        color: ColorValue,
    },
    Tint {
        base: String,
        #[serde(default = "one_f32")]
        tint: f32,
    },
    Gradient {
        gradient: Gradient,
    },
    #[serde(other)]
    Unknown,
}

/// A colour in its authoring model; components are 0..=1.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(tag = "model", rename_all = "lowercase")]
pub enum ColorValue {
    Rgb {
        #[serde(default)]
        r: f32,
        #[serde(default)]
        g: f32,
        #[serde(default)]
        b: f32,
    },
    Cmyk {
        #[serde(default)]
        c: f32,
        #[serde(default)]
        m: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        k: f32,
    },
    Gray {
        #[serde(default)]
        k: f32,
    },
}

impl Default for ColorValue {
    fn default() -> Self {
        ColorValue::Rgb { r: 0.0, g: 0.0, b: 0.0 }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Gradient {
    /// `Linear`, `Radial` or `Freeform`.
    pub kind: String,
    pub stops: Vec<GradientStop>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct GradientStop {
    pub offset: f32,
    pub color: ColorValue,
    #[serde(default = "one_f32")]
    pub opacity: f32,
}

impl Default for GradientStop {
    fn default() -> Self {
        GradientStop { offset: 0.0, color: ColorValue::default(), opacity: 1.0 }
    }
}

// ---------------------------------------------------------------------------------------------
// Links
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Hyperlink {
    pub id: u64,
    pub name: String,
    pub source: HyperlinkSource,
    pub dest: HyperlinkDest,
}

#[derive(Debug, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HyperlinkSource {
    Item {
        id: u64,
    },
    /// Byte offsets into the story text.
    Text {
        story: u64,
        start: usize,
        end: usize,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum HyperlinkDest {
    Url(String),
    Email(String),
    /// Absolute 0-based page index.
    Page(usize),
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Bookmark {
    pub name: String,
    /// Absolute 0-based page index.
    pub page: usize,
    pub children: Vec<Bookmark>,
}

// ---------------------------------------------------------------------------------------------
// Resolved text properties
// ---------------------------------------------------------------------------------------------

/// Fully resolved character properties (defaults supplied for everything unset).
#[derive(Debug, Clone)]
pub struct CharProps {
    pub font_family: String,
    pub font_style: String,
    pub size: f64,
    pub leading: Leading,
    pub tracking: f64,
    pub h_scale: f64,
    pub v_scale: f64,
    pub baseline_shift: f64,
    pub skew: f64,
    pub fill: String,
    pub fill_tint: f32,
    pub stroke: String,
    pub capitalization: String,
    pub position: String,
    pub underline: bool,
    pub strikethrough: bool,
    pub ligatures: bool,
    pub no_break: bool,
    pub language: String,
    pub ruby: String,
    pub kenten: bool,
    pub warichu: bool,
    pub tate_chu_yoko: bool,
    pub conditions: Vec<String>,
    pub change: String,
}

impl Default for CharProps {
    fn default() -> Self {
        CharProps {
            font_family: "Source Serif 4".into(),
            font_style: "Regular".into(),
            size: 12.0,
            leading: Leading::Auto,
            tracking: 0.0,
            h_scale: one_f64(),
            v_scale: one_f64(),
            baseline_shift: 0.0,
            skew: 0.0,
            fill: black_swatch(),
            fill_tint: 1.0,
            stroke: none_swatch(),
            capitalization: "normal".into(),
            position: "normal".into(),
            underline: false,
            strikethrough: false,
            ligatures: true,
            no_break: false,
            language: "English: USA".into(),
            ruby: String::new(),
            kenten: false,
            warichu: false,
            tate_chu_yoko: false,
            conditions: vec![],
            change: "none".into(),
        }
    }
}

impl CharProps {
    pub fn apply(&mut self, a: &CharAttrs) {
        macro_rules! set {
            ($($f:ident),*) => { $( if let Some(v) = &a.$f { self.$f = v.clone(); } )* };
        }
        set!(
            font_family, font_style, size, leading, tracking, h_scale, v_scale, baseline_shift, skew, fill, fill_tint, stroke, capitalization, position, underline,
            strikethrough, ligatures, no_break, language, ruby, kenten, warichu, tate_chu_yoko, conditions, change
        );
    }
}

/// Fully resolved paragraph properties.
#[derive(Debug, Clone)]
pub struct ParaProps {
    pub align: String,
    pub direction: String,
    pub left_indent: f64,
    pub right_indent: f64,
    pub first_line_indent: f64,
    pub space_before: f64,
    pub space_after: f64,
    pub drop_cap_lines: u32,
    pub drop_cap_chars: u32,
    pub hyphenate: bool,
    pub auto_leading: f64,
    pub list_type: String,
    pub list_name: String,
    pub bullet_char: String,
    pub number_style: String,
    pub number_expression: String,
    pub start_at: Option<u32>,
    pub restart_numbers: bool,
    pub rule_above: Rule,
    pub rule_below: Rule,
    pub shading_on: bool,
    pub shading_color: String,
    pub shading_tint: f32,
    pub border_on: bool,
    pub span_columns: bool,
    pub start_paragraph: String,
}

impl Default for ParaProps {
    fn default() -> Self {
        ParaProps {
            align: "left".into(),
            direction: "leftToRight".into(),
            left_indent: 0.0,
            right_indent: 0.0,
            first_line_indent: 0.0,
            space_before: 0.0,
            space_after: 0.0,
            drop_cap_lines: 0,
            drop_cap_chars: 0,
            hyphenate: true,
            auto_leading: auto_leading_default(),
            list_type: "none".into(),
            list_name: String::new(),
            bullet_char: "\u{2022}".into(),
            number_style: "arabic".into(),
            number_expression: "^#.^t".into(),
            start_at: None,
            restart_numbers: true,
            rule_above: Rule::default(),
            rule_below: Rule::default(),
            shading_on: false,
            shading_color: black_swatch(),
            shading_tint: 0.2,
            border_on: false,
            span_columns: false,
            start_paragraph: "anywhere".into(),
        }
    }
}

impl ParaProps {
    pub fn apply(&mut self, a: &ParaAttrs) {
        macro_rules! set {
            ($($f:ident),*) => { $( if let Some(v) = &a.$f { self.$f = v.clone(); } )* };
        }
        set!(
            align, direction, left_indent, right_indent, first_line_indent, space_before, space_after, drop_cap_lines, drop_cap_chars, hyphenate, auto_leading, list_type,
            list_name, bullet_char, number_style, number_expression, restart_numbers, rule_above, rule_below, shading_on, shading_color, shading_tint, border_on,
            start_paragraph
        );
        if let Some(s) = &a.start_at {
            self.start_at = *s;
        }
        if let Some(v) = &a.span_columns {
            // `{"kind":"single"}` spans nothing; any other kind spans columns.
            self.span_columns = v.get("kind").and_then(Value::as_str).is_some_and(|k| k != "single");
        }
    }
}
