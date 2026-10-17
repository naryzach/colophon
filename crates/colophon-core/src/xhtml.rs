//! HTML → well-formed XHTML.
//!
//! Rich text in a book (text boxes, quiz answers, captions, HTML embeds) is stored as
//! an HTML fragment. EPUB pages are parsed as XML, so a single stray `&nbsp;`, `<br>` or
//! bare `&` breaks the whole page. Everything that reaches the exporter goes through
//! [`normalize_fragment`], which parses the HTML the way a browser would and re-serialises
//! it as XML, so malformed output is impossible by construction.

use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, QualName, local_name, ns, parse_fragment};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

const HTML_NS: &str = "http://www.w3.org/1999/xhtml";

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr",
];

/// Parses an HTML fragment and serialises it as well-formed XHTML (no wrapper element).
pub fn normalize_fragment(html: &str) -> String {
    normalize_fragment_with(html, &mut |_, _| None)
}

/// Like [`normalize_fragment`], but `rewrite(attr_name, value)` may replace any attribute value
/// (used to point `assets/...` references at the right place and to collect the assets in use).
pub fn normalize_fragment_with(html: &str, rewrite: &mut dyn FnMut(&str, &str) -> Option<String>) -> String {
    let ctx = QualName::new(None, ns!(html), local_name!("div"));
    let dom = parse_fragment(RcDom::default(), ParseOpts::default(), ctx, vec![], false).one(html);
    let mut out = String::with_capacity(html.len() + 16);
    // The fragment parser wraps results in a synthetic <html> element.
    let root = dom.document.children.borrow().first().cloned();
    if let Some(root) = root {
        for child in root.children.borrow().iter() {
            write_node(child, HTML_NS, rewrite, &mut out);
        }
    }
    out
}

/// Escapes text for use inside an XML text node.
pub fn escape_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    push_text(&mut o, s);
    o
}

/// Escapes text for use inside a double-quoted XML attribute.
pub fn escape_attr(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    push_attr(&mut o, s);
    o
}

fn push_text(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if is_xml_char(c) => out.push(c),
            _ => {}
        }
    }
}

fn push_attr(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            c if is_xml_char(c) => out.push(c),
            _ => {}
        }
    }
}

/// Characters allowed by the XML 1.0 `Char` production.
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn write_node(node: &Handle, parent_ns: &str, rewrite: &mut dyn FnMut(&str, &str) -> Option<String>, out: &mut String) {
    match &node.data {
        NodeData::Text { contents } => push_text(out, &contents.borrow()),
        NodeData::Element { name, attrs, .. } => {
            let tag = name.local.as_ref();
            let el_ns: &str = name.ns.as_ref();
            out.push('<');
            if let Some(p) = &name.prefix {
                out.push_str(p);
                out.push(':');
            }
            out.push_str(tag);
            if el_ns != parent_ns && !el_ns.is_empty() {
                out.push_str(" xmlns=\"");
                push_attr(out, el_ns);
                out.push('"');
            }
            for a in attrs.borrow().iter() {
                out.push(' ');
                if let Some(p) = &a.name.prefix {
                    out.push_str(p);
                    out.push(':');
                }
                out.push_str(a.name.local.as_ref());
                out.push_str("=\"");
                match rewrite(a.name.local.as_ref(), &a.value) {
                    Some(v) => push_attr(out, &v),
                    None => push_attr(out, &a.value),
                }
                out.push('"');
            }
            let is_html = el_ns == HTML_NS;
            let children = node.children.borrow();
            if is_html && VOID.contains(&tag) {
                out.push_str("/>");
                return;
            }
            if children.is_empty() {
                // `<script/>` and `<div/>` are not equivalent in HTML parsers; keep them open.
                if is_html && matches!(tag, "script" | "style" | "div" | "span" | "p" | "a" | "textarea" | "iframe") {
                    out.push_str("></");
                    out.push_str(tag);
                    out.push('>');
                } else {
                    out.push_str("/>");
                }
                return;
            }
            out.push('>');
            let raw = is_html && matches!(tag, "script" | "style");
            for c in children.iter() {
                if raw {
                    if let NodeData::Text { contents } = &c.data {
                        // Hide script/CSS text from the XML parser but keep it valid for HTML ones too.
                        out.push_str("/*<![CDATA[*/");
                        out.push_str(&contents.borrow().replace("]]>", "]]]]><![CDATA[>"));
                        out.push_str("/*]]>*/");
                        continue;
                    }
                }
                write_node(c, el_ns, rewrite, out);
            }
            out.push_str("</");
            if let Some(p) = &name.prefix {
                out.push_str(p);
                out.push(':');
            }
            out.push_str(tag);
            out.push('>');
        }
        // Comments, doctypes and processing instructions have no place in page content.
        _ => {}
    }
}

/// Plain-text version of an HTML fragment (for search, alt text suggestions, TOC labels).
pub fn plain_text(html: &str) -> String {
    let ctx = QualName::new(None, ns!(html), local_name!("div"));
    let dom = parse_fragment(RcDom::default(), ParseOpts::default(), ctx, vec![], false).one(html);
    let mut out = String::new();
    fn walk(n: &Handle, out: &mut String) {
        match &n.data {
            NodeData::Text { contents } => out.push_str(&contents.borrow()),
            NodeData::Element { name, .. } => {
                let block = matches!(name.local.as_ref(), "p" | "div" | "br" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
                for c in n.children.borrow().iter() {
                    walk(c, out);
                }
                if block && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            _ => {
                for c in n.children.borrow().iter() {
                    walk(c, out);
                }
            }
        }
    }
    walk(&dom.document, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixes_the_classic_epub_breakers() {
        // &nbsp; is undefined in XML, <br> is unclosed, & is bare: all three break an EPUB page.
        let out = normalize_fragment("<p>Brain&nbsp;stem<br>R&D <b>bold</b></p>");
        assert_eq!(out, "<p>Brain\u{a0}stem<br/>R&amp;D <b>bold</b></p>");
    }

    #[test]
    fn closes_unclosed_tags() {
        assert_eq!(normalize_fragment("<p>one<p>two"), "<p>one</p><p>two</p>");
        assert_eq!(normalize_fragment("<i>a<b>b</i>c"), "<i>a<b>b</b></i><b>c</b>");
    }

    #[test]
    fn void_and_empty_elements() {
        assert_eq!(normalize_fragment("<img src=a.png alt=x>"), "<img src=\"a.png\" alt=\"x\"/>");
        assert_eq!(normalize_fragment("<div></div>"), "<div></div>");
        assert_eq!(normalize_fragment("<script></script>"), "<script></script>");
    }

    #[test]
    fn script_content_is_protected() {
        let out = normalize_fragment("<script>if (a < b && c) {}</script>");
        assert!(out.contains("/*<![CDATA[*/if (a < b && c) {}/*]]>*/"), "{out}");
    }

    #[test]
    fn attributes_are_escaped() {
        let out = normalize_fragment("<a href='x?a=1&b=2' title='say \"hi\"'>t</a>");
        assert_eq!(out, "<a href=\"x?a=1&amp;b=2\" title=\"say &quot;hi&quot;\">t</a>");
    }

    #[test]
    fn svg_gets_its_namespace() {
        let out = normalize_fragment("<svg viewBox=\"0 0 1 1\"><circle r=\"1\"></circle></svg>");
        assert!(out.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""), "{out}");
    }

    #[test]
    fn rewrites_attributes() {
        let out = normalize_fragment_with("<img src=\"assets/a.png\"><a href=\"x.html\">t</a>", &mut |name, v| {
            (name == "src").then(|| format!("../{v}"))
        });
        assert_eq!(out, "<img src=\"../assets/a.png\"/><a href=\"x.html\">t</a>");
    }

    #[test]
    fn strips_comments_and_control_chars() {
        assert_eq!(normalize_fragment("a<!-- x -->b\u{0}c"), "abc");
    }

    #[test]
    fn plain_text_collapses_blocks() {
        assert_eq!(plain_text("<h1>Title</h1><p>One <b>two</b></p>"), "Title One two");
    }
}
