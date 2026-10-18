//! Object → XHTML rendering.
//!
//! The same renderer feeds the exported EPUB and the editor canvas, so what the author sees
//! while editing is, by construction, what the reader gets. The markup is valid and complete
//! without JavaScript (first quiz question and first gallery image are already "on"); the
//! runtime only adds behaviour.

use colophon_core::geom::fmt_num;
use colophon_core::xhtml::{escape_attr, escape_text, normalize_fragment_with, plain_text};
use colophon_core::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt::Write;

#[derive(Debug, Clone)]
pub struct RenderOptions {
    /// Prefix that turns a project asset path (`images/a.png`) into a URL.
    pub asset_prefix: String,
    /// Editor: draw hidden objects (ghosted) instead of leaving them out of the layout.
    pub show_hidden: bool,
    /// Emit action wiring and navigation links (off for the editor canvas).
    pub interactive: bool,
}

impl RenderOptions {
    /// Options for a page file at `EPUB/pages/<id>.xhtml`.
    pub fn export() -> Self {
        Self { asset_prefix: "../assets/".into(), show_hidden: false, interactive: true }
    }

    pub fn editor(asset_prefix: impl Into<String>) -> Self {
        Self { asset_prefix: asset_prefix.into(), show_hidden: true, interactive: false }
    }
}

/// What a rendered page needs from the package.
#[derive(Debug, Default, Clone)]
pub struct Collected {
    /// Asset paths referenced by the page.
    pub assets: BTreeSet<String>,
    /// The page uses behaviour that needs `colophon.js`.
    pub runtime: bool,
    /// The page contains `<script>` (EPUB requires the `scripted` manifest property).
    pub scripted: bool,
}

pub struct PageHtml {
    /// Children of the `.cl-page` element.
    pub html: String,
    pub collected: Collected,
}

/// DOM id for an object id (always a valid XML name).
pub fn dom_id(id: &str) -> String {
    let mut s: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '-' }).collect();
    if !s.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        s.insert_str(0, "o-");
    }
    s
}

pub fn tag_name(tag: &str) -> String {
    tag.split_whitespace().collect::<Vec<_>>().join("-")
}

/// Percent-encodes a relative path for use in a URL.
pub fn url_path(p: &str) -> String {
    let mut o = String::with_capacity(p.len());
    for b in p.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            o.push(b as char);
        } else {
            let _ = write!(o, "%{b:02X}");
        }
    }
    o
}

/// Renders everything inside a page: master (below), the page's objects, master (above).
pub fn render_page(book: &Book, page: &Page, opts: &RenderOptions) -> PageHtml {
    let mut r = Renderer { book, page: Some(page), opts, col: Collected::default() };
    let mut out = String::new();
    let master = book.master_for(page);
    if let Some(m) = master {
        r.objects(&m.below, true, &mut out);
    }
    r.objects(&page.objects, false, &mut out);
    if let Some(m) = master {
        r.objects(&m.above, true, &mut out);
    }
    PageHtml { html: out, collected: r.col }
}

/// Renders a master on its own (the editor shows it while the author edits the master).
pub fn render_master(book: &Book, master: &Master, opts: &RenderOptions) -> PageHtml {
    let mut r = Renderer { book, page: None, opts, col: Collected::default() };
    let mut out = String::new();
    r.objects(&master.below, false, &mut out);
    r.objects(&master.above, false, &mut out);
    PageHtml { html: out, collected: r.col }
}

/// Inline style for the `.cl-page` element when showing a master alone.
pub fn master_style(book: &Book, master: &Master) -> String {
    let mut s = format!("width:{}px;height:{}px;", fmt_num(book.page_size.w), fmt_num(book.page_size.h));
    if let Some(c) = master.background {
        let _ = write!(s, "background-color:{};", c.css());
    }
    s
}

/// Renders one object (and its children), as the editor does after an edit.
pub fn render_object(book: &Book, page: Option<&Page>, o: &Object, opts: &RenderOptions) -> PageHtml {
    let mut r = Renderer { book, page, opts, col: Collected::default() };
    let mut out = String::new();
    r.object(o, false, &mut out);
    PageHtml { html: out, collected: r.col }
}

/// Inline style for the `.cl-page` element (size and background).
pub fn page_style(book: &Book, page: &Page) -> String {
    let bg = page.background.or_else(|| book.master_for(page).and_then(|m| m.background));
    let mut s = format!("width:{}px;height:{}px;", fmt_num(book.page_size.w), fmt_num(book.page_size.h));
    if let Some(c) = bg {
        let _ = write!(s, "background-color:{};", c.css());
    }
    s
}

struct Renderer<'a> {
    book: &'a Book,
    page: Option<&'a Page>,
    opts: &'a RenderOptions,
    col: Collected,
}

impl Renderer<'_> {
    fn objects(&mut self, list: &[Object], in_master: bool, out: &mut String) {
        for o in list {
            self.object(o, in_master, out);
        }
    }

    fn asset(&mut self, src: &str) -> String {
        self.col.assets.insert(src.to_string());
        format!("{}{}", self.opts.asset_prefix, url_path(src))
    }

    /// Rich text: normalise to XHTML and point `assets/...` references at the package.
    fn rich(&mut self, html: &str) -> String {
        let prefix = self.opts.asset_prefix.clone();
        let mut found: Vec<String> = vec![];
        let mut scripted = false;
        let out = normalize_fragment_with(html, &mut |name, value| match name {
            "src" | "href" | "poster" | "data" if value.starts_with("assets/") => {
                let rel = value["assets/".len()..].split(['#', '?']).next().unwrap_or("").to_string();
                found.push(rel);
                Some(format!("{prefix}{}", &value["assets/".len()..]))
            }
            "src" | "href" | "poster" | "data"
                if value.starts_with("images/")
                    || value.starts_with("media/")
                    || value.starts_with("fonts/")
                    || value.starts_with("audio/")
                    || value.starts_with("video/") =>
            {
                let rel = value.split(['#', '?']).next().unwrap_or("").to_string();
                found.push(rel);
                Some(format!("{prefix}{value}"))
            }
            "style" if value.contains("url(assets/") || value.contains("url('assets/") || value.contains("url(\"assets/")
                || value.contains("url(images/") || value.contains("url('images/") || value.contains("url(\"images/")
                || value.contains("url(fonts/") || value.contains("url('fonts/") || value.contains("url(\"fonts/") => {
                let mut s = value.to_string();
                s = s.replace("url(assets/", &format!("url({prefix}"))
                    .replace("url('assets/", &format!("url('{prefix}"))
                    .replace("url(\"assets/", &format!("url(\"{prefix}"))
                    .replace("url(images/", &format!("url({prefix}images/"))
                    .replace("url('images/", &format!("url('{prefix}images/"))
                    .replace("url(\"images/", &format!("url(\"{prefix}images/"))
                    .replace("url(fonts/", &format!("url({prefix}fonts/"))
                    .replace("url('fonts/", &format!("url('{prefix}fonts/"))
                    .replace("url(\"fonts/", &format!("url(\"{prefix}fonts/"));
                Some(s)
            }
            _ => None,
        });
        let out = if out.contains("data-field=") { self.fill_fields(&out) } else { out };
        if out.contains("<script") {
            scripted = true;
        }
        self.col.assets.extend(found);
        if scripted {
            self.col.scripted = true;
            self.col.runtime = true;
        }
        out
    }

    /// Fills `<span data-field="page">` / `"pages"` with the page number / page count.
    fn fill_fields(&self, html: &str) -> String {
        let number = self.page.and_then(|p| self.book.pages.iter().position(|q| q.id == p.id)).map_or(1, |i| i + 1);
        let mut out = html.to_string();
        for (field, value) in [("page", number), ("pages", self.book.pages.len())] {
            let open = format!("<span data-field=\"{field}\">");
            let mut result = String::with_capacity(out.len());
            let mut rest = out.as_str();
            while let Some(i) = rest.find(&open) {
                result.push_str(&rest[..i]);
                result.push_str(&open);
                result.push_str(&value.to_string());
                let after = &rest[i + open.len()..];
                match after.find("</span>") {
                    Some(j) => rest = &after[j..],
                    None => rest = after,
                }
            }
            result.push_str(rest);
            out = result;
        }
        out
    }

    fn style(&mut self, o: &Object) -> String {
        let f = o.frame;
        let mut s = format!("left:{}px;top:{}px;width:{}px;height:{}px;", fmt_num(f.x), fmt_num(f.y), fmt_num(f.w), fmt_num(f.h));
        if o.rotation != 0.0 {
            let _ = write!(s, "transform:rotate({}deg);", fmt_num(o.rotation));
        }
        if (o.opacity - 1.0).abs() > f32::EPSILON {
            let _ = write!(s, "opacity:{};", fmt_num(o.opacity));
        }
        let a = &o.appearance;
        if let Some(c) = a.fill {
            let _ = write!(s, "background-color:{};", c.css());
        }
        if let Some(b) = &a.border {
            let style = match b.style {
                BorderStyle::Solid => "solid",
                BorderStyle::Dashed => "dashed",
                BorderStyle::Dotted => "dotted",
            };
            let _ = write!(s, "border:{}px {style} {};", fmt_num(b.width), b.color.css());
        }
        let ellipse = matches!(&o.kind, Kind::Shape(ShapeBox { geometry: ShapeGeometry::Ellipse, .. }));
        if ellipse {
            s.push_str("border-radius:50%;");
        } else if a.radius > 0.0 {
            let _ = write!(s, "border-radius:{}px;", fmt_num(a.radius));
        }
        if let Some(sh) = &a.shadow {
            let _ = write!(s, "box-shadow:{}px {}px {}px {}px {};", fmt_num(sh.dx), fmt_num(sh.dy), fmt_num(sh.blur), fmt_num(sh.spread), sh.color.css());
        }
        if let Kind::Shape(ShapeBox { pattern: Some(p), .. }) = &o.kind {
            let url = self.asset(p);
            let _ = write!(s, "background-image:url({url});background-repeat:repeat;");
        }
        if !o.css.trim().is_empty() {
            s.push_str(o.css.trim());
        }
        s
    }

    fn object(&mut self, o: &Object, in_master: bool, out: &mut String) {
        // A tap that only navigates becomes a plain link: it works in every reading system, even without JS.
        let link = if self.opts.interactive { self.nav_link(o) } else { None };
        if let Some(href) = &link {
            let _ = write!(out, "<a class=\"cl-link\" href=\"{}\">", escape_attr(href));
        }
        self.object_inner(o, in_master, link.is_some(), out);
        if link.is_some() {
            out.push_str("</a>");
        }
    }

    fn nav_link(&mut self, o: &Object) -> Option<String> {
        if matches!(o.kind, Kind::Quiz(_) | Kind::Gallery(_) | Kind::Media(_) | Kind::Html(_) | Kind::PanZoom(_)) {
            return None;
        }
        let taps: Vec<&Binding> = o.bindings.iter().filter(|b| b.on == Trigger::Tap).collect();
        let [b] = taps.as_slice() else { return None };
        let [action] = b.actions.as_slice() else { return None };
        self.action_href(action)
    }

    fn action_href(&self, a: &Action) -> Option<String> {
        let idx = self.page.and_then(|p| self.book.pages.iter().position(|q| q.id == p.id));
        match a {
            Action::GoToPage { page } => self.book.page(page).map(|p| format!("{}.xhtml", p.id)),
            Action::NextPage => idx.and_then(|i| self.book.pages.get(i + 1)).map(|p| format!("{}.xhtml", p.id)),
            Action::PrevPage => idx.and_then(|i| i.checked_sub(1)).and_then(|i| self.book.pages.get(i)).map(|p| format!("{}.xhtml", p.id)),
            Action::OpenUrl { url } if !url.trim().is_empty() => Some(url.clone()),
            _ => None,
        }
    }

    /// `data-on-*` attributes (runtime wiring) for everything that is not a plain link.
    fn wiring(&mut self, o: &Object, linked: bool) -> String {
        if !self.opts.interactive || linked {
            return String::new();
        }
        let mut s = String::new();
        let mut tappable = false;
        for (trigger, attr) in [(Trigger::Tap, "data-on-tap"), (Trigger::Load, "data-on-load")] {
            let mut list: Vec<Value> = vec![];
            for b in o.bindings.iter().filter(|b| b.on == trigger) {
                for a in &b.actions {
                    if let Some(v) = self.action_json(a) {
                        list.push(v);
                    }
                }
            }
            if !list.is_empty() {
                self.col.runtime = true;
                tappable |= trigger == Trigger::Tap;
                let _ = write!(s, " {attr}=\"{}\"", escape_attr(&Value::Array(list).to_string()));
            }
        }
        if tappable && !matches!(o.kind, Kind::Button(_)) {
            s.push_str(" role=\"button\" tabindex=\"0\"");
        }
        s
    }

    fn action_json(&mut self, a: &Action) -> Option<Value> {
        let targets = |ts: &[Target]| -> Vec<Value> {
            ts.iter()
                .map(|t| match t {
                    Target::This => json!("this"),
                    Target::Object(id) => json!(["o", dom_id(id)]),
                    Target::Tag(tag) => json!(["t", tag_name(tag)]),
                })
                .collect()
        };
        let fx = |e: &Effect| -> (String, u32) {
            let k = match e.kind {
                EffectKind::None => "none",
                EffectKind::Fade => "fade",
                EffectKind::Zoom => "zoom",
                EffectKind::SlideUp => "up",
                EffectKind::SlideDown => "down",
                EffectKind::SlideLeft => "left",
                EffectKind::SlideRight => "right",
            };
            (k.to_string(), e.duration_ms)
        };
        Some(match a {
            Action::Show { targets: t, effect } => {
                let (k, ms) = fx(effect);
                json!({"a": "show", "t": targets(t), "fx": k, "ms": ms})
            }
            Action::Hide { targets: t, effect } => {
                let (k, ms) = fx(effect);
                json!({"a": "hide", "t": targets(t), "fx": k, "ms": ms})
            }
            Action::Toggle { targets: t, effect } => {
                let (k, ms) = fx(effect);
                json!({"a": "toggle", "t": targets(t), "fx": k, "ms": ms})
            }
            Action::GoToPage { .. } | Action::NextPage | Action::PrevPage => json!({"a": "go", "href": self.action_href(a)?}),
            Action::OpenUrl { url } => json!({"a": "go", "href": url}),
            Action::Script { code } => json!({"a": "js", "code": code}),
        })
    }

    fn object_inner(&mut self, o: &Object, in_master: bool, linked: bool, out: &mut String) {
        let mut cls = String::from("cl-obj");
        let kind_cls = match &o.kind {
            Kind::Text(_) => "cl-text",
            Kind::Image(_) => "cl-image",
            Kind::Shape(_) => "cl-shape",
            Kind::Button(_) => "cl-button",
            Kind::Gallery(_) => "cl-gallery",
            Kind::Quiz(_) => "cl-quiz",
            Kind::Media(_) => "cl-media",
            Kind::PanZoom(_) => "cl-panzoom",
            Kind::Html(_) => "cl-html",
            Kind::Group(_) => "cl-group",
        };
        cls.push(' ');
        cls.push_str(kind_cls);
        if in_master {
            cls.push_str(" cl-m");
        }
        if o.hidden {
            cls.push_str(if self.opts.show_hidden { " cl-ghost" } else { " cl-hide" });
        }
        if !o.class.trim().is_empty() {
            cls.push(' ');
            cls.push_str(o.class.trim());
        }

        let mut attrs = format!(" id=\"{}\" data-obj-id=\"{}\"", dom_id(&o.id), escape_attr(&o.id));
        if !o.tags.is_empty() {
            let tags: Vec<String> = o.tags.iter().map(|t| tag_name(t)).collect();
            let _ = write!(attrs, " data-tags=\"{}\"", escape_attr(&tags.join(" ")));
        }
        let wiring = self.wiring(o, linked);
        attrs.push_str(&wiring);
        if o.decorative {
            attrs.push_str(" aria-hidden=\"true\"");
        }
        if o.class.contains("cl-draggable") || o.class.contains("cl-drop-target") {
            self.col.runtime = true;
        }
        let style = self.style(o);

        match &o.kind {
            Kind::Text(t) => {
                let mut c = cls.clone();
                if let Some(next) = &t.next_box {
                    let _ = write!(attrs, " data-next-box=\"{}\"", escape_attr(&dom_id(next)));
                    self.col.runtime = true;
                }
                match t.valign {
                    VAlign::Top => {}
                    VAlign::Middle => c.push_str(" cl-va-middle"),
                    VAlign::Bottom => c.push_str(" cl-va-bottom"),
                }
                if t.scrollable {
                    c.push_str(" cl-scroll");
                }
                if !t.selectable {
                    c.push_str(" cl-nosel");
                }
                let mut inner = String::new();
                if t.padding > 0.0 {
                    let _ = write!(inner, "padding:{}px;", fmt_num(t.padding));
                }
                if let Some(f) = &t.font_family {
                    let _ = write!(inner, "font-family:{};", css_family(f));
                }
                if let Some(s) = t.font_size {
                    let _ = write!(inner, "font-size:{}px;", fmt_num(s));
                }
                if let Some(c) = t.color {
                    let _ = write!(inner, "color:{};", c.css());
                }
                if let Some(l) = t.line_height {
                    let _ = write!(inner, "line-height:{};", fmt_num(l));
                }
                if let Some(l) = t.letter_spacing {
                    let _ = write!(inner, "letter-spacing:{}px;", fmt_num(l));
                }
                if t.columns > 1 {
                    let _ = write!(inner, "column-count:{};column-gap:{}px;height:100%;box-sizing:border-box;", t.columns, fmt_num(t.column_gap));
                    if let Some(rule) = &t.column_rule {
                        let _ = write!(inner, "column-rule:{rule};");
                    }
                }
                if let Some(align) = &t.text_align {
                    let _ = write!(inner, "text-align:{align};");
                }
                if let Some(indent) = t.text_indent {
                    if indent > 0.0 {
                        let _ = write!(inner, "text-indent:{}px;", fmt_num(indent));
                    }
                }
                if t.hyphens {
                    inner.push_str("hyphens:auto;-webkit-hyphens:auto;");
                }
                let body = self.rich(&t.html);
                let _ = write!(out, "<div class=\"{c}\"{attrs} style=\"{}\"><div class=\"cl-text-in\" style=\"{}\">{body}</div></div>", escape_attr(&style), escape_attr(&inner));
            }
            Kind::Image(i) => {
                let url = self.asset(&i.src);
                let mut img_style = String::new();
                img_style.push_str(match i.fit {
                    Fit::Contain => "object-fit:contain;",
                    Fit::Cover => "object-fit:cover;",
                    Fit::Fill => "object-fit:fill;",
                });
                if (i.zoom - 1.0).abs() > f32::EPSILON || i.pan_x != 0.0 || i.pan_y != 0.0 {
                    let _ = write!(img_style, "transform:translate({}px,{}px) scale({});", fmt_num(i.pan_x), fmt_num(i.pan_y), fmt_num(i.zoom));
                }
                let mut c = cls.clone();
                if i.magnify {
                    c.push_str(" cl-magnify");
                    self.col.runtime = self.col.runtime || self.opts.interactive;
                }
                let alt = if o.decorative { String::new() } else { o.alt.clone() };
                let _ = write!(out, "<div class=\"{c}\"{attrs} style=\"{}\"><img src=\"{url}\" alt=\"{}\" style=\"{img_style}\"/></div>", escape_attr(&style), escape_attr(&alt));
            }
            Kind::Shape(_) => {
                let _ = write!(out, "<div class=\"{cls}\"{attrs} style=\"{}\"></div>", escape_attr(&style));
            }
            Kind::Button(b) => {
                let mut inner = String::new();
                if let Some(f) = &b.font_family {
                    let _ = write!(inner, "font-family:{};", css_family(f));
                }
                if let Some(s) = b.font_size {
                    let _ = write!(inner, "font-size:{}px;", fmt_num(s));
                }
                if let Some(c) = b.color {
                    let _ = write!(inner, "color:{};", c.css());
                }
                let full = format!("{style}{inner}");
                // A wired button is keyboard-operable; a button inside a link is announced as the link.
                let a11y = if attrs.contains("data-on-tap") { " role=\"button\" tabindex=\"0\"" } else { "" };
                let _ = write!(out, "<div class=\"{cls}\"{attrs}{a11y} style=\"{}\"><span>{}</span></div>", escape_attr(&full), escape_text(&b.title));
            }
            Kind::Gallery(g) => self.gallery(o, g, &cls, &attrs, &style, out),
            Kind::Quiz(q) => self.quiz(o, q, &cls, &attrs, &style, out),
            Kind::Media(m) => {
                let url = self.asset(&m.src);
                let tag = if m.media == MediaKind::Audio { "audio" } else { "video" };
                let mut extra = String::new();
                if m.controls {
                    extra.push_str(" controls=\"controls\"");
                }
                if m.autoplay {
                    extra.push_str(" autoplay=\"autoplay\"");
                }
                if m.looping {
                    extra.push_str(" loop=\"loop\"");
                }
                if m.muted {
                    extra.push_str(" muted=\"muted\"");
                }
                if let Some(p) = &m.poster {
                    let purl = self.asset(p);
                    let _ = write!(extra, " poster=\"{purl}\"");
                }
                if !o.alt.is_empty() {
                    let _ = write!(extra, " aria-label=\"{}\"", escape_attr(&o.alt));
                }
                let mt = colophon_core::assets::media_type(&m.src);
                let _ = write!(out, "<div class=\"{cls}\"{attrs} style=\"{}\"><{tag}{extra} preload=\"metadata\" playsinline=\"playsinline\"><source src=\"{url}\" type=\"{mt}\"/></{tag}></div>", escape_attr(&style));
            }
            Kind::PanZoom(z) => {
                let url = self.asset(&z.src);
                self.col.runtime = self.col.runtime || self.opts.interactive;
                let _ = write!(
                    out,
                    "<div class=\"{cls}\"{attrs} data-max=\"{}\" data-pan=\"{}\" data-zoom=\"{}\" style=\"{}\"><img src=\"{url}\" alt=\"{}\"/></div>",
                    fmt_num(z.max_zoom),
                    u8::from(z.pan),
                    u8::from(z.zoom),
                    escape_attr(&style),
                    escape_attr(&o.alt)
                );
            }
            Kind::Html(h) => {
                let mut c = cls.clone();
                if h.scrollable {
                    c.push_str(" cl-scroll");
                }
                let body = self.rich(&h.html);
                let _ = write!(out, "<div class=\"{c}\"{attrs} style=\"{}\">{body}</div>", escape_attr(&style));
            }
            Kind::Group(g) => {
                let _ = write!(out, "<div class=\"{cls}\"{attrs} style=\"{}\">", escape_attr(&style));
                self.objects(&g.children, in_master, out);
                out.push_str("</div>");
            }
        }
    }

    fn gallery(&mut self, o: &Object, g: &Gallery, cls: &str, attrs: &str, style: &str, out: &mut String) {
        self.col.runtime = self.col.runtime || self.opts.interactive;
        let mut vars = String::new();
        if let Some(c) = g.accent {
            let _ = write!(vars, "--cl-accent:{};", c.css());
        }
        if let Some(c) = g.text_color {
            let _ = write!(vars, "--cl-text:{};", c.css());
        }
        if let Some(f) = &g.font_family {
            let _ = write!(vars, "font-family:{};", css_family(f));
        }
        let label = if o.alt.is_empty() { "Image gallery" } else { &o.alt };
        let _ = write!(
            out,
            "<div class=\"{cls}\"{attrs} role=\"group\" aria-roledescription=\"carousel\" aria-label=\"{}\" data-arrows=\"{}\" data-full=\"{}\" style=\"{}\">",
            escape_attr(label),
            u8::from(g.arrows),
            u8::from(g.fullscreen),
            escape_attr(&format!("{style}{vars}"))
        );
        if !g.title.is_empty() {
            let _ = write!(out, "<div class=\"cl-g-title\">{}</div>", escape_text(&g.title));
        }
        out.push_str("<div class=\"cl-g-stage\">");
        for (i, it) in g.items.iter().enumerate() {
            let url = self.asset(&it.src);
            let alt = if !it.alt.is_empty() { it.alt.clone() } else { plain_text(&it.caption) };
            let on = if i == 0 { " cl-on" } else { "" };
            let _ = write!(out, "<figure class=\"cl-g-slide{on}\"><img src=\"{url}\" alt=\"{}\"/>", escape_attr(&alt));
            if g.captions && !it.caption.trim().is_empty() {
                let cap = self.rich(&it.caption);
                let _ = write!(out, "<figcaption>{cap}</figcaption>");
            }
            out.push_str("</figure>");
        }
        if g.arrows && g.items.len() > 1 {
            out.push_str("<button type=\"button\" class=\"cl-g-prev\" aria-label=\"Previous image\">\u{2039}</button><button type=\"button\" class=\"cl-g-next\" aria-label=\"Next image\">\u{203a}</button>");
        }
        out.push_str("</div>");
        if g.thumbnails && g.items.len() > 1 {
            out.push_str("<div class=\"cl-g-thumbs\">");
            for (i, it) in g.items.iter().enumerate() {
                let url = self.asset(&it.src);
                let on = if i == 0 { " cl-on" } else { "" };
                let _ = write!(out, "<button type=\"button\" class=\"cl-g-thumb{on}\" aria-label=\"Image {}\"><img src=\"{url}\" alt=\"\"/></button>", i + 1);
            }
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }

    fn quiz(&mut self, o: &Object, q: &Quiz, cls: &str, attrs: &str, style: &str, out: &mut String) {
        self.col.runtime = self.col.runtime || self.opts.interactive;
        let mut vars = String::new();
        if let Some(c) = q.accent {
            let _ = write!(vars, "--cl-accent:{};", c.css());
        }
        if let Some(c) = q.text_color {
            let _ = write!(vars, "--cl-text:{};", c.css());
        }
        if let Some(f) = &q.font_family {
            let _ = write!(vars, "font-family:{};", css_family(f));
        }
        if let Some(s) = q.font_size {
            let _ = write!(vars, "font-size:{}px;", fmt_num(s));
        }
        let layout = if q.layout == QuizLayout::Paged { "paged" } else { "scroll" };
        let base = dom_id(&o.id);
        let _ = write!(
            out,
            "<div class=\"{cls} cl-q-{layout}\"{attrs} data-layout=\"{layout}\" data-missed=\"{}\" data-reset=\"{}\" style=\"{}\">",
            u8::from(q.show_missed),
            u8::from(q.allow_reset),
            escape_attr(&format!("{style}{vars}"))
        );
        if !q.title.is_empty() {
            let _ = write!(out, "<div class=\"cl-q-title\">{}</div>", escape_text(&q.title));
        }
        for (qi, qu) in q.questions.iter().enumerate() {
            let on = if qi == 0 { " cl-on" } else { "" };
            let multi = qu.is_multi();
            let kind = if multi { "checkbox" } else { "radio" };
            let qtext = self.rich(&qu.text);
            let _ = write!(out, "<section class=\"cl-q{on}\" data-multi=\"{}\"><div class=\"cl-q-text\">{qtext}</div><ul class=\"cl-q-answers\">", u8::from(multi));
            for (ai, a) in qu.answers.iter().enumerate() {
                let text = self.rich(&a.text);
                let _ = write!(
                    out,
                    "<li class=\"cl-a\" data-correct=\"{}\"><label><input type=\"{kind}\" name=\"{base}-q{qi}\" value=\"{ai}\"/><span class=\"cl-a-text\">{text}</span></label>",
                    u8::from(a.correct)
                );
                if !a.feedback.trim().is_empty() {
                    let fb = self.rich(&a.feedback);
                    let _ = write!(out, "<div class=\"cl-a-fb\">{fb}</div>");
                }
                out.push_str("</li>");
            }
            out.push_str("</ul>");
            if !qu.explanation.trim().is_empty() {
                let ex = self.rich(&qu.explanation);
                let _ = write!(out, "<div class=\"cl-q-expl\">{ex}</div>");
            }
            out.push_str("</section>");
        }
        out.push_str("<div class=\"cl-q-bar\">");
        if q.layout == QuizLayout::Paged && q.questions.len() > 1 {
            out.push_str("<button type=\"button\" class=\"cl-q-prev\" aria-label=\"Previous question\">\u{2039}</button><span class=\"cl-q-pos\" aria-live=\"polite\"></span><button type=\"button\" class=\"cl-q-next\" aria-label=\"Next question\">\u{203a}</button>");
        }
        out.push_str("<button type=\"button\" class=\"cl-q-check\">Check</button>");
        if q.allow_reset {
            out.push_str("<button type=\"button\" class=\"cl-q-reset\">Reset</button>");
        }
        out.push_str("</div><div class=\"cl-q-result\" aria-live=\"polite\"></div></div>");
    }
}

fn css_family(f: &str) -> String {
    let f = f.trim();
    if f.contains(['"', '\'', ',']) || !f.contains(' ') { f.to_string() } else { format!("'{f}'") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_with(o: Object) -> (Book, String) {
        let mut b = Book::new("T");
        b.pages[0].objects.push(o);
        let html = render_page(&b, &b.pages[0], &RenderOptions::export()).html;
        (b, html)
    }

    #[test]
    fn text_object_is_positioned_and_normalised() {
        let mut o = Object::new("o1", "t", Rect::new(10.0, 20.5, 300.0, 40.0), Kind::Text(TextBox::new("<p>a&nbsp;b<br>c</p>")));
        o.opacity = 0.5;
        let (_, html) = page_with(o);
        assert!(html.contains("left:10px;top:20.5px;width:300px;height:40px;opacity:0.5;"), "{html}");
        assert!(html.contains("<p>a\u{a0}b<br/>c</p>"), "{html}");
    }

    #[test]
    fn hidden_and_ghost() {
        let mut o = Object::new("o1", "t", Rect::new(0.0, 0.0, 10.0, 10.0), Kind::Shape(ShapeBox::default()));
        o.hidden = true;
        let (b, html) = page_with(o);
        assert!(html.contains("cl-hide"));
        let editor = render_page(&b, &b.pages[0], &RenderOptions::editor("asset://")).html;
        assert!(editor.contains("cl-ghost") && !editor.contains("cl-hide"));
    }

    #[test]
    fn navigation_only_taps_become_links() {
        let mut b = Book::new("Nav");
        let second = b.blank_page("Two");
        let second_id = second.id.clone();
        b.pages.push(second);
        let mut btn = Object::new("o1", "b", Rect::new(0.0, 0.0, 80.0, 30.0), Kind::Button(Button { title: "Next".into(), font_family: None, font_size: None, color: None }));
        btn.bindings.push(Binding { on: Trigger::Tap, actions: vec![Action::NextPage] });
        b.pages[0].objects.push(btn);
        let r = render_page(&b, &b.pages[0], &RenderOptions::export());
        assert!(r.html.starts_with(&format!("<a class=\"cl-link\" href=\"{second_id}.xhtml\">")), "{}", r.html);
        assert!(!r.collected.runtime, "plain links need no script");
    }

    #[test]
    fn show_hide_actions_are_wired_for_the_runtime() {
        let mut b = Book::new("Wire");
        let mut card = Object::new("o2", "card", Rect::new(0.0, 0.0, 50.0, 50.0), Kind::Shape(ShapeBox::default()));
        card.hidden = true;
        card.tags = vec!["deck one".into()];
        let mut btn = Object::new("o1", "b", Rect::new(0.0, 0.0, 80.0, 30.0), Kind::Button(Button { title: "Open".into(), font_family: None, font_size: None, color: None }));
        btn.bindings.push(Binding {
            on: Trigger::Tap,
            actions: vec![Action::Show { targets: vec![Target::Object("o2".into()), Target::Tag("deck one".into())], effect: Effect { kind: EffectKind::Fade, duration_ms: 200 } }],
        });
        b.pages[0].objects.extend([card, btn]);
        let r = render_page(&b, &b.pages[0], &RenderOptions::export());
        assert!(r.collected.runtime);
        assert!(r.html.contains("data-tags=\"deck-one\""));
        assert!(r.html.contains("&quot;a&quot;:&quot;show&quot;"), "{}", r.html);
    }

    #[test]
    fn quiz_markup_is_complete_without_script() {
        let quiz = Quiz {
            title: "Check".into(),
            questions: vec![Question {
                id: "q1".into(),
                text: "<p>Which?</p>".into(),
                answers: vec![
                    Answer { id: "a1".into(), text: "One".into(), correct: true, feedback: "Because.".into() },
                    Answer { id: "a2".into(), text: "Two".into(), correct: false, feedback: String::new() },
                ],
                explanation: "<p>Why.</p>".into(),
            }],
            ..Default::default()
        };
        let (_, html) = page_with(Object::new("o1", "q", Rect::new(0.0, 0.0, 400.0, 300.0), Kind::Quiz(quiz)));
        assert!(html.contains("type=\"radio\""));
        assert!(html.contains("data-correct=\"1\""));
        assert!(html.contains("class=\"cl-a-fb\">Because."));
        assert!(html.contains("cl-q-expl"));
    }

    #[test]
    fn asset_references_in_rich_text_are_rewritten_and_collected() {
        let o = Object::new("o1", "t", Rect::new(0.0, 0.0, 100.0, 100.0), Kind::Text(TextBox::new("<p><img src=\"assets/images/a b.png\" alt=\"\"/></p>")));
        let mut b = Book::new("T");
        b.pages[0].objects.push(o);
        let r = render_page(&b, &b.pages[0], &RenderOptions::export());
        assert!(r.html.contains("src=\"../assets/images/a b.png\""), "{}", r.html);
        assert!(r.collected.assets.contains("images/a b.png"));
    }

    #[test]
    fn page_number_fields_are_filled_per_page() {
        let mut b = Book::new("F");
        let second = b.blank_page("Two");
        b.pages.push(second);
        let footer = Object::new("o9", "n", Rect::new(0.0, 0.0, 100.0, 20.0), Kind::Text(TextBox::new("<p>Page <span data-field=\"page\">#</span> of <span data-field=\"pages\"></span></p>")));
        b.masters.push(Master { id: "m".into(), name: "M".into(), background: None, below: vec![], above: vec![footer] });
        b.default_master = Some("m".into());
        let one = render_page(&b, &b.pages[0], &RenderOptions::export()).html;
        let two = render_page(&b, &b.pages[1], &RenderOptions::export()).html;
        assert!(one.contains("Page <span data-field=\"page\">1</span> of <span data-field=\"pages\">2</span>"), "{one}");
        assert!(two.contains("<span data-field=\"page\">2</span>"), "{two}");
    }

    #[test]
    fn dom_ids_are_valid_names() {
        assert_eq!(dom_id("o12"), "o12");
        assert_eq!(dom_id("12"), "o-12");
        assert_eq!(dom_id("a b"), "a-b");
    }
}
