//! Document-level structure that hayro does not interpret for us: metadata, the outline
//! (bookmarks), named destinations and link annotations.
//!
//! `hayro-syntax` only gives the generic object model (dictionaries, arrays, names, strings), which is
//! all this needs: the structures below are small and fully specified in ISO 32000-1 (12.3 and 12.5).

use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, String as PdfString};
use hayro::hayro_syntax::page::Page;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

/// Decodes a PDF "text string": UTF-16BE or UTF-8 with a byte order mark, otherwise PDFDocEncoding.
pub(crate) fn text_string(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    b.iter().map(|&c| pdf_doc_char(c)).collect()
}

/// PDFDocEncoding differs from Latin-1 only in 0x18-0x1F, 0x80-0x9E and 0xA0.
fn pdf_doc_char(c: u8) -> char {
    match c {
        0x18 => '\u{2d8}',
        0x19 => '\u{2c7}',
        0x1a => '\u{2c6}',
        0x1b => '\u{2d9}',
        0x1c => '\u{2dd}',
        0x1d => '\u{2db}',
        0x1e => '\u{2da}',
        0x1f => '\u{2dc}',
        0x80 => '\u{2022}',
        0x81 => '\u{2020}',
        0x82 => '\u{2021}',
        0x83 => '\u{2026}',
        0x84 => '\u{2014}',
        0x85 => '\u{2013}',
        0x86 => '\u{192}',
        0x87 => '\u{2044}',
        0x88 => '\u{2039}',
        0x89 => '\u{203a}',
        0x8a => '\u{2212}',
        0x8b => '\u{2030}',
        0x8c => '\u{201e}',
        0x8d => '\u{201c}',
        0x8e => '\u{201d}',
        0x8f => '\u{2018}',
        0x90 => '\u{2019}',
        0x91 => '\u{201a}',
        0x92 => '\u{2122}',
        0x93 => '\u{fb01}',
        0x94 => '\u{fb02}',
        0x95 => '\u{141}',
        0x96 => '\u{152}',
        0x97 => '\u{160}',
        0x98 => '\u{178}',
        0x99 => '\u{17d}',
        0x9a => '\u{131}',
        0x9b => '\u{142}',
        0x9c => '\u{153}',
        0x9d => '\u{161}',
        0x9e => '\u{17e}',
        0xa0 => '\u{20ac}',
        _ => c as char,
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DocInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bookmark {
    pub depth: usize,
    pub title: String,
    pub page: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    Page(usize),
    Url(String),
    NextPage,
    PrevPage,
    FirstPage,
    LastPage,
}

/// A link annotation: its rectangle in the page's default user space, and where it goes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PdfLink {
    pub rect: [f64; 4],
    pub target: LinkTarget,
}

#[derive(Debug, Default)]
pub(crate) struct PageAnnots {
    pub links: Vec<PdfLink>,
    /// Kinds of annotation or action that were not converted, one entry per occurrence.
    pub skipped: Vec<String>,
}

pub(crate) struct Catalog<'a> {
    root: Dict<'a>,
    /// Page object id -> page index.
    page_ids: HashMap<ObjectIdentifier, usize>,
    pages: usize,
    names: OnceCell<HashMap<Vec<u8>, Option<usize>>>,
}

impl<'a> Catalog<'a> {
    pub fn new(pdf: &'a Pdf) -> Self {
        let xref = pdf.xref();
        let root = xref.get::<Dict<'a>>(xref.root_id()).unwrap_or_default();
        let pages = pdf.pages();
        let page_ids = pages.iter().enumerate().filter_map(|(i, p)| p.raw().obj_id().map(|id| (id, i))).collect();
        Catalog { root, page_ids, pages: pages.len(), names: OnceCell::new() }
    }

    pub fn info(&self, pdf: &Pdf) -> DocInfo {
        let md = pdf.metadata();
        let clean = |b: &Option<Vec<u8>>| b.as_deref().map(text_string).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        DocInfo {
            title: clean(&md.title),
            author: clean(&md.author),
            subject: clean(&md.subject),
            language: self.root.get::<PdfString<'_>>(b"Lang").map(|s| text_string(s.as_bytes())).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        }
    }

    // ---- destinations ----

    fn array_dest(&self, a: &Array<'a>) -> Option<usize> {
        match a.raw_iter().next()? {
            MaybeRef::Ref(r) => self.page_ids.get(&r.into()).copied(),
            // Remote destinations use a page number; some writers use it locally as well.
            MaybeRef::NotRef(Object::Number(n)) => usize::try_from(n.as_i64()).ok().filter(|&i| i < self.pages),
            MaybeRef::NotRef(_) => None,
        }
    }

    /// Resolves a destination (array, name, string or a dictionary with `/D`) to a page index.
    fn dest(&self, obj: Object<'a>, depth: u8) -> Option<usize> {
        if depth > 8 {
            return None;
        }
        match obj {
            Object::Array(a) => self.array_dest(&a),
            Object::Name(n) => self.named(&n, depth),
            Object::String(s) => self.named(s.as_bytes(), depth),
            Object::Dict(d) => self.dest(d.get::<Object<'a>>(b"D")?, depth + 1),
            _ => None,
        }
    }

    fn named(&self, key: &[u8], depth: u8) -> Option<usize> {
        // PDF 1.1: a /Dests dictionary keyed by name.
        if let Some(d) = self.root.get::<Dict<'a>>(b"Dests")
            && let Some(o) = d.get::<Object<'a>>(key)
        {
            return self.dest(o, depth + 1);
        }
        self.names.get_or_init(|| self.name_tree()).get(key).copied().flatten()
    }

    /// Reads the whole `/Names /Dests` name tree once.
    fn name_tree(&self) -> HashMap<Vec<u8>, Option<usize>> {
        let mut out = HashMap::new();
        let Some(root) = self.root.get::<Dict<'a>>(b"Names").and_then(|n| n.get::<Dict<'a>>(b"Dests")) else { return out };
        let mut stack = vec![(root, 0u8)];
        let mut seen = HashSet::new();
        while let Some((node, depth)) = stack.pop() {
            if depth > 24 || out.len() > 200_000 {
                break;
            }
            if let Some(id) = node.obj_id()
                && !seen.insert(id)
            {
                continue;
            }
            if let Some(names) = node.get::<Array<'a>>(b"Names") {
                let mut it = names.iter::<Object<'a>>();
                while let (Some(k), Some(v)) = (it.next(), it.next()) {
                    if let Object::String(s) = k {
                        out.insert(s.as_bytes().to_vec(), self.dest(v, 1));
                    }
                }
            }
            if let Some(kids) = node.get::<Array<'a>>(b"Kids") {
                for kid in kids.iter::<Dict<'a>>() {
                    stack.push((kid, depth + 1));
                }
            }
        }
        out
    }

    fn action_dest(&self, action: &Dict<'a>) -> Option<usize> {
        self.dest(action.get::<Object<'a>>(b"D")?, 0)
    }

    // ---- outline ----

    /// The document outline, flattened in reading order.
    pub fn bookmarks(&self) -> Vec<Bookmark> {
        let mut out = vec![];
        let Some(outlines) = self.root.get::<Dict<'a>>(b"Outlines") else { return out };
        let mut seen = HashSet::new();
        self.walk_outline(outlines.get::<Dict<'a>>(b"First"), 0, &mut out, &mut seen);
        out
    }

    fn walk_outline(&self, first: Option<Dict<'a>>, depth: usize, out: &mut Vec<Bookmark>, seen: &mut HashSet<ObjectIdentifier>) {
        let mut cur = first;
        while let Some(item) = cur {
            if depth > 32 || out.len() >= 100_000 {
                return;
            }
            if let Some(id) = item.obj_id()
                && !seen.insert(id)
            {
                return;
            }
            let title = item.get::<PdfString<'a>>(b"Title").map(|s| text_string(s.as_bytes())).unwrap_or_default().trim().to_string();
            let page = match item.get::<Object<'a>>(b"Dest") {
                Some(d) => self.dest(d, 0),
                None => item.get::<Dict<'a>>(b"A").and_then(|a| self.action_dest(&a)),
            };
            out.push(Bookmark { depth, title, page });
            self.walk_outline(item.get::<Dict<'a>>(b"First"), depth + 1, out, seen);
            cur = item.get::<Dict<'a>>(b"Next");
        }
    }

    // ---- annotations ----

    pub fn page_annots(&self, page: &Page<'a>) -> PageAnnots {
        let mut out = PageAnnots::default();
        let Some(annots) = page.raw().get::<Array<'a>>(b"Annots") else { return out };
        for annot in annots.iter::<Dict<'a>>() {
            let flags = annot.get::<u32>(b"F").unwrap_or(0);
            // Hidden (2) or no-view (32).
            if flags & (2 | 32) != 0 {
                continue;
            }
            let subtype = annot.get::<Name<'a>>(b"Subtype").map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default();
            match subtype.as_str() {
                "Link" => {
                    let Some(r) = annot.get::<hayro::hayro_syntax::object::Rect>(b"Rect") else { continue };
                    match self.link_target(&annot) {
                        Ok(target) => out.links.push(PdfLink { rect: [r.x0.min(r.x1), r.y0.min(r.y1), r.x0.max(r.x1), r.y0.max(r.y1)], target }),
                        Err(why) => out.skipped.push(why),
                    }
                }
                // Not something to show or tap.
                "Popup" | "" => {}
                other => out.skipped.push(format!("{other} annotation")),
            }
        }
        out
    }

    fn link_target(&self, annot: &Dict<'a>) -> Result<LinkTarget, String> {
        if let Some(action) = annot.get::<Dict<'a>>(b"A") {
            let kind = action.get::<Name<'a>>(b"S").map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default();
            return match kind.as_str() {
                "URI" => {
                    let uri = action.get::<PdfString<'a>>(b"URI").map(|s| text_string(s.as_bytes())).unwrap_or_default();
                    let uri = uri.trim();
                    let lower = uri.to_ascii_lowercase();
                    if uri.is_empty() || lower.starts_with("javascript:") {
                        Err("link without a usable address".into())
                    } else {
                        Ok(LinkTarget::Url(uri.to_string()))
                    }
                }
                "GoTo" => self.action_dest(&action).map(LinkTarget::Page).ok_or_else(|| "link to a destination that does not exist".to_string()),
                "Named" => match action.get::<Name<'a>>(b"N").as_deref() {
                    Some(b"NextPage") => Ok(LinkTarget::NextPage),
                    Some(b"PrevPage") => Ok(LinkTarget::PrevPage),
                    Some(b"FirstPage") => Ok(LinkTarget::FirstPage),
                    Some(b"LastPage") => Ok(LinkTarget::LastPage),
                    _ => Err("named action link".into()),
                },
                "GoToR" => Err("link to another PDF file".into()),
                "Launch" => Err("link that launches a file".into()),
                "JavaScript" => Err("JavaScript link".into()),
                other => Err(format!("{other} link action")),
            };
        }
        match annot.get::<Object<'a>>(b"Dest") {
            Some(d) => self.dest(d, 0).map(LinkTarget::Page).ok_or_else(|| "link to a destination that does not exist".to_string()),
            None => Err("link without an action".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_strings_decode_utf16_utf8_and_pdfdoc() {
        assert_eq!(text_string(&[0xFE, 0xFF, 0x00, 0x48, 0x00, 0x69, 0x20, 0xAC]), "Hi€");
        assert_eq!(text_string(&[0xFF, 0xFE, 0x48, 0x00]), "H");
        assert_eq!(text_string(&[0xEF, 0xBB, 0xBF, 0xC3, 0xA9]), "é");
        // PDFDocEncoding: 0x80 is a bullet, 0xE9 is Latin-1 e-acute, 0xA0 is the euro sign.
        assert_eq!(text_string(&[0x80, b' ', 0xE9, 0xA0]), "• é€");
        assert_eq!(text_string(b"plain"), "plain");
    }
}
