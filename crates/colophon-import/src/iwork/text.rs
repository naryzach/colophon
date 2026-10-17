//! Text storages (`TSWP.StorageArchive`) -> an HTML fragment.
//!
//! A storage is one string plus attribute tables keyed by character index (UTF-16 units): paragraph
//! style, list style, character style and smart fields (hyperlinks) each change at the listed
//! index and hold until the next entry. Paragraphs are separated by `\n`, soft line breaks are U+2028.

use super::archive::Doc;
use super::proto::Msg;
use super::style::{CharProps, Styles};
use super::ty;
use colophon_core::geom::{Color, fmt_num};
use colophon_core::xhtml::{escape_attr, escape_text};
use std::collections::HashMap;

/// The result of converting one storage.
#[derive(Debug, Clone, Default)]
pub struct TextOut {
    pub html: String,
    pub plain: String,
    /// Properties of the first run, applied to the whole text box.
    pub base_font: Option<String>,
    pub base_size: Option<f32>,
    pub base_color: Option<Color>,
    pub line_height: Option<f32>,
    /// Alignment of the first paragraph (0 left, 1 right, 2 centre, 3 justified, 4 natural).
    pub align: Option<u8>,
}

/// Splits a PostScript font name ("HelveticaNeue-BoldItalic") into a CSS family and style flags.
pub fn font_family(ps: &str) -> (String, bool, bool) {
    let (name, style) = ps.split_once('-').unwrap_or((ps, ""));
    let lower = style.to_ascii_lowercase();
    let bold = lower.contains("bold") || lower.contains("black") || lower.contains("heavy") || lower.contains("semibold");
    let italic = lower.contains("italic") || lower.contains("oblique");
    let mut family = String::new();
    let mut prev: Option<char> = None;
    for c in name.chars() {
        if c == '_' {
            family.push(' ');
        } else {
            if c.is_uppercase() && prev.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit()) {
                family.push(' ');
            }
            family.push(c);
        }
        prev = Some(c);
    }
    let family = match family.as_str() {
        "Times" | "Times New Roman PS MT" | "Times New Roman PSMT" => "Times New Roman".to_string(),
        "Arial MT" => "Arial".to_string(),
        "Helvetica Neue" | "Helvetica" | "Arial" => family,
        _ => family,
    };
    (family, bold, italic)
}

/// A CSS font stack for a family: the family itself, then common stand-ins, then a generic family
/// (the fonts of a Keynote deck are often not installed on the reader's device).
pub fn css_stack(family: &str) -> String {
    let lower = family.to_ascii_lowercase();
    let fallback = if ["times", "georgia", "palatino", "garamond", "serif", "bookman", "cambria", "didot", "baskerville"].iter().any(|k| lower.contains(k)) && !lower.contains("sans") {
        "'Times New Roman',serif"
    } else if ["courier", "mono", "menlo", "consolas"].iter().any(|k| lower.contains(k)) {
        "'Courier New',monospace"
    } else {
        "'Helvetica Neue',Helvetica,Arial,sans-serif"
    };
    format!("'{}',{fallback}", family.replace('\'', ""))
}

/// Entries of an attribute table: `(index, object id)`; the object is `None` for "reset".
fn object_table(m: &Msg, field: u32) -> Vec<(usize, Option<u64>)> {
    let Some(t) = m.msg(field) else { return vec![] };
    let mut v: Vec<(usize, Option<u64>)> = t.msgs(1).iter().map(|e| (e.u64(1).unwrap_or(0) as usize, e.reference(2))).collect();
    v.sort_by_key(|e| e.0);
    v
}

fn at(table: &[(usize, Option<u64>)], idx: usize) -> Option<u64> {
    table.iter().rev().find(|(i, _)| *i <= idx).and_then(|(_, o)| *o)
}

fn level_table(m: &Msg, field: u32) -> Vec<(usize, u32)> {
    let Some(t) = m.msg(field) else { return vec![] };
    let mut v: Vec<(usize, u32)> = t.msgs(1).iter().map(|e| (e.u64(1).unwrap_or(0) as usize, e.u32(2).unwrap_or(0))).collect();
    v.sort_by_key(|e| e.0);
    v
}

struct Run {
    text: String,
    props: CharProps,
    link: Option<String>,
}

/// Converts a storage; `None` when it holds no text.
pub fn storage_html(doc: &Doc, styles: &Styles, id: u64, report_links: &mut Vec<String>) -> Option<TextOut> {
    let obj = doc.of(id, &[ty::TSWP_STORAGE, ty::TSWP_STORAGE_B])?;
    let m = obj.msg()?;
    let full: String = m.strs(3).concat();
    let text: Vec<u16> = full.encode_utf16().collect();
    if text.iter().all(|u| matches!(*u, 0x0a | 0x20 | 0xFFFC | 0x2028 | 0x2029 | 0x09)) {
        return None;
    }
    let para_tab = object_table(&m, 5);
    let char_tab = object_table(&m, 8);
    let field_tab = object_table(&m, 11);
    let level_tab = level_table(&m, 6);

    let mut starts: Vec<usize> = vec![0];
    for (i, u) in text.iter().enumerate() {
        if (*u == 0x0a || *u == 0x2029) && i + 1 <= text.len() {
            starts.push(i + 1);
        }
    }
    // A trailing newline does not start another paragraph.
    if starts.len() > 1 && *starts.last().unwrap() >= text.len() {
        starts.pop();
    }

    let mut link_cache: HashMap<u64, Option<String>> = HashMap::new();
    let mut out = TextOut::default();
    let mut body = String::new();
    let mut open_list: Option<&'static str> = None;
    let mut first_run = true;

    for (pi, &start) in starts.iter().enumerate() {
        let end = starts.get(pi + 1).map_or(text.len(), |e| e - 1).max(start);
        let end = end.min(text.len());
        let para_chain = at(&para_tab, start).map(|s| styles.chain(s)).unwrap_or_default();
        let pprops = styles.para_props(&para_chain);
        let para_char = styles.char_props(&para_chain);

        // Run boundaries inside the paragraph.
        let mut cuts: Vec<usize> = vec![start, end];
        for (i, _) in char_tab.iter().chain(field_tab.iter()) {
            if *i > start && *i < end {
                cuts.push(*i);
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        let mut runs: Vec<Run> = vec![];
        for w in cuts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a == b {
                continue;
            }
            let seg = String::from_utf16_lossy(&text[a..b]);
            let char_chain = at(&char_tab, a).map(|s| styles.chain(s)).unwrap_or_default();
            let props = styles.char_props(&char_chain).over(&para_char);
            let link = at(&field_tab, a).and_then(|fid| {
                link_cache
                    .entry(fid)
                    .or_insert_with(|| doc.of(fid, &[ty::TSWP_HYPERLINK_FIELD]).and_then(|o| o.msg()).and_then(|f| f.str(2).map(String::from)))
                    .clone()
            });
            runs.push(Run { text: seg, props, link });
        }

        let (label, level) = match pprops.list_style {
            Some(ls) => {
                let level = at_level(&level_tab, start) as usize;
                let (kind, _) = styles.list_label(ls, level);
                (kind, level)
            }
            None => (0, 0),
        };
        let list_tag = match label {
            2 => Some("ul"),
            3 => Some("ol"),
            _ => None,
        };
        if open_list != list_tag {
            if let Some(t) = open_list {
                body.push_str(&format!("</{t}>"));
            }
            if let Some(t) = list_tag {
                body.push_str(&format!("<{t} style=\"margin:0;padding-left:{}px\">", fmt_num(pprops.left_indent.unwrap_or(24.0).max(20.0))));
            }
            open_list = list_tag;
        }

        if first_run {
            if let Some(r) = runs.iter().find(|r| !r.text.trim().is_empty()).or(runs.first()) {
                out.base_font = r.props.font.as_deref().map(|f| font_family(f).0);
                out.base_size = r.props.size;
                out.base_color = r.props.color;
            }
            out.line_height = pprops.line_height;
            out.align = pprops.align;
            first_run = false;
        }

        let mut inner = String::new();
        for r in &runs {
            inner.push_str(&run_html(r, &out, report_links));
        }
        if inner.is_empty() {
            inner.push_str("<br/>");
        }
        out.plain.push_str(&String::from_utf16_lossy(&text[start..end]).replace(['\u{2028}', '\u{FFFC}'], " "));
        out.plain.push('\n');

        let mut pstyle = String::from("margin:0;");
        if let Some(a) = pprops.align {
            let v = match a {
                1 => Some("right"),
                2 => Some("center"),
                3 => Some("justify"),
                0 => Some("left"),
                _ => None,
            };
            if let Some(v) = v {
                pstyle.push_str(&format!("text-align:{v};"));
            }
        }
        // Keynote ignores the space before a text box's first paragraph and after its last.
        if let Some(v) = pprops.space_before.filter(|v| *v > 0.0 && pi > 0) {
            pstyle.push_str(&format!("margin-top:{}px;", fmt_num(v)));
        }
        if let Some(v) = pprops.space_after.filter(|v| *v > 0.0 && pi + 1 < starts.len()) {
            pstyle.push_str(&format!("margin-bottom:{}px;", fmt_num(v)));
        }
        if list_tag.is_none() {
            if let Some(v) = pprops.left_indent.filter(|v| *v > 0.0) {
                pstyle.push_str(&format!("padding-left:{}px;", fmt_num(v)));
            }
            if let Some(v) = pprops.first_indent.filter(|v| *v != 0.0 && pprops.left_indent.is_none_or(|l| l != *v)) {
                pstyle.push_str(&format!("text-indent:{}px;", fmt_num(v - pprops.left_indent.unwrap_or(0.0))));
            }
        }
        if let Some(v) = pprops.line_height.filter(|v| (*v - 1.0).abs() > 0.01 && Some(*v) != out.line_height) {
            pstyle.push_str(&format!("line-height:{};", fmt_num(v)));
        }
        let _ = level;
        if list_tag.is_some() {
            body.push_str(&format!("<li style=\"{}\">{inner}</li>", escape_attr(&pstyle)));
        } else {
            body.push_str(&format!("<p style=\"{}\">{inner}</p>", escape_attr(&pstyle)));
        }
    }
    if let Some(t) = open_list {
        body.push_str(&format!("</{t}>"));
    }
    out.plain = out.plain.trim_end().to_string();
    out.html = body;
    Some(out)
}

fn at_level(table: &[(usize, u32)], idx: usize) -> u32 {
    table.iter().rev().find(|(i, _)| *i <= idx).map_or(0, |(_, l)| *l)
}

fn run_html(r: &Run, base: &TextOut, links: &mut Vec<String>) -> String {
    // Drop attachments and control characters; soft breaks become <br/>.
    let mut text = String::new();
    for ch in r.text.chars() {
        match ch {
            '\u{2028}' | '\u{000b}' => text.push('\n'),
            '\u{FFFC}' | '\u{000c}' => {}
            c if c.is_control() && c != '\t' => {}
            c => text.push(c),
        }
    }
    if text.is_empty() {
        return String::new();
    }
    let escaped = escape_text(&text).replace('\n', "<br/>");
    let p = &r.props;
    let mut css = String::new();
    if let Some(f) = &p.font {
        let (family, _, _) = font_family(f);
        if Some(&family) != base.base_font.as_ref() {
            css.push_str(&format!("font-family:{};", css_stack(&family)));
        }
    }
    if let Some(s) = p.size.filter(|s| Some(*s) != base.base_size) {
        css.push_str(&format!("font-size:{}px;", fmt_num(s)));
    }
    if let Some(c) = p.color.filter(|c| Some(*c) != base.base_color) {
        css.push_str(&format!("color:{};", c.css()));
    }
    let (_, font_bold, font_italic) = p.font.as_deref().map(font_family).unwrap_or_default();
    if p.bold.unwrap_or(font_bold) {
        css.push_str("font-weight:700;");
    }
    if p.italic.unwrap_or(font_italic) {
        css.push_str("font-style:italic;");
    }
    let mut deco = vec![];
    if p.underline == Some(true) {
        deco.push("underline");
    }
    if p.strike == Some(true) {
        deco.push("line-through");
    }
    if !deco.is_empty() {
        css.push_str(&format!("text-decoration:{};", deco.join(" ")));
    }
    match p.script {
        Some(1) => css.push_str("vertical-align:super;font-size:75%;"),
        Some(2) => css.push_str("vertical-align:sub;font-size:75%;"),
        _ => {}
    }
    if let Some(b) = p.background {
        css.push_str(&format!("background-color:{};", b.css()));
    }
    match p.caps {
        Some(1) => css.push_str("text-transform:uppercase;"),
        Some(2) => css.push_str("font-variant:small-caps;"),
        Some(3) => css.push_str("text-transform:capitalize;"),
        _ => {}
    }
    let mut html = if css.is_empty() { escaped } else { format!("<span style=\"{}\">{escaped}</span>", escape_attr(&css)) };
    if let Some(url) = &r.link {
        if !links.contains(url) {
            links.push(url.clone());
        }
        html = format!("<a href=\"{}\">{html}</a>", escape_attr(url));
    }
    html
}

#[cfg(test)]
mod tests {
    use super::super::archive::tests::stream;
    use super::super::proto::tests::*;
    use super::*;

    #[test]
    fn postscript_names_become_css_families() {
        assert_eq!(font_family("HelveticaNeue-Bold"), ("Helvetica Neue".into(), true, false));
        assert_eq!(font_family("TrebuchetMS"), ("Trebuchet MS".into(), false, false));
        assert_eq!(font_family("MyriadPro-It"), ("Myriad Pro".into(), false, false));
        assert_eq!(font_family("Georgia-BoldItalic"), ("Georgia".into(), true, true));
        assert_eq!(font_family("Times-Roman").0, "Times New Roman");
    }

    #[test]
    fn stacks_get_a_generic_family() {
        assert_eq!(css_stack("Times New Roman"), "'Times New Roman','Times New Roman',serif");
        assert_eq!(css_stack("Myriad Pro"), "'Myriad Pro','Helvetica Neue',Helvetica,Arial,sans-serif");
        assert_eq!(css_stack("Courier New"), "'Courier New','Courier New',monospace");
    }

    fn table(entries: &[(u32, Option<u64>)]) -> Vec<u8> {
        let mut t = vec![];
        for (idx, obj) in entries {
            let mut e = field_varint(1, u64::from(*idx));
            if let Some(o) = obj {
                e.extend(reference(2, *o));
            }
            t.extend(field_bytes(1, &e));
        }
        t
    }

    /// A character style with the given font size (field 11 = char_properties, 3 = font_size).
    fn char_style(size: f32, bold: bool) -> Vec<u8> {
        let mut cp = field_f32(3, size);
        if bold {
            cp.extend(field_varint(1, 1));
        }
        let mut s = field_bytes(1, &[]);
        s.extend(field_bytes(11, &cp));
        s
    }

    #[test]
    fn paragraphs_runs_and_links_become_html() {
        let mut storage = field_bytes(3, "Hello bold\nSecond & third".as_bytes());
        storage.extend(field_bytes(8, &table(&[(0, None), (6, Some(11)), (10, None)])));
        storage.extend(field_bytes(11, &table(&[(0, None), (17, Some(12))])));
        let mut link = field_bytes(1, &[]);
        link.extend(field_bytes(2, b"https://example.org/x?a=1&b=2"));
        let doc = Doc::from_stream(&stream(&[(10, vec![(ty::TSWP_STORAGE, storage)]), (11, vec![(ty::TSWP_CHARACTER_STYLE, char_style(30.0, true))]), (12, vec![(ty::TSWP_HYPERLINK_FIELD, link)])]));
        let styles = Styles::new(&doc);
        let mut links = vec![];
        let out = storage_html(&doc, &styles, 10, &mut links).unwrap();
        assert_eq!(out.plain, "Hello bold\nSecond & third");
        assert!(out.html.contains("<p style=\"margin:0;\">Hello <span style=\"font-size:30px;font-weight:700;\">bold</span></p>"), "{}", out.html);
        // The second paragraph starts at index 11; the link starts at 17, after "Second".
        assert!(out.html.contains("<p style=\"margin:0;\">Second<a href=\"https://example.org/x?a=1&amp;b=2\"> &amp; third</a></p>"), "{}", out.html);
        assert_eq!(links, vec!["https://example.org/x?a=1&b=2".to_string()]);
    }

    #[test]
    fn empty_and_whitespace_only_storages_are_skipped() {
        let doc = Doc::from_stream(&stream(&[(10, vec![(ty::TSWP_STORAGE, field_bytes(3, b" \n"))]), (11, vec![(ty::TSWP_STORAGE, vec![])])]));
        let styles = Styles::new(&doc);
        let mut l = vec![];
        assert!(storage_html(&doc, &styles, 10, &mut l).is_none());
        assert!(storage_html(&doc, &styles, 11, &mut l).is_none());
        assert!(storage_html(&doc, &styles, 99, &mut l).is_none());
    }

    #[test]
    fn soft_breaks_and_attachments() {
        let doc = Doc::from_stream(&stream(&[(10, vec![(ty::TSWP_STORAGE, field_bytes(3, "a\u{2028}b\u{FFFC}c".as_bytes()))])]));
        let styles = Styles::new(&doc);
        let mut l = vec![];
        let out = storage_html(&doc, &styles, 10, &mut l).unwrap();
        assert!(out.html.contains("a<br/>bc"), "{}", out.html);
    }
}
