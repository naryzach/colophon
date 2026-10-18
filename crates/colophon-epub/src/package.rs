//! Package documents: page XHTML, OPF, navigation, stylesheets.

use crate::render::{PageHtml, page_style, url_path};
use colophon_core::geom::fmt_num;
use colophon_core::xhtml::{escape_attr, escape_text};
use colophon_core::*;
use std::collections::BTreeSet;
use std::fmt::Write;

/// Widget and layout rules only: safe to scope inside the editor.
pub const WIDGET_CSS: &str = include_str!("../runtime/colophon.css");
/// What an exported page loads: document rules plus the widget rules.
pub const CSS: &str = concat!(include_str!("../runtime/document.css"), include_str!("../runtime/colophon.css"));
pub const JS: &str = include_str!("../runtime/colophon.js");

pub const CONTAINER_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="EPUB/package.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

/// Tells Apple Books to honour the layout, fonts and scripts of the book.
pub const APPLE_DISPLAY_OPTIONS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<display_options>
  <platform name="*">
    <option name="specified-fonts">true</option>
    <option name="fixed-layout">true</option>
    <option name="interactive">true</option>
  </platform>
</display_options>
"#;

pub fn page_title(page: &Page, index: usize) -> String {
    if let Some(c) = page.chapter.as_deref().filter(|c| !c.trim().is_empty()) {
        c.to_string()
    } else if !page.title.trim().is_empty() {
        page.title.clone()
    } else {
        format!("Page {}", index + 1)
    }
}

/// A complete page document (`EPUB/pages/<id>.xhtml`).
pub fn page_xhtml(book: &Book, page: &Page, index: usize, body: &PageHtml) -> String {
    let mut s = String::with_capacity(body.html.len() + 1024);
    let lang = escape_attr(&book.meta.language);
    let _ = write!(
        s,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{}</title>\n<meta name=\"viewport\" content=\"width={}, height={}\"/>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../css/colophon.css\"/>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../css/book.css\"/>\n</head>\n",
        escape_text(&page_title(page, index)),
        fmt_num(book.page_size.w),
        fmt_num(book.page_size.h),
    );
    let _ = write!(
        s,
        "<body style=\"width:{}px;height:{}px\">\n<div class=\"cl-page\" style=\"{}\">\n{}\n</div>\n",
        fmt_num(book.page_size.w),
        fmt_num(book.page_size.h),
        escape_attr(&page_style(book, page)),
        body.html
    );
    if body.collected.runtime || !book.js.is_empty() {
        s.push_str("<script type=\"text/javascript\" src=\"../js/colophon.js\"></script>\n");
    }
    if !book.js.is_empty() {
        s.push_str("<script type=\"text/javascript\" src=\"../js/book.js\"></script>\n");
    }
    s.push_str("</body>\n</html>\n");
    s
}

/// `book.css`: embedded fonts followed by the author's CSS. `assets/...` URLs are rewritten
/// to point at the package; the assets they name are added to `used`.
pub fn book_css(book: &Book, used: &mut BTreeSet<String>) -> String {
    let mut s = font_faces(book, "../assets/", used);
    s.push_str(&rewrite_css_assets(&book.css, "../assets/", used));
    s
}

/// `@font-face` rules for the book's embedded fonts, with URLs under `prefix`.
pub fn font_faces(book: &Book, prefix: &str, used: &mut BTreeSet<String>) -> String {
    let mut s = String::new();
    for f in &book.fonts {
        used.insert(f.src.clone());
        let _ = writeln!(
            s,
            "@font-face{{font-family:'{}';font-weight:{};font-style:{};src:url({prefix}{});}}",
            f.family.replace('\'', ""),
            f.weight,
            if f.italic { "italic" } else { "normal" },
            url_path(&f.src)
        );
    }
    s
}

/// Rewrites `url(assets/x)` in CSS and records each asset path.
pub fn rewrite_css_assets(css: &str, prefix: &str, used: &mut BTreeSet<String>) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("url(") {
        out.push_str(&rest[..i + 4]);
        rest = &rest[i + 4..];
        let (quote, body) = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => {
                out.push(q);
                (Some(q), &rest[1..])
            }
            _ => (None, rest),
        };
        let end = body.find(|c: char| c == ')' || Some(c) == quote).unwrap_or(body.len());
        let target = &body[..end];
        if let Some(rel) = target.strip_prefix("assets/") {
            used.insert(rel.to_string());
            out.push_str(prefix);
            out.push_str(rel);
        } else {
            out.push_str(target);
        }
        rest = &body[end..];
    }
    out.push_str(rest);
    out
}

pub struct ManifestAsset {
    pub path: String,
    pub id: String,
}

pub fn package_opf(book: &Book, assets: &[ManifestAsset], scripted: &BTreeSet<String>, modified: &str, uses_runtime: bool) -> String {
    let m = &book.meta;
    let mut s = String::new();
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        s,
        "<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"bookid\" xml:lang=\"{}\" prefix=\"rendition: http://www.idpf.org/vocab/rendition/#\">",
        escape_attr(&m.language)
    );
    s.push_str("<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n");
    let _ = writeln!(s, "<dc:identifier id=\"bookid\">urn:uuid:{}</dc:identifier>", escape_text(&m.identifier));
    let _ = writeln!(s, "<dc:title>{}</dc:title>", escape_text(&m.title));
    let _ = writeln!(s, "<dc:language>{}</dc:language>", escape_text(&m.language));
    for a in &m.authors {
        let _ = writeln!(s, "<dc:creator>{}</dc:creator>", escape_text(a));
    }
    if !m.publisher.is_empty() {
        let _ = writeln!(s, "<dc:publisher>{}</dc:publisher>", escape_text(&m.publisher));
    }
    if !m.description.is_empty() {
        let _ = writeln!(s, "<dc:description>{}</dc:description>", escape_text(&m.description));
    }
    if !m.rights.is_empty() {
        let _ = writeln!(s, "<dc:rights>{}</dc:rights>", escape_text(&m.rights));
    }
    let _ = writeln!(s, "<meta property=\"dcterms:modified\">{modified}</meta>");
    s.push_str("<meta property=\"rendition:layout\">pre-paginated</meta>\n<meta property=\"rendition:orientation\">auto</meta>\n<meta property=\"rendition:spread\">none</meta>\n");
    if book.cover.is_some() {
        s.push_str("<meta name=\"cover\" content=\"cover-image\"/>\n");
    }
    s.push_str("</metadata>\n<manifest>\n");
    s.push_str("<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n");
    s.push_str("<item id=\"css-colophon\" href=\"css/colophon.css\" media-type=\"text/css\"/>\n<item id=\"css-book\" href=\"css/book.css\" media-type=\"text/css\"/>\n");
    if uses_runtime || !book.js.is_empty() {
        s.push_str("<item id=\"js-colophon\" href=\"js/colophon.js\" media-type=\"text/javascript\"/>\n");
    }
    if !book.js.is_empty() {
        s.push_str("<item id=\"js-book\" href=\"js/book.js\" media-type=\"text/javascript\"/>\n");
    }
    for p in &book.pages {
        let is_scripted = scripted.contains(&p.id) || !book.js.is_empty();
        let props = if is_scripted { " properties=\"scripted\"" } else { "" };
        let _ = writeln!(s, "<item id=\"p-{0}\" href=\"pages/{0}.xhtml\" media-type=\"application/xhtml+xml\"{props}/>", escape_attr(&p.id));
    }
    for a in assets {
        let cover = if book.cover.as_deref() == Some(a.path.as_str()) { " properties=\"cover-image\"" } else { "" };
        let id = if cover.is_empty() { a.id.as_str() } else { "cover-image" };
        let _ = writeln!(
            s,
            "<item id=\"{id}\" href=\"assets/{}\" media-type=\"{}\"{cover}/>",
            escape_attr(&url_path(&a.path)),
            colophon_core::assets::media_type(&a.path)
        );
    }
    s.push_str("</manifest>\n<spine>\n");
    for p in &book.pages {
        let _ = writeln!(s, "<itemref idref=\"p-{}\"/>", escape_attr(&p.id));
    }
    s.push_str("</spine>\n</package>\n");
    s
}

pub fn nav_xhtml(book: &Book) -> String {
    let lang = escape_attr(&book.meta.language);
    let mut s = String::new();
    let _ = write!(
        s,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\">\n<head><meta charset=\"utf-8\"/><title>{}</title></head>\n<body>\n<nav epub:type=\"toc\" id=\"toc\">\n<h1>Contents</h1>\n<ol>\n",
        escape_text(&book.meta.title)
    );
    let chapters: Vec<(usize, &Page)> = book.pages.iter().enumerate().filter(|(_, p)| p.chapter.is_some()).collect();
    let entries: Vec<(usize, &Page)> = if chapters.is_empty() { book.pages.iter().enumerate().collect() } else { chapters };
    for (i, p) in entries {
        let _ = writeln!(s, "<li><a href=\"pages/{}.xhtml\">{}</a></li>", escape_attr(&p.id), escape_text(&page_title(p, i)));
    }
    s.push_str("</ol>\n</nav>\n");
    if let Some(first) = book.pages.first() {
        let _ = writeln!(
            s,
            "<nav epub:type=\"landmarks\" hidden=\"hidden\"><ol><li><a epub:type=\"bodymatter\" href=\"pages/{}.xhtml\">Start</a></li></ol></nav>",
            escape_attr(&first.id)
        );
    }
    s.push_str("</body>\n</html>\n");
    s
}

/// `YYYY-MM-DDThh:mm:ssZ` for the current time, as EPUB's `dcterms:modified` requires.
pub fn iso_utc_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    iso_utc(secs)
}

pub fn iso_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(1_791_936_000), "2026-10-14T00:00:00Z");
        assert_eq!(iso_utc(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn css_urls_are_rewritten() {
        let mut used = BTreeSet::new();
        let out = rewrite_css_assets(".a{background:url(assets/images/x.png)} .b{background:url('assets/y.jpg')} .c{background:url(http://e/z.png)}", "../assets/", &mut used);
        assert!(out.contains("url(../assets/images/x.png)"), "{out}");
        assert!(out.contains("url('../assets/y.jpg')"), "{out}");
        assert!(out.contains("url(http://e/z.png)"), "{out}");
        assert_eq!(used.len(), 2);
    }
}
