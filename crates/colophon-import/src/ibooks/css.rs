//! A small CSS reader for the stylesheets iBooks Author writes.
//!
//! Three kinds of file matter:
//! * `assets/css/contentN.css`: `.sN` (paragraph/shape styles), `.cN` (character styles) and
//!   `#id` rules (geometry of things inside a widget);
//! * `assets/css/contentN-paginated.css`: one `@page ::nth-instance { ... }` per landscape page,
//!   each listing the positioned `::slot(id)` rules and the order of the slots;
//! * the `-flow` (portrait) sheets, which are not used.

use std::collections::HashMap;

/// Ordered `property: value` pairs. Later entries win.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decls(pub Vec<(String, String)>);

impl Decls {
    pub fn get(&self, prop: &str) -> Option<&str> {
        self.0.iter().rev().find(|(k, _)| k == prop).map(|(_, v)| v.as_str())
    }

    pub fn extend(&mut self, other: &Decls) {
        self.0.extend(other.0.iter().cloned());
    }

    /// A length such as `12.5pt`, `3px` or `0`, in page pixels.
    pub fn len(&self, prop: &str) -> Option<f32> {
        self.get(prop).and_then(length)
    }
}

/// `"12.5pt"` / `"3px"` / `"0"` -> number. (iBooks points and Colophon pixels are 1:1.)
pub fn length(v: &str) -> Option<f32> {
    let v = v.trim();
    let n = v.strip_suffix("pt").or_else(|| v.strip_suffix("px")).unwrap_or(v);
    n.trim().parse::<f32>().ok()
}

/// A positioned element on one landscape page.
#[derive(Debug, Clone, Default)]
pub struct Slot {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub z: i32,
    /// Body text wraps around this slot (`-ibooks-box-wrap-exterior-path` other than `none`).
    pub wrap: bool,
    pub columns: u8,
    /// Gap between columns in pixels.
    pub column_gap: f32,
}

/// One `@page ::nth-instance` block.
#[derive(Debug, Clone, Default)]
pub struct PageTemplate {
    pub width: f32,
    pub height: f32,
    pub slots: HashMap<String, Slot>,
    /// Slot ids in the order iBooks lists them (`body` is the flowing text frame).
    pub order: Vec<String>,
    pub body: Option<String>,
}

#[derive(Debug, Default)]
pub struct Sheet {
    pub classes: HashMap<String, Decls>,
    pub ids: HashMap<String, Decls>,
    pub pages: Vec<PageTemplate>,
}

impl Sheet {
    /// The merged declarations of a `class="s1 s2"` attribute (later classes win).
    pub fn classes_of(&self, class: &str) -> Decls {
        let mut d = Decls::default();
        for c in class.split_whitespace() {
            if let Some(x) = self.classes.get(c) {
                d.extend(x);
            }
        }
        d
    }

    pub fn id(&self, id: &str) -> Option<&Decls> {
        self.ids.get(id)
    }
}

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => rest = &rest[i + 2 + j + 2..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Splits `a:b; c:d` (no nested blocks) into declarations.
fn parse_decls(body: &str) -> Decls {
    let mut d = Decls::default();
    for part in body.split(';') {
        if let Some((k, v)) = part.split_once(':') {
            let (k, v) = (k.trim(), v.trim());
            if !k.is_empty() && !v.is_empty() {
                d.0.push((k.to_ascii_lowercase(), v.to_string()));
            }
        }
    }
    d
}

/// Reads blocks `selector { body }` from a sheet; `;`-terminated at-rules are skipped.
/// Bodies may contain nested blocks (the `@page` rules do).
fn blocks(src: &str) -> Vec<(String, String)> {
    let b = src.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    let mut sel_start = 0;
    while i < b.len() {
        match b[i] {
            b';' => {
                i += 1;
                sel_start = i;
            }
            b'}' => {
                i += 1;
                sel_start = i;
            }
            b'{' => {
                let selector = src[sel_start..i].trim().to_string();
                let mut depth = 1;
                let mut j = i + 1;
                while j < b.len() && depth > 0 {
                    match b[j] {
                        b'{' => depth += 1,
                        b'}' => depth -= 1,
                        _ => {}
                    }
                    j += 1;
                }
                let end = if depth == 0 { j - 1 } else { j };
                out.push((selector, src[i + 1..end].to_string()));
                i = j;
                sel_start = i;
            }
            _ => i += 1,
        }
    }
    out
}

/// `body` without its nested `selector { ... }` blocks (what is left are the declarations).
fn strip_blocks(body: &str) -> String {
    let mut out = String::new();
    let mut seg_start = 0;
    let mut depth = 0;
    for (i, ch) in body.char_indices() {
        match ch {
            '{' => {
                if depth == 0 {
                    let head = &body[seg_start..i];
                    // The selector is whatever follows the last `;`.
                    let keep = head.rfind(';').map_or(0, |k| k + 1);
                    out.push_str(&head[..keep]);
                }
                depth += 1;
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    seg_start = i + 1;
                }
            }
            _ => {}
        }
    }
    if depth == 0 {
        out.push_str(&body[seg_start..]);
    }
    out
}

fn page_template(body: &str) -> PageTemplate {
    let mut t = PageTemplate::default();
    for (sel, inner) in blocks(body) {
        let Some(id) = sel.strip_prefix("::slot(").and_then(|s| s.strip_suffix(')')) else { continue };
        let d = parse_decls(&inner);
        let mut s = Slot { columns: 1, ..Default::default() };
        s.left = d.len("left").unwrap_or(0.0);
        s.top = d.len("top").unwrap_or(0.0);
        s.width = d.len("width").unwrap_or(0.0);
        s.height = d.len("height").unwrap_or(0.0);
        s.z = d.get("z-index").and_then(|z| z.parse().ok()).unwrap_or(0);
        s.wrap = d.get("-ibooks-box-wrap-exterior-path").is_some_and(|w| !w.trim().starts_with("none"));
        s.columns = d.get("-ibooks-column-count").and_then(|c| c.parse::<u8>().ok()).unwrap_or(1).max(1);
        if let Some(g) = d.get("-ibooks-column-gap") {
            s.column_gap = match g.trim().strip_suffix('%') {
                Some(p) => p.trim().parse::<f32>().unwrap_or(0.0) / 100.0 * s.width,
                None => length(g).unwrap_or(0.0),
            };
        }
        t.slots.insert(id.to_string(), s);
    }
    let d = parse_decls(&strip_blocks(body));
    t.width = d.len("width").unwrap_or(1024.0);
    t.height = d.len("height").unwrap_or(748.0);
    if let Some(list) = d.get("-ibooks-positioned-slots") {
        for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(id) = item.strip_prefix("body(").and_then(|s| s.strip_suffix(')')) {
                t.body = Some(id.to_string());
                t.order.push(id.to_string());
            } else {
                t.order.push(item.to_string());
            }
        }
    }
    t
}

/// Parses a stylesheet. Only simple `.class` and `#id` selectors and `@page` blocks are kept.
pub fn parse(src: &str) -> Sheet {
    let src = strip_comments(src);
    let mut sheet = Sheet::default();
    for (sel, body) in blocks(&src) {
        if sel.starts_with("@page") {
            if sel.contains("::nth-instance") {
                sheet.pages.push(page_template(&body));
            }
            continue;
        }
        let decls = parse_decls(&body);
        for s in sel.split(',').map(str::trim) {
            if let Some(c) = s.strip_prefix('.') {
                if !c.contains(['.', ' ', ':', '#']) {
                    sheet.classes.entry(c.to_string()).or_default().extend(&decls);
                }
            } else if let Some(i) = s.strip_prefix('#') {
                if !i.contains(['.', ' ', ':']) {
                    sheet.ids.entry(i.to_string()).or_default().extend(&decls);
                }
            }
        }
    }
    sheet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_and_ids() {
        let s = parse(".s1{color: #444444; font-size: 125.00%;}\n.s2{color:#fff}\n#a-div{left:3pt;top:4.5pt}\np, ul{margin:0}");
        let d = s.classes_of("s1 s2");
        assert_eq!(d.get("color"), Some("#fff"));
        assert_eq!(d.get("font-size"), Some("125.00%"));
        assert_eq!(s.id("a-div").unwrap().len("top"), Some(4.5));
    }

    #[test]
    fn page_templates_and_slots() {
        let css = "@namespace ibooks \"http://www.apple.com/2011/iBooks\";\n#t{-ibooks-line-hints: t p url(x) 0 1;}\n@page ::nth-instance\n{\n\theight: 748.0pt;\n\twidth: 1024.0pt;\n\t::slot(image-1)\n\t{\n\t\t-ibooks-box-wrap-exterior-path: directional contour both 12.0pt 0.5 false;\n\t\theight: 100.000pt;\n\t\tleft: 10.000pt;\n\t\ttop: 20.000pt;\n\t\twidth: 200.000pt;\n\t\tz-index: 1;\n\t}\n\t::slot(t1)\n\t{\n\t\t-ibooks-column-count: 2;\n\t\t-ibooks-column-gap:  5.00%;\n\t\theight: 500.000pt;\n\t\tleft: 50.000pt;\n\t\ttop: 55.000pt;\n\t\twidth: 900.000pt;\n\t\tz-index: 2;\n\t}\n\t-ibooks-positioned-slots: image-1, body(t1);\n}\n@page ::nth-instance { height: 748pt; width: 1024pt; -ibooks-positioned-slots: a; }";
        let s = parse(css);
        assert_eq!(s.pages.len(), 2);
        let p = &s.pages[0];
        assert_eq!((p.width, p.height), (1024.0, 748.0));
        assert_eq!(p.order, vec!["image-1", "t1"]);
        assert_eq!(p.body.as_deref(), Some("t1"));
        let img = &p.slots["image-1"];
        assert!(img.wrap);
        assert_eq!((img.left, img.top, img.width, img.height, img.z), (10.0, 20.0, 200.0, 100.0, 1));
        let body = &p.slots["t1"];
        assert_eq!(body.columns, 2);
        assert!((body.column_gap - 45.0).abs() < 0.01);
        assert!(!body.wrap);
    }
}
