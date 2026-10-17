//! Rich text: iBooks paragraphs and character styles -> inline-styled HTML for a Colophon text box.
//!
//! iBooks exports every text style as a CSS class (`class="s4 s5"` on the paragraph, `class="c1"`
//! on a run). The classes are resolved here and written as inline `style` attributes, so the text
//! box stays self-contained and editable. Page breaks that fall inside flowing body text are
//! marked by `<a class="pageShape" id="pageN">`; they are kept as markers so the flow can be cut
//! into one text box per page.

use super::css::{Decls, Sheet, length};
use colophon_core::geom::fmt_num;
use colophon_core::xhtml::{escape_attr, escape_text};
use colophon_core::Color;
use roxmltree::Node;
use std::collections::HashMap;

/// iBooks font sizes are percentages of 12 pt; its points and Colophon pixels are 1:1.
pub const BASE_SIZE: f32 = 12.0;
/// iBooks `line-height: 1.40em` is a multiple of the font's natural line height, not of its size.
/// Measured against the line positions iBooks itself recorded (see docs/DESIGN.md).
pub const NATURAL_LINE: f32 = 1.13;

pub const MARK_OPEN: char = '\u{E000}';
pub const MARK_CLOSE: char = '\u{E001}';

/// Parses `#rgb`, `#rrggbb`, `rgb(r,g,b)` and `rgba(r,g,b,a)`; `none`/`transparent` give `None`.
pub fn css_color(v: &str) -> Option<Color> {
    let v = v.trim();
    if v.is_empty() || v == "none" || v == "transparent" || v.starts_with("url(") {
        return None;
    }
    if v.starts_with('#') {
        return Color::parse(v);
    }
    let inner = v.strip_prefix("rgba(").or_else(|| v.strip_prefix("rgb("))?.strip_suffix(')')?;
    let n: Vec<f32> = inner.split(',').filter_map(|p| p.trim().parse::<f32>().ok()).collect();
    if n.len() < 3 {
        return None;
    }
    let a = n.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0);
    let c = |x: f32| x.round().clamp(0.0, 255.0) as u8;
    let col = Color::rgba(c(n[0]), c(n[1]), c(n[2]), (a * 255.0).round() as u8);
    (col.a > 0).then_some(col)
}

/// Lower-case letters and digits only: `"DINCondensed-Bold"` and `"DIN Condensed Bold"` compare equal.
pub fn font_key(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_ascii_lowercase()
}

/// `"Helvetica Neue"` -> a CSS family list with a generic fallback. `fonts` maps `font_key`s of the
/// fonts the book embeds to their family names, so PostScript names resolve to the shipped font.
pub fn font_stack(raw: &str, fonts: &HashMap<String, String>) -> String {
    let first = raw.split(',').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'').trim();
    if first.is_empty() {
        return String::new();
    }
    // PostScript names (`HelveticaNeue-CondensedBold`) are not family names a browser knows.
    let family = match first.split_once('-') {
        Some((fam, _)) if fam.eq_ignore_ascii_case("HelveticaNeue") => "Helvetica Neue",
        _ => first,
    };
    let family = fonts.get(&font_key(first)).map(String::as_str).unwrap_or(family);
    let lower = family.to_ascii_lowercase();
    let generic = if ["times", "georgia", "palatino", "garamond", "baskerville", "cambria", "book"].iter().any(|k| lower.contains(k)) {
        "serif"
    } else if ["courier", "menlo", "monaco", "consolas", "mono"].iter().any(|k| lower.contains(k)) {
        "monospace"
    } else {
        "sans-serif"
    };
    if lower.starts_with("helvetica") {
        format!("\"{family}\",Helvetica,Arial,{generic}")
    } else {
        format!("\"{family}\",{generic}")
    }
}

fn size_px(v: &str) -> Option<f32> {
    let v = v.trim();
    if let Some(p) = v.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|p| p / 100.0 * BASE_SIZE);
    }
    if let Some(e) = v.strip_suffix("em") {
        return e.trim().parse::<f32>().ok().map(|e| e * BASE_SIZE);
    }
    length(v)
}

/// The font size in pixels a class set resolves to (used to decide caption/label sizes).
pub fn font_size_of(d: &Decls) -> Option<f32> {
    d.get("font-size").and_then(size_px)
}

/// Inline CSS for one paragraph or run. `paragraph` also emits block properties.
pub fn inline_style(d: &Decls, paragraph: bool, fonts: &HashMap<String, String>) -> String {
    let mut s = String::new();
    let mut put = |k: &str, v: String| {
        s.push_str(k);
        s.push(':');
        s.push_str(&v);
        s.push(';');
    };
    if let Some(f) = d.get("font-family") {
        let stack = font_stack(f, fonts);
        if !stack.is_empty() {
            put("font-family", stack);
        }
    }
    if let Some(px) = font_size_of(d) {
        put("font-size", format!("{}px", fmt_num(px)));
    }
    let mut bold = d.get("font-weight").is_some_and(|w| w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600));
    if d.get("font-family").is_some_and(|f| f.to_ascii_lowercase().contains("bold")) {
        bold = true;
    }
    if bold {
        put("font-weight", "bold".into());
    }
    if d.get("font-style").is_some_and(|w| w == "italic" || w == "oblique") {
        put("font-style", "italic".into());
    }
    if let Some(c) = d.get("color").and_then(css_color) {
        put("color", c.css());
    }
    if d.get("font-variant").is_some_and(|v| v.contains("small-caps")) {
        put("font-variant", "small-caps".into());
    }
    let ibooks = |k: &str| d.get(k).is_some_and(|v| v != "none");
    let mut deco = vec![];
    if d.get("text-decoration").is_some_and(|v| v.contains("underline")) || ibooks("-ibooks-underline-type") {
        deco.push("underline");
    }
    if d.get("text-decoration").is_some_and(|v| v.contains("line-through")) || ibooks("-ibooks-strikethru-type") {
        deco.push("line-through");
    }
    if !deco.is_empty() {
        put("text-decoration", deco.join(" "));
    }
    if let Some(t) = d.get("text-transform").filter(|t| *t != "none") {
        put("text-transform", t.to_string());
    }
    if let Some(ls) = d.len("letter-spacing").filter(|v| v.abs() > 0.001) {
        put("letter-spacing", format!("{}px", fmt_num(ls)));
    }
    if let Some(v) = d.get("background-color").and_then(css_color) {
        put("background-color", v.css());
    }
    if paragraph {
        if let Some(lh) = d.get("line-height") {
            if let Some(em) = lh.strip_suffix("em").and_then(|e| e.trim().parse::<f32>().ok()) {
                put("line-height", fmt_num(em * NATURAL_LINE));
            } else if let Some(px) = length(lh) {
                put("line-height", format!("{}px", fmt_num(px)));
            }
        }
        for side in ["top", "bottom", "left", "right"] {
            let key = format!("margin-{side}");
            match d.len(&key) {
                Some(m) if m.abs() > 0.001 => put(&key, format!("{}px", fmt_num(m))),
                _ if side == "top" || side == "bottom" => put(&key, "0".into()),
                _ => {}
            }
        }
        if let Some(a) = d.get("text-align").filter(|a| matches!(*a, "right" | "center" | "justify")) {
            put("text-align", a.to_string());
        }
        if let Some(i) = d.len("text-indent").filter(|v| v.abs() > 0.001) {
            put("text-indent", format!("{}px", fmt_num(i)));
        }
    }
    s
}

/// Where a link inside a book ends up in the Colophon project.
#[derive(Default)]
pub struct LinkMap {
    /// `content12.xhtml` -> page ids of that file, in order.
    pub files: HashMap<String, Vec<String>>,
    /// `glossary19.xhtml` -> id of the glossary page that holds the term.
    pub glossary: HashMap<String, String>,
    /// `font_key` of each embedded font -> its family name.
    pub fonts: HashMap<String, String>,
}

impl LinkMap {
    /// Rewrites a link target for Colophon (`<page id>.xhtml`); external links pass through.
    pub fn map(&self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() || href.starts_with('#') {
            return None;
        }
        if href.contains("://") || href.starts_with("mailto:") {
            return Some(href.to_string());
        }
        let (file, frag) = match href.split_once('#') {
            Some((f, g)) => (f, g),
            None => (href, ""),
        };
        let file = file.rsplit('/').next().unwrap_or(file);
        if let Some(p) = self.glossary.get(file) {
            return Some(format!("{p}.xhtml"));
        }
        let pages = self.files.get(file)?;
        let n = frag.strip_prefix("page").and_then(|n| n.parse::<usize>().ok()).unwrap_or(1);
        pages.get(n.saturating_sub(1)).or_else(|| pages.first()).map(|p| format!("{p}.xhtml"))
    }
}

pub struct HtmlWriter<'a> {
    pub sheet: &'a Sheet,
    pub links: &'a LinkMap,
    /// Write the paragraph class styles (off for glossary entries, which use one uniform look).
    pub para_styles: bool,
    out: String,
    stack: Vec<(String, String)>,
    /// `epub:type="noteref"` links met inside the text (ids of the pop-over asides they open).
    pub note_refs: Vec<String>,
    pub dropped: usize,
    /// Items written so far in the run of adjacent numbered lists (iBooks writes one `<ol>` per
    /// paragraph style, and its numbering carries on across them).
    ol_run: Option<usize>,
}

impl<'a> HtmlWriter<'a> {
    pub fn new(sheet: &'a Sheet, links: &'a LinkMap) -> Self {
        HtmlWriter { sheet, links, para_styles: true, out: String::new(), stack: vec![], note_refs: vec![], dropped: 0, ol_run: None }
    }

    pub fn finish(self) -> String {
        self.out
    }

    fn open(&mut self, tag: &str, attrs: &str) {
        let html = if attrs.is_empty() { format!("<{tag}>") } else { format!("<{tag} {attrs}>") };
        self.out.push_str(&html);
        self.stack.push((tag.to_string(), html));
    }

    fn close(&mut self) {
        if let Some((tag, _)) = self.stack.pop() {
            self.out.push_str(&format!("</{tag}>"));
        }
    }

    /// A page break inside the flow: close what is open, drop the marker, reopen it.
    fn marker(&mut self, id: &str) {
        let open: Vec<(String, String)> = self.stack.clone();
        for (tag, _) in open.iter().rev() {
            self.out.push_str(&format!("</{tag}>"));
        }
        self.out.push(MARK_OPEN);
        self.out.push_str(id);
        self.out.push(MARK_CLOSE);
        for (_, html) in &open {
            self.out.push_str(html);
        }
    }

    pub fn write_children(&mut self, n: Node) {
        for c in n.children() {
            self.write(c);
        }
    }

    pub fn write(&mut self, n: Node) {
        if n.is_text() {
            let t = n.text().unwrap_or("");
            self.out.push_str(&escape_text(&t.replace('\u{fffc}', "")));
            return;
        }
        if !n.is_element() {
            return;
        }
        let tag = n.tag_name().name();
        let class = n.attribute("class").unwrap_or("");
        match tag {
            "a" => {
                let is_marker = class.split_whitespace().any(|c| c == "pageShape" || c == "page");
                if is_marker {
                    if let Some(id) = n.attribute("id").filter(|i| i.starts_with("page")) {
                        self.marker(id);
                    }
                    return;
                }
                let href = n.attribute("href");
                let noteref = n.attribute(("http://www.idpf.org/2007/ops", "type")) == Some("noteref") || n.attribute("epub:type") == Some("noteref");
                if let (true, Some(h)) = (noteref, href) {
                    self.note_refs.push(h.trim_start_matches('#').to_string());
                    self.write_children(n);
                    return;
                }
                match href.and_then(|h| self.links.map(h)) {
                    Some(h) => {
                        let attrs = format!("href=\"{}\"", escape_attr(&h));
                        self.open("a", &attrs);
                        self.write_children(n);
                        self.close();
                    }
                    None => {
                        if href.is_some() {
                            self.dropped += 1;
                        }
                        self.write_children(n);
                    }
                }
            }
            "p" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let tag = if tag == "li" { "li" } else { "p" };
                if tag == "p" {
                    self.ol_run = None;
                }
                if !n.has_children() {
                    return;
                }
                let mut attrs = String::new();
                let mut style = if self.para_styles { inline_style(&self.sheet.classes_of(class), true, &self.links.fonts) } else { String::new() };
                if n.descendants().filter(|d| d.is_text()).any(|d| d.text().is_some_and(|t| t.contains('\t') || t.contains("  "))) {
                    style.push_str("white-space:pre-wrap;");
                }
                if !style.is_empty() {
                    attrs = format!("style=\"{}\"", escape_attr(&style));
                }
                self.open(tag, &attrs);
                self.write_children(n);
                self.close();
            }
            "span" | "b" | "i" | "em" | "strong" | "u" | "s" | "sup" | "sub" => {
                let style = inline_style(&self.sheet.classes_of(class), false, &self.links.fonts);
                let keep = !matches!(tag, "span") || !style.is_empty();
                if keep {
                    let name = if tag == "span" { "span" } else { tag };
                    let attrs = if style.is_empty() { String::new() } else { format!("style=\"{}\"", escape_attr(&style)) };
                    self.open(name, &attrs);
                    self.write_children(n);
                    self.close();
                } else {
                    self.write_children(n);
                }
            }
            "br" => self.out.push_str("<br/>"),
            "ul" | "ol" => {
                let mut attrs = String::new();
                if tag == "ol" {
                    let items = n.children().filter(|c| c.is_element() && c.tag_name().name() == "li").count();
                    let start = n.attribute("start").and_then(|s| s.parse::<usize>().ok()).or(self.ol_run.map(|c| c + 1));
                    if let Some(st) = start.filter(|s| *s > 1) {
                        attrs = format!("start=\"{st}\"");
                    }
                    self.ol_run = Some(start.unwrap_or(1) - 1 + items);
                } else {
                    self.ol_run = None;
                }
                self.open(tag, &attrs);
                self.write_children(n);
                self.close();
            }
            // Embedded drawings and widgets are positioned objects of their own, not text.
            "object" | "svg" | "img" | "video" | "table" | "aside" => self.dropped += 1,
            _ => self.write_children(n),
        }
    }
}

/// Splits flowing text at its page markers: `[(marker id of the page this chunk starts, html)]`.
/// The first chunk (before any marker) has `None`.
pub fn split_at_markers(html: &str) -> Vec<(Option<String>, String)> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut id: Option<String> = None;
    let mut chars = html.char_indices().peekable();
    let mut last = 0;
    while let Some((i, ch)) = chars.next() {
        if ch == MARK_OPEN {
            cur.push_str(&html[last..i]);
            let rest = &html[i + ch.len_utf8()..];
            let end = rest.find(MARK_CLOSE).unwrap_or(rest.len());
            out.push((id.take(), std::mem::take(&mut cur)));
            id = Some(rest[..end].to_string());
            let skip_to = i + ch.len_utf8() + end + MARK_CLOSE.len_utf8();
            last = skip_to.min(html.len());
            while chars.peek().is_some_and(|(j, _)| *j < last) {
                chars.next();
            }
        }
    }
    cur.push_str(&html[last..]);
    out.push((id, cur));
    out.into_iter().map(|(i, h)| (i, tidy(&h))).collect()
}

/// Removes `<p ...></p>` / `<span ...></span>` pairs with nothing inside.
pub fn tidy(html: &str) -> String {
    let mut s = html.to_string();
    loop {
        let mut changed = false;
        for tag in ["p", "span", "b", "i", "a", "li"] {
            let close = format!("</{tag}>");
            let mut idx = 0;
            while let Some(pos) = s[idx..].find(&close) {
                let abs = idx + pos;
                let before = &s[..abs];
                if before.ends_with('>') {
                    if let Some(lt) = before.rfind('<') {
                        let open = &before[lt..];
                        if open.starts_with(&format!("<{tag} ")) || open == format!("<{tag}>") {
                            s.replace_range(lt..abs + close.len(), "");
                            changed = true;
                            idx = lt;
                            continue;
                        }
                    }
                }
                idx = abs + close.len();
            }
        }
        if !changed {
            return s;
        }
    }
}

/// iBooks ignores a paragraph's space-before at the top of a text frame; CSS does not.
pub fn zero_leading_margin(html: &str) -> String {
    let Some(p) = html.find("<p ") else { return html.to_string() };
    let Some(end) = html[p..].find('>') else { return html.to_string() };
    let tag = &html[p..p + end];
    let Some(m) = tag.find("margin-top:") else { return html.to_string() };
    let val_start = p + m + "margin-top:".len();
    let val_len = html[val_start..].find(';').unwrap_or(0);
    let mut out = String::with_capacity(html.len());
    out.push_str(&html[..val_start]);
    out.push('0');
    out.push_str(&html[val_start + val_len..]);
    out
}

/// The visible text of an HTML fragment (tags removed, entities of the few kinds we write decoded).
pub fn plain_text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
}

pub fn is_blank(html: &str) -> bool {
    plain_text(html).chars().all(|c| c.is_whitespace() || c == '\u{a0}')
}

/// Drops blank paragraphs at the end (spacer paragraphs iBooks authors use to push text down).
pub fn trim_blank_tail(html: &str) -> String {
    let mut s = html.trim_end().to_string();
    while s.ends_with("</p>") {
        let Some(start) = s.rfind("<p") else { break };
        if is_blank(&s[start..]) {
            s.truncate(start);
        } else {
            break;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ibooks::css;

    fn write(xml: &str, sheet: &Sheet, links: &LinkMap) -> String {
        let doc = roxmltree::Document::parse(xml).unwrap();
        let mut w = HtmlWriter::new(sheet, links);
        w.write_children(doc.root_element());
        w.finish()
    }

    #[test]
    fn colours_and_fonts() {
        assert_eq!(css_color("#EBEBEB"), Some(Color::rgb(235, 235, 235)));
        assert_eq!(css_color("rgba(0,0,0,0.500000)"), Some(Color::rgba(0, 0, 0, 128)));
        assert_eq!(css_color("none"), None);
        assert_eq!(css_color("rgba(0,0,0,0)"), None);
        let none = HashMap::new();
        assert_eq!(font_stack("\"Helvetica Neue\"", &none), "\"Helvetica Neue\",Helvetica,Arial,sans-serif");
        assert_eq!(font_stack("\"HelveticaNeue-CondensedBold\"", &none), "\"Helvetica Neue\",Helvetica,Arial,sans-serif");
        assert_eq!(font_stack("\"Palatino\"", &none), "\"Palatino\",serif");
        let mut shipped = HashMap::new();
        shipped.insert(font_key("DIN Condensed Bold"), "DIN Condensed Bold".to_string());
        assert_eq!(font_stack("\"DINCondensed-Bold\"", &shipped), "\"DIN Condensed Bold\",sans-serif");
    }

    #[test]
    fn styles_become_inline() {
        let sheet = css::parse(".s1{color:#444444;font-family:\"Helvetica Neue\";font-size:125.00%;line-height:1.40em;margin-bottom:14.00pt;margin-top:0;text-align:left}.s2{font-size:133.33%}.c1{font-weight:bold}");
        let links = LinkMap::default();
        let html = write("<d><p class=\"s1 s2\">a <span class=\"c1\">b</span> &amp; c</p></d>", &sheet, &links);
        assert!(html.starts_with("<p style=\""), "{html}");
        assert!(html.contains("font-size:16px;"), "{html}");
        assert!(html.contains("color:#444444;"), "{html}");
        assert!(html.contains("line-height:1.58;"), "{html}");
        assert!(html.contains("margin-bottom:14px;"), "{html}");
        assert!(html.contains("<span style=\"font-weight:bold;\">b</span>"), "{html}");
        assert!(html.contains("&amp; c</p>"), "{html}");
    }

    #[test]
    fn links_are_mapped_and_markers_split_the_flow() {
        let sheet = Sheet::default();
        let mut links = LinkMap::default();
        links.files.insert("content5.xhtml".into(), vec!["p7".into(), "p8".into()]);
        links.glossary.insert("glossary9.xhtml".into(), "p99".into());
        let xml = "<d><p>See <a href=\"content5.xhtml#page2\">there</a>, <a href=\"glossary9.xhtml\">term</a>, <a href=\"http://x.org/\">web</a>, <a href=\"missing.xhtml\">gone</a>.</p></d>";
        let html = write(xml, &sheet, &links);
        let p = "<p style=\"margin-top:0;margin-bottom:0;\">";
        assert_eq!(html, format!("{p}See <a href=\"p8.xhtml\">there</a>, <a href=\"p99.xhtml\">term</a>, <a href=\"http://x.org/\">web</a>, gone.</p>"));

        let flow = "<d><p><a id=\"page1\" class=\"pageShape\"/>one <b>two<a id=\"page2\" class=\"pageShape\"/> three</b></p><p>four</p></d>";
        let html = write(flow, &sheet, &links);
        let chunks = split_at_markers(&html);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0], (None, String::new()));
        assert_eq!(chunks[1], (Some("page1".into()), format!("{p}one <b>two</b></p>")));
        assert_eq!(chunks[2], (Some("page2".into()), format!("{p}<b> three</b></p>{p}four</p>")));
    }

    #[test]
    fn first_paragraph_space_before_is_dropped() {
        assert_eq!(zero_leading_margin("<p style=\"color:red;margin-top:36px;margin-bottom:9px;\">a</p><p style=\"margin-top:5px;\">b</p>"), "<p style=\"color:red;margin-top:0;margin-bottom:9px;\">a</p><p style=\"margin-top:5px;\">b</p>");
        assert_eq!(zero_leading_margin("<p>x</p>"), "<p>x</p>");
    }

    #[test]
    fn blank_paragraphs() {
        let h = "<p>text</p><p>\u{a0}</p><p>\u{a0}</p>";
        assert_eq!(trim_blank_tail(h), "<p>text</p>");
        assert!(is_blank("<p>\u{a0}</p>"));
        assert!(!is_blank("<p>x</p>"));
        assert_eq!(tidy("<p style=\"a\"></p><p>x</p>"), "<p>x</p>");
    }
}
