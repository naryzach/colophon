//! DesignCraft items to Colophon objects.
//!
//! Groups are flattened (children are placed with their full transform), multi-state objects
//! become tagged objects (the active state visible, the others hidden), and every leaf becomes one
//! absolutely positioned object: a text box, an image, a native rectangle/ellipse, or an SVG
//! picture for shapes Colophon has no primitive for.

use super::assets::is_web_image;
use super::geometry::{Affine, Bounds, IDENTITY, Placement, finite, mul, normalize_degrees, path_bounds, place};
use super::model::{self, Content, Item, StrokeType};
use super::paint::{GradientGeometry, Rgba, css_gradient, gradient_geometry, svg_gradient};
use super::text::{NEXT_PAGE_NUMBER, PAGE_NUMBER, PREV_PAGE_NUMBER, SECTION_MARKER};
use super::{Importer, MAX_ASSET_BYTES, PageCtx, read_entry, svg};
use colophon_core::geom::{Color, Rect, fmt_num};
use colophon_core::xhtml::escape_text;
use colophon_core::{Action, Appearance, Binding, Border, BorderStyle, Fit, ImageBox, Kind, Media as CcMedia, MediaKind, Object, Shadow, ShapeBox, ShapeGeometry, TextBox, Trigger, VAlign};

/// What a group passes down to its children.
#[derive(Clone)]
pub(super) struct Inherited {
    pub opacity: f32,
    pub hidden: bool,
    pub tags: Vec<String>,
    pub bindings: Vec<Binding>,
    pub name: String,
}

impl Default for Inherited {
    fn default() -> Self {
        Inherited { opacity: 1.0, hidden: false, tags: vec![], bindings: vec![], name: String::new() }
    }
}

enum FillKind<'p> {
    None,
    Solid(Rgba),
    Gradient(&'p model::Gradient, GradientGeometry),
}

/// Box styling worked out for one item.
struct Look {
    appearance: Appearance,
    css: String,
    /// Width of the CSS border drawn on the box.
    border_px: f64,
    /// How far the stroke reaches beyond the path's box, in points.
    outset_pt: f64,
    has_fill: bool,
}

enum ShapeClass {
    Rect,
    Ellipse,
    Line([f64; 2], [f64; 2]),
    Other,
}

fn classify(it: &Item, inner: &Bounds) -> ShapeClass {
    let [sp] = it.path.subpaths.as_slice() else { return ShapeClass::Other };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6 * (1.0 + a.abs() + b.abs());
    if sp.closed && sp.anchors.len() == 4 {
        let on_corners = sp.anchors.iter().all(|a| (near(a.p[0], inner.x0) || near(a.p[0], inner.x1)) && (near(a.p[1], inner.y0) || near(a.p[1], inner.y1)));
        let distinct = (0..4).all(|i| (i + 1..4).all(|j| sp.anchors[i].p != sp.anchors[j].p));
        if on_corners && distinct && sp.anchors.iter().all(|a| !a.has_handles()) {
            return ShapeClass::Rect;
        }
        let c = inner.center();
        let on_mid_edges = sp.anchors.iter().all(|a| {
            (near(a.p[0], c[0]) && (near(a.p[1], inner.y0) || near(a.p[1], inner.y1))) || (near(a.p[1], c[1]) && (near(a.p[0], inner.x0) || near(a.p[0], inner.x1)))
        });
        if on_mid_edges && sp.anchors.iter().all(|a| a.has_handles()) {
            return ShapeClass::Ellipse;
        }
    }
    if !sp.closed && sp.anchors.len() == 2 && sp.anchors.iter().all(|a| !a.has_handles()) {
        return ShapeClass::Line(sp.anchors[0].p, sp.anchors[1].p);
    }
    ShapeClass::Other
}

fn f32c(v: f64) -> f32 {
    v as f32
}

impl<'d> Importer<'d> {
    // -----------------------------------------------------------------------------------------
    // Entry point
    // -----------------------------------------------------------------------------------------

    pub(super) fn convert_item(&mut self, it: &'d Item, parent: &Affine, inh: &Inherited, cx: &PageCtx, out: &mut Vec<Object>) {
        let full = mul(parent, &it.xf);
        if !finite(&full) {
            self.notes.warn(format!("object {} has a position or size that is not a number and was skipped", it.id));
            return;
        }
        let mut inh = inh.clone();
        inh.hidden |= it.hidden;
        let actions = self.actions_of(it);
        if !actions.is_empty() {
            inh.bindings.push(Binding { on: Trigger::Tap, actions });
        }
        let label = if !it.label.trim().is_empty() { it.label.trim() } else { it.name.trim() };
        let name = match (inh.name.is_empty(), label.is_empty()) {
            (true, _) => label.to_string(),
            (false, true) => inh.name.clone(),
            (false, false) => format!("{} / {label}", inh.name),
        };
        if it.form_field.is_some() {
            self.notes.unsupported("PDF form fields (imported as ordinary objects)");
        }

        if it.is_group() {
            if it.effects.drop_shadow.on || !it.effects.unsupported().is_empty() {
                self.notes.unsupported("effects applied to groups");
            }
            if !it.states.is_empty() {
                let set = format!("states-{}{}", cx.id_prefix, it.id);
                self.notes.converted("multi-state objects");
                for (i, child) in it.children().iter().enumerate() {
                    let mut c = inh.clone();
                    c.opacity *= it.opacity;
                    c.tags.push(set.clone());
                    c.tags.push(format!("{set}-{}", i + 1));
                    c.hidden |= i != it.active_state;
                    let state = it.states.get(i).map(String::as_str).unwrap_or("");
                    let base = if name.is_empty() { format!("States {}", it.id) } else { name.clone() };
                    c.name = if state.is_empty() { format!("{base} / state {}", i + 1) } else { format!("{base} / {state}") };
                    self.convert_item(child, &full, &c, cx, out);
                }
            } else {
                let mut c = inh.clone();
                c.opacity *= it.opacity;
                c.name = name;
                for child in it.children() {
                    self.convert_item(child, &full, &c, cx, out);
                }
                self.notes.converted("groups (flattened)");
            }
            return;
        }

        let Some(inner) = path_bounds(&it.path, &IDENTITY) else {
            // A frame with no geometry (an empty path) shows nothing.
            return;
        };
        let Some(plc) = place(&full, &inner) else {
            self.notes.warn(format!("object {} has a degenerate transform (zero size) and was skipped", it.id));
            return;
        };
        if plc.shear.abs() > 0.02 {
            self.notes.unsupported("skewed (sheared) objects (the skew was ignored)");
        }
        if !it.blend_is_normal() {
            self.notes.unsupported("blend modes (drawn normally)");
        }
        if it.wrap.active() {
            self.notes.unsupported("text wrap around objects");
        }
        for e in it.effects.unsupported() {
            self.notes.unsupported(&format!("effect: {e}"));
        }

        match &it.content {
            Content::Text(tf) => self.text_object(it, tf, &plc, &inner, &inh, cx, &name, out),
            Content::Graphic(g) => self.graphic_object(it, g, &plc, &inner, &inh, cx, &name, out),
            Content::Group { items } => {
                // A frame with other objects pasted into it: its contents show, its clipping does not.
                self.notes.unsupported("objects pasted into frames (clipping to the frame was lost)");
                self.shape_object(it, &full, &plc, &inner, &inh, cx, &name, out);
                for child in items {
                    self.convert_item(child, &full, &inh, cx, out);
                }
            }
            Content::Unassigned => self.shape_object(it, &full, &plc, &inner, &inh, cx, &name, out),
            Content::Unknown => {
                self.notes.unsupported("frames of an unknown kind (drawn as plain shapes)");
                self.shape_object(it, &full, &plc, &inner, &inh, cx, &name, out);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------------------------------

    fn actions_of(&mut self, it: &Item) -> Vec<Action> {
        let mut v = vec![];
        if let Some(b) = &it.button {
            if let Some(a) = self.button_action(b, it.id) {
                v.push(a);
            }
        }
        if let Some(h) = self.item_actions.get(&it.id) {
            v.extend(h.iter().cloned());
        }
        v
    }

    fn button_action(&mut self, b: &serde_json::Value, item: u64) -> Option<Action> {
        let kind = b.get("kind").and_then(|k| k.as_str()).unwrap_or("");
        Some(match kind {
            "goToPage" => {
                let idx = b.get("page").and_then(|p| p.as_u64()).unwrap_or(u64::MAX) as usize;
                match self.page_ids.get(idx) {
                    Some(id) => Action::GoToPage { page: id.clone() },
                    None => {
                        self.notes.warn(format!("the button on object {item} goes to page {}, which does not exist; the action was skipped", idx.wrapping_add(1)));
                        return None;
                    }
                }
            }
            "goToFirstPage" => Action::GoToPage { page: self.page_ids.first()?.clone() },
            "goToLastPage" => Action::GoToPage { page: self.page_ids.last()?.clone() },
            "goToNextPage" => Action::NextPage,
            "goToPreviousPage" => Action::PrevPage,
            "goToUrl" => {
                let url = b.get("url").and_then(|u| u.as_str()).unwrap_or("").trim().to_string();
                if url.is_empty() {
                    self.notes.warn(format!("the button on object {item} opens an empty URL; the action was skipped"));
                    return None;
                }
                Action::OpenUrl { url }
            }
            other => {
                self.notes.unsupported(&format!("button action \"{other}\""));
                return None;
            }
        })
    }

    // -----------------------------------------------------------------------------------------
    // Colour, stroke, shadow
    // -----------------------------------------------------------------------------------------

    fn fill_of(&mut self, f: &model::Fill) -> FillKind<'d> {
        if f.swatch == "[None]" {
            return FillKind::None;
        }
        let paint = self.paint;
        if let Some(g) = paint.gradient(&f.swatch) {
            return FillKind::Gradient(g, gradient_geometry(g, f.gradient_angle, f.gradient_vector));
        }
        match paint.resolve(&f.swatch, f.tint) {
            Some(c) => FillKind::Solid(c),
            None => {
                if !paint.exists(&f.swatch) {
                    self.notes.warn(format!("swatch \"{}\" does not exist; objects using it have no fill", f.swatch));
                }
                FillKind::None
            }
        }
    }

    fn shadow_of(&self, it: &Item) -> Option<Shadow> {
        let d = &it.effects.drop_shadow;
        if !d.on || d.distance.is_nan() {
            return None;
        }
        let color = self.paint.resolve(&d.color, 1.0)?;
        let angle = if d.global_light { 120.0 } else { d.angle }.to_radians();
        let s = self.scale;
        let spread = (d.spread / 100.0).clamp(0.0, 1.0);
        Some(Shadow {
            color: Rgba { a: d.opacity.clamp(0.0, 1.0), ..color }.color(),
            dx: f32c(-angle.cos() * d.distance * s),
            dy: f32c(angle.sin() * d.distance * s),
            blur: f32c(d.size.max(0.0) * (1.0 - spread) * s),
            spread: f32c(d.size.max(0.0) * spread * s),
        })
    }

    fn look(&mut self, it: &Item, has_graphic: bool) -> Look {
        let s = self.scale;
        let mut look = Look { appearance: Appearance::default(), css: String::new(), border_px: 0.0, outset_pt: 0.0, has_fill: false };
        match self.fill_of(&it.fill) {
            FillKind::Solid(c) => {
                look.appearance.fill = Some(c.color());
                look.has_fill = true;
            }
            FillKind::Gradient(g, geom) => {
                if g.kind.eq_ignore_ascii_case("freeform") {
                    self.notes.unsupported("freeform gradients (drawn as linear gradients)");
                }
                if let Some(bg) = css_gradient(g, geom) {
                    look.css.push_str(&format!("background-image:{bg};"));
                    look.has_fill = true;
                }
            }
            FillKind::None => {}
        }
        let st = &it.stroke;
        if !st.is_none() {
            if let Some(c) = self.paint.resolve(&st.swatch, st.tint) {
                if self.paint.gradient(&st.swatch).is_some() {
                    self.notes.unsupported("gradient strokes (the first colour was used)");
                }
                let style = match &st.kind {
                    StrokeType::Solid => BorderStyle::Solid,
                    StrokeType::Dashed { .. } => BorderStyle::Dashed,
                    StrokeType::Dotted => BorderStyle::Dotted,
                    StrokeType::Other => {
                        self.notes.unsupported("stroke types other than solid, dashed and dotted (drawn solid)");
                        BorderStyle::Solid
                    }
                };
                look.border_px = st.weight * s;
                look.outset_pt = match st.align.as_str() {
                    "inside" => 0.0,
                    "outside" => st.weight,
                    _ => st.weight / 2.0,
                };
                look.appearance.border = Some(Border { color: c.color(), width: f32c(st.weight * s), style });
            }
        }
        // Rounded corners.
        let cs: Vec<&model::Corner> = it.corners.corners.iter().collect();
        if cs.len() == 4 && cs.iter().any(|c| !c.is_none()) {
            if cs.iter().all(|c| c.is_none() || c.shape == "rounded") {
                let radii: Vec<f64> = cs.iter().map(|c| if c.is_none() { 0.0 } else { (c.size + look.outset_pt) * s }).collect();
                if radii.iter().all(|r| (r - radii[0]).abs() < 0.01) {
                    look.appearance.radius = f32c(radii[0]);
                } else {
                    look.css.push_str(&format!("border-radius:{}px {}px {}px {}px;", fmt_num(f32c(radii[0])), fmt_num(f32c(radii[1])), fmt_num(f32c(radii[2])), fmt_num(f32c(radii[3]))));
                }
            } else {
                self.notes.unsupported("corner options other than rounded (drawn square)");
            }
        }
        if let Some(sh) = self.shadow_of(it) {
            if look.has_fill || has_graphic {
                look.appearance.shadow = Some(sh);
            } else {
                self.notes.unsupported("drop shadows on text without a fill");
            }
        }
        look
    }

    // -----------------------------------------------------------------------------------------
    // Placement
    // -----------------------------------------------------------------------------------------

    fn frame_rect(&self, plc: &Placement, outset_pt: f64, cx: &PageCtx) -> Rect {
        let s = self.scale;
        let w = ((plc.width + 2.0 * outset_pt) * s).max(0.5);
        let h = ((plc.height + 2.0 * outset_pt) * s).max(0.5);
        let x = (plc.center[0] - cx.page_x) * s - w / 2.0;
        let y = plc.center[1] * s - h / 2.0;
        Rect::new(f32c(x), f32c(y), f32c(w), f32c(h))
    }

    fn unique_id(&mut self, cx: &PageCtx, item: u64) -> String {
        let base = format!("{}o{item}", cx.id_prefix);
        let mut id = base.clone();
        let mut n = 1;
        while !self.used_ids.insert(id.clone()) {
            n += 1;
            id = format!("{base}-{n}");
        }
        id
    }

    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, it: &Item, kind: Kind, frame: Rect, plc: &Placement, inh: &Inherited, cx: &PageCtx, look: Look, name: &str, baked_flip: bool, out: &mut Vec<Object>) {
        let id = self.unique_id(cx, it.id);
        let mut o = Object::new(id, name, frame, kind);
        o.rotation = f32c(plc.rotation);
        o.opacity = (it.opacity * inh.opacity).clamp(0.0, 1.0);
        o.hidden = inh.hidden;
        o.tags = inh.tags.clone();
        o.alt = it.alt_text.trim().to_string();
        o.decorative = it.export_options.artifact;
        o.appearance = look.appearance;
        o.bindings = inh.bindings.clone();
        o.css = look.css;
        if plc.flipped && !baked_flip {
            o.css.push_str(&format!("transform:rotate({}deg) scaleX(-1);", fmt_num(f32c(plc.rotation))));
        }
        self.object_count += 1;
        out.push(o);
    }

    // -----------------------------------------------------------------------------------------
    // Text frames
    // -----------------------------------------------------------------------------------------

    fn ensure_story(&mut self, story_id: u64) {
        if self.story_html.contains_key(&story_id) {
            return;
        }
        let doc = self.doc;
        let Some(story) = doc.stories.get(&story_id.to_string()) else {
            self.notes.warn(format!("story {story_id} is missing; its text frames are empty"));
            self.story_html.insert(story_id, vec![]);
            return;
        };
        let geoms: Vec<Option<super::text::FrameGeom>> = story.frames.iter().map(|f| self.frames.get(f).map(|i| i.geom.clone())).collect();
        let links = self.story_links.get(&story_id).cloned().unwrap_or_default();
        let chunks = self.text.convert_story(story, &geoms, &links, &mut self.notes);
        self.story_html.insert(story_id, chunks);
    }

    /// Fills in the page-dependent characters of a text chunk.
    fn resolve_tokens(&mut self, html: String, cx: &PageCtx, frame: u64) -> String {
        if !html.contains([PAGE_NUMBER, SECTION_MARKER, NEXT_PAGE_NUMBER, PREV_PAGE_NUMBER]) {
            return html;
        }
        let field = "<span data-field=\"page\">#</span>".to_string();
        let page = cx.abs.and_then(|a| self.page_names.get(a)).map(|n| escape_text(n));
        let number = match (&page, self.simple_numbering) {
            (Some(n), false) => n.clone(),
            _ => field,
        };
        let marker = cx.abs.map_or(String::new(), |abs| {
            self.doc.sections.iter().filter(|s| s.start <= abs).max_by_key(|s| s.start).map(|s| escape_text(&s.marker)).unwrap_or_default()
        });
        let linked = |me: &Self, delta: isize| -> String {
            let Some(info) = me.frames.get(&frame) else { return String::new() };
            let Some(story) = me.doc.stories.get(&info.story.to_string()) else { return String::new() };
            let idx = info.index as isize + delta;
            if idx < 0 {
                return String::new();
            }
            story.frames.get(idx as usize).and_then(|f| me.frames.get(f)).and_then(|i| i.page).and_then(|p| me.page_names.get(p)).map(|n| escape_text(n)).unwrap_or_default()
        };
        let (next, prev) = (linked(self, 1), linked(self, -1));
        html.replace(PAGE_NUMBER, &number).replace(SECTION_MARKER, &marker).replace(NEXT_PAGE_NUMBER, &next).replace(PREV_PAGE_NUMBER, &prev)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_object(&mut self, it: &'d Item, tf: &model::TextFrame, plc: &Placement, _inner: &Bounds, inh: &Inherited, cx: &PageCtx, name: &str, out: &mut Vec<Object>) {
        let Some(info) = self.frames.get(&it.id) else {
            self.notes.warn(format!("text frame {} is not part of its story's thread and was skipped", it.id));
            return;
        };
        let (story_id, index) = (info.story, info.index);
        self.ensure_story(story_id);
        let chunk = self.story_html.get(&story_id).and_then(|v| v.get(index)).cloned().unwrap_or_default();
        let html = self.resolve_tokens(chunk, cx, it.id);
        let mut look = self.look(it, false);
        if html.trim().is_empty() && !look.has_fill && look.appearance.border.is_none() {
            self.empty_frames += 1;
            return;
        }
        if !html.trim().is_empty() {
            self.text_imported = true;
        }
        let s = self.scale;
        let opts = &tf.options;
        if opts.path.is_some() {
            self.notes.unsupported("type on a path (set in a plain box)");
        }
        if opts.column_rule {
            self.notes.unsupported("column rules");
        }
        if it.shape != "rectangle" && it.shape != "oval" {
            self.notes.unsupported("text in non-rectangular frames (the frame's box was used)");
        }
        if (plc.sx - 1.0).abs() > 0.01 || (plc.sy - 1.0).abs() > 0.01 {
            self.notes.warn(format!("text frame {} is scaled; the frame was resized but its text was not scaled", it.id));
        }
        let frame = self.frame_rect(plc, look.outset_pt, cx);
        let mut t = TextBox::new(String::new());
        t.valign = match opts.vertical_justification.as_str() {
            "center" => VAlign::Middle,
            "bottom" => VAlign::Bottom,
            "justify" => {
                self.notes.unsupported("vertical justification: justify (top used)");
                VAlign::Top
            }
            _ => VAlign::Top,
        };
        let ins = opts.inset.map(|v| v * s);
        let uniform = ins.iter().all(|v| (v - ins[0]).abs() < 0.01);
        if uniform {
            t.padding = f32c(ins[0]);
        }
        let mut body = html;
        let cols = opts.columns.clamp(1, 12);
        if cols > 1 {
            if opts.balance_columns {
                t.columns = cols as u8;
                t.column_gap = f32c(opts.gutter * s);
            } else {
                // DesignCraft fills one column before the next; CSS columns balance unless the height is fixed.
                let h = (f64::from(frame.h) - 2.0 * look.border_px - ins[0] - ins[2]).max(1.0);
                body = format!(
                    "<div style=\"column-count:{cols};column-gap:{}px;column-fill:auto;height:{}px\">{body}</div>",
                    fmt_num(f32c(opts.gutter * s)),
                    fmt_num(f32c(h))
                );
            }
        }
        if !uniform {
            body = format!("<div style=\"padding:{}px {}px {}px {}px\">{body}</div>", fmt_num(f32c(ins[0])), fmt_num(f32c(ins[3])), fmt_num(f32c(ins[2])), fmt_num(f32c(ins[1])));
        }
        t.html = body;
        if it.shape == "oval" {
            look.css.push_str("border-radius:50%;");
        }
        if self.doc.stories.get(&story_id.to_string()).is_some_and(|st| st.vertical) {
            look.css.push_str("writing-mode:vertical-rl;");
        }
        self.notes.converted("text frames");
        self.push(it, Kind::Text(t), frame, plc, inh, cx, look, name, false, out);
    }

    // -----------------------------------------------------------------------------------------
    // Graphic frames
    // -----------------------------------------------------------------------------------------

    fn asset(&mut self, id: u64) -> Option<(String, String)> {
        if let Some(v) = self.asset_paths.get(&id) {
            return v.clone();
        }
        let r = self.load_asset(id);
        self.asset_paths.insert(id, r.clone());
        r
    }

    fn load_asset(&mut self, id: u64) -> Option<(String, String)> {
        let doc = self.doc;
        let Some(meta) = doc.assets.get(&id.to_string()) else {
            self.notes.warn(format!("placed file {id} is not in the document's asset list"));
            return None;
        };
        let Some(entry) = self.entries.get(&id).cloned() else {
            self.notes.warn(format!("the file \"{}\" is listed in the document but missing from the archive", meta.name));
            return None;
        };
        let Some(bytes) = read_entry(&mut self.zip, &entry, MAX_ASSET_BYTES) else {
            self.notes.warn(format!("the file \"{}\" could not be read from the archive", meta.name));
            return None;
        };
        match self.store.store(&meta.name, &meta.mime, &bytes) {
            Ok(path) => Some((path, meta.mime.clone())),
            Err(e) => {
                self.notes.warn(e);
                None
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn graphic_object(&mut self, it: &'d Item, g: &model::Graphic, plc: &Placement, inner: &Bounds, inh: &Inherited, cx: &PageCtx, name: &str, out: &mut Vec<Object>) {
        let doc = self.doc;
        let meta = doc.assets.get(&g.asset.to_string());
        let mime = meta.map(|m| m.mime.clone()).unwrap_or_default();
        let asset_name = meta.map(|m| m.name.clone()).unwrap_or_default();
        let mut look = self.look(it, true);
        let frame = self.frame_rect(plc, look.outset_pt, cx);
        if g.clip.is_some() {
            self.notes.unsupported("clipping paths on images (the image is shown in its frame)");
        }
        let display_name = if name.is_empty() { asset_name.clone() } else { name.to_string() };

        let is_media = mime.starts_with("video/") || mime.starts_with("audio/");
        if !is_media && !is_web_image(&mime) {
            let what = match mime.as_str() {
                "application/pdf" => "placed PDF files",
                "application/postscript" => "placed EPS files",
                "image/tiff" => "placed TIFF images",
                "image/vnd.adobe.photoshop" => "placed Photoshop files",
                "image/bmp" => "placed BMP images",
                _ => "placed files in formats a reader cannot show",
            };
            self.notes.unsupported(what);
            self.placeholder(it, plc, inh, cx, &format!("Not imported: {asset_name}"), look, out);
            return;
        }
        let Some((path, _)) = self.asset(g.asset) else {
            self.placeholder(it, plc, inh, cx, &format!("Missing: {asset_name}"), look, out);
            return;
        };

        if it.shape == "oval" {
            look.css.push_str("border-radius:50%;");
        } else if it.shape != "rectangle" {
            self.notes.unsupported("images in non-rectangular frames (shown in the frame's box)");
        }

        if is_media {
            let m = it.media.clone().unwrap_or_default();
            let poster = m.poster.and_then(|p| self.asset(p)).map(|(p, _)| p);
            let kind = Kind::Media(CcMedia {
                media: if mime.starts_with("audio/") { MediaKind::Audio } else { MediaKind::Video },
                src: path,
                poster,
                controls: it.media.is_none() || m.controls,
                autoplay: m.play_on_page_load,
                looping: m.looping,
                muted: false,
            });
            self.notes.converted("audio and video");
            self.push(it, kind, frame, plc, inh, cx, look, &display_name, false, out);
            return;
        }

        let fit = self.image_fit(g, inner, plc, &look, &frame);
        let mut img = ImageBox::new(path.clone());
        img.fit = fit.0;
        img.zoom = fit.1;
        img.pan_x = fit.2;
        img.pan_y = fit.3;
        // A picture that covers the first page becomes the book's cover.
        if cx.abs == Some(0) && mime != "image/svg+xml" && self.cover.is_none() {
            let covers = f64::from(frame.w) * f64::from(frame.h) >= 0.8 * self.page_px.0 * self.page_px.1 && fit.1 >= 0.95;
            if covers {
                self.cover = Some(path);
            }
        }
        self.notes.converted("images");
        self.push(it, Kind::Image(img), frame, plc, inh, cx, look, &display_name, false, out);
    }

    #[allow(clippy::too_many_arguments)]
    fn placeholder(&mut self, it: &Item, plc: &Placement, inh: &Inherited, cx: &PageCtx, name: &str, mut look: Look, out: &mut Vec<Object>) {
        look.appearance.fill = Some(Color::rgba(128, 128, 128, 40));
        look.appearance.border = Some(Border { color: Color::rgba(128, 128, 128, 160), width: 1.0, style: BorderStyle::Dashed });
        look.appearance.shadow = None;
        look.css.clear();
        let frame = self.frame_rect(plc, 0.0, cx);
        self.push(it, Kind::Shape(ShapeBox::default()), frame, plc, inh, cx, look, name, false, out);
    }

    /// How to place a graphic inside its frame: (fit, zoom, pan x, pan y). Colophon images centre
    /// themselves in the frame (`cover`), then scale about the centre and shift, which can express any
    /// uniformly scaled, unrotated placement.
    fn image_fit(&mut self, g: &model::Graphic, inner: &Bounds, plc: &Placement, look: &Look, frame: &Rect) -> (Fit, f32, f32, f32) {
        let (gw, gh) = g.size;
        if !(gw > 0.0 && gh > 0.0) || !finite(&g.xf) {
            return (Fit::Contain, 1.0, 0.0, 0.0);
        }
        let m = g.xf;
        if m[1].abs() > 1e-6 || m[2].abs() > 1e-6 {
            self.notes.unsupported("rotated images inside frames (their bounding box was used)");
        }
        if m[0] < 0.0 || m[3] < 0.0 {
            self.notes.unsupported("mirrored images inside frames (drawn unmirrored)");
        }
        let rect = Bounds { x0: 0.0, y0: 0.0, x1: gw, y1: gh }.transformed(&m);
        let s = self.scale;
        let (kx, ky) = (plc.sx * s, plc.sy * s);
        let cb_w = (f64::from(frame.w) - 2.0 * look.border_px).max(1.0);
        let cb_h = (f64::from(frame.h) - 2.0 * look.border_px).max(1.0);
        let (dw, dh) = (rect.width() * kx, rect.height() * ky);
        let off_x = (rect.center()[0] - inner.center()[0]) * kx;
        let off_y = (rect.center()[1] - inner.center()[1]) * ky;
        let snap = |v: f64| if v.abs() < 0.05 { 0.0 } else { v };
        if (dw - cb_w).abs() < 1.0 && (dh - cb_h).abs() < 1.0 && off_x.abs() < 1.0 && off_y.abs() < 1.0 {
            return (Fit::Fill, 1.0, 0.0, 0.0);
        }
        let kc = (cb_w / gw).max(cb_h / gh);
        let (zx, zy) = (dw / (gw * kc), dh / (gh * kc));
        let snap_zoom = |z: f64| {
            let z = z.clamp(0.01, 100.0);
            if (z - 1.0).abs() < 0.0005 { 1.0 } else { z }
        };
        if (zx / zy - 1.0).abs() < 0.03 {
            (Fit::Cover, f32c(snap_zoom((zx + zy) / 2.0)), f32c(snap(off_x)), f32c(snap(off_y)))
        } else {
            self.notes.unsupported("non-proportionally stretched images (approximated)");
            let (fx, fy) = (dw / cb_w, dh / cb_h);
            (Fit::Fill, f32c(snap_zoom((fx + fy) / 2.0)), f32c(snap(off_x)), f32c(snap(off_y)))
        }
    }

    // -----------------------------------------------------------------------------------------
    // Shapes
    // -----------------------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn shape_object(&mut self, it: &'d Item, full: &Affine, plc: &Placement, inner: &Bounds, inh: &Inherited, cx: &PageCtx, name: &str, out: &mut Vec<Object>) {
        let mut look = self.look(it, false);
        if !look.has_fill && it.stroke.is_none() {
            self.empty_frames += 1;
            return;
        }
        match classify(it, inner) {
            ShapeClass::Rect => {
                let frame = self.frame_rect(plc, look.outset_pt, cx);
                self.notes.converted("rectangles");
                self.push(it, Kind::Shape(ShapeBox { geometry: ShapeGeometry::Rect, pattern: None }), frame, plc, inh, cx, look, name, false, out);
            }
            ShapeClass::Ellipse => {
                let frame = self.frame_rect(plc, look.outset_pt, cx);
                self.notes.converted("ellipses");
                self.push(it, Kind::Shape(ShapeBox { geometry: ShapeGeometry::Ellipse, pattern: None }), frame, plc, inh, cx, look, name, false, out);
            }
            ShapeClass::Line(a, b) if !look.has_fill && matches!(it.stroke.kind, StrokeType::Solid) && !it.stroke.has_arrowheads() => {
                // A plain rule is a thin rotated rectangle painted in the stroke colour.
                let (p0, p1) = (super::geometry::apply(full, a), super::geometry::apply(full, b));
                let (dx, dy) = (p1[0] - p0[0], p1[1] - p0[1]);
                let w = it.stroke.weight;
                let extend = if it.stroke.cap == "butt" { 0.0 } else { w };
                let line = Placement {
                    center: [(p0[0] + p1[0]) / 2.0, (p0[1] + p1[1]) / 2.0],
                    width: dx.hypot(dy) + extend,
                    height: w,
                    rotation: normalize_degrees(dy.atan2(dx).to_degrees()),
                    flipped: false,
                    sx: 1.0,
                    sy: 1.0,
                    shear: 0.0,
                };
                if let Some(border) = look.appearance.border.take() {
                    look.appearance.fill = Some(border.color);
                }
                look.appearance.radius = 0.0;
                look.border_px = 0.0;
                let frame = self.frame_rect(&line, 0.0, cx);
                self.notes.converted("lines");
                self.push(it, Kind::Shape(ShapeBox::default()), frame, &line, inh, cx, look, name, false, out);
            }
            _ => self.svg_object(it, plc, inner, inh, cx, name, out),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn svg_object(&mut self, it: &'d Item, plc: &Placement, inner: &Bounds, inh: &Inherited, cx: &PageCtx, name: &str, out: &mut Vec<Object>) {
        let s = self.scale;
        let st = &it.stroke;
        let stroke_on = !st.is_none() && self.paint.resolve(&st.swatch, st.tint).is_some();
        if stroke_on && st.align != "center" {
            self.notes.unsupported("inside/outside stroke alignment on polygons and paths (centred)");
        }
        if st.has_arrowheads() {
            self.notes.unsupported("arrowheads (lines are drawn without them)");
        }
        let outset_pt = if stroke_on {
            let miter = if st.join == "miter" { st.miter_limit.clamp(1.0, 4.0) } else { 1.0 };
            st.weight / 2.0 * miter + 0.5
        } else {
            0.0
        };
        let (bw, bh) = (plc.width * s, plc.height * s);
        let (total_w, total_h) = (bw + 2.0 * outset_pt * s, bh + 2.0 * outset_pt * s);
        let c = inner.center();
        let (sx, sy, flipped) = (plc.sx, plc.sy, plc.flipped);
        let map = move |p: [f64; 2]| -> [f64; 2] {
            let dx = (p[0] - c[0]) * sx;
            let dy = (p[1] - c[1]) * sy;
            [(if flipped { -dx } else { dx }) * s + bw / 2.0, dy * s + bh / 2.0]
        };

        let mut defs = String::new();
        let (fill, fill_opacity) = match self.fill_of(&it.fill) {
            FillKind::None => ("none".to_string(), 1.0),
            FillKind::Solid(c) => {
                let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                (format!("#{:02x}{:02x}{:02x}", q(c.r), q(c.g), q(c.b)), c.a)
            }
            FillKind::Gradient(g, geom) => match svg_gradient(g, geom, "g1", bw, bh) {
                Some(def) => {
                    defs = def;
                    ("url(#g1)".to_string(), 1.0)
                }
                None => ("none".to_string(), 1.0),
            },
        };
        let stroke = if stroke_on {
            let c = self.paint.resolve(&st.swatch, st.tint).unwrap_or(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let w = st.weight * s;
            let (dash, cap) = match &st.kind {
                StrokeType::Dashed { pattern } if !pattern.is_empty() => (Some(pattern.iter().map(|d| d * s).collect()), cap_name(&st.cap)),
                StrokeType::Dotted => (Some(vec![0.01, w * 2.0]), "round"),
                StrokeType::Other => {
                    self.notes.unsupported("stroke types other than solid, dashed and dotted (drawn solid)");
                    (None, cap_name(&st.cap))
                }
                _ => (None, cap_name(&st.cap)),
            };
            Some(svg::StrokeSpec {
                color: format!("#{:02x}{:02x}{:02x}", q(c.r), q(c.g), q(c.b)),
                opacity: c.a,
                width: w,
                dash,
                cap,
                join: match st.join.as_str() {
                    "round" => "round",
                    "bevel" => "bevel",
                    _ => "miter",
                },
                miter_limit: st.miter_limit,
            })
        } else {
            None
        };
        if fill == "none" && stroke.is_none() {
            self.empty_frames += 1;
            return;
        }
        let doc_svg = svg::document(&svg::SvgShape {
            width: total_w,
            height: total_h,
            offset: (outset_pt * s, outset_pt * s),
            defs,
            path: &it.path,
            map: &map,
            fill,
            fill_opacity,
            stroke,
            even_odd: it.path.subpaths.len() > 1,
        });
        self.svg_count += 1;
        let src = match self.store.store(&format!("shape-{}-{}.svg", it.id, self.svg_count), "image/svg+xml", doc_svg.as_bytes()) {
            Ok(p) => p,
            Err(e) => {
                self.notes.warn(e);
                return;
            }
        };
        let mut look = Look { appearance: Appearance::default(), css: String::new(), border_px: 0.0, outset_pt, has_fill: true };
        if let Some(sh) = self.shadow_of(it) {
            look.css.push_str(&format!("filter:drop-shadow({}px {}px {}px {});", fmt_num(sh.dx), fmt_num(sh.dy), fmt_num(sh.blur), sh.color.css()));
        }
        let frame = self.frame_rect(plc, outset_pt, cx);
        let mut img = ImageBox::new(src);
        img.fit = Fit::Fill;
        let decorative = it.alt_text.trim().is_empty();
        self.notes.converted("polygons, paths and dashed lines (as SVG pictures)");
        let before = out.len();
        self.push(it, Kind::Image(img), frame, plc, inh, cx, look, name, true, out);
        if let Some(o) = out.get_mut(before) {
            o.decorative = o.decorative || decorative;
        }
    }
}

fn cap_name(c: &str) -> &'static str {
    match c {
        "round" => "round",
        "projecting" => "square",
        _ => "butt",
    }
}
