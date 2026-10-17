//! Keynote presentation -> Colophon book.
//!
//! Slides become pages (or, with `deck: true`, one page holding every slide as a tagged group of
//! objects). Slide links (`?slideid=<uuid>`, `?slide=next`) on shapes, groups and pictures become tap
//! actions: go-to-page, or hide the deck / show the target slide's tag in deck mode. Text, shapes,
//! pictures (with their crop), groups and lines are converted; animations, transitions, charts,
//! tables and presenter notes are not.

use super::archive::Doc;
use super::draw::{Drawer, LinkCtx, is_prompt, page_id};
use super::style::FillRes;
use super::text;
use super::{Error, KeynoteOptions, Result, ty, unsupported, warn};
use crate::ImportReport;
use colophon_core::geom::{Color, Rect};
use colophon_core::*;
use std::path::Path;

/// A slide's UUID from the name of one of its thumbnails (`st-<uuid>-<data id>.jpg`).
pub fn uuid_from_thumbnail(name: &str) -> Option<String> {
    let rest = name.strip_prefix("st-")?;
    let u = rest.get(..36)?;
    let ok = u.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() });
    ok.then(|| u.to_ascii_uppercase())
}

/// The deck key used in `dk-<key>` tags: the file name in lower case, letters/digits/dashes.
pub fn deck_key(stem: &str) -> String {
    let mut key = String::new();
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() {
            key.push(c.to_ascii_lowercase());
        } else if !key.ends_with('-') && !key.is_empty() {
            key.push('-');
        }
    }
    let key = key.trim_matches('-').to_string();
    if key.is_empty() { "deck".into() } else { key }
}

struct SlideOut {
    title: String,
    background: Option<Color>,
    objects: Vec<Object>,
}

/// Appends `-sN` to the id of an object and all its descendants (copies of master objects).
fn suffix_ids(o: &mut Object, suffix: &str) {
    o.id = format!("{}{suffix}", o.id);
    if let Kind::Group(g) = &mut o.kind {
        for c in &mut g.children {
            suffix_ids(c, suffix);
        }
    }
}

pub fn import(src: &Path, dest: &Path, opts: &KeynoteOptions) -> Result<ImportReport> {
    let existed = dest.exists();
    let result = convert(src, dest, opts);
    if result.is_err() && !existed {
        let _ = std::fs::remove_dir_all(dest);
    }
    result
}

fn convert(src: &Path, dest: &Path, opts: &KeynoteOptions) -> Result<ImportReport> {
    let (doc, pkg) = Doc::load(src)?;
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Keynote deck".into());
    let Some(show_id) = doc.ids_of(ty::KN_SHOW).first().copied() else {
        let hint = if doc.ids_of(ty::TP_DOCUMENT).is_empty() { "" } else { " (it looks like a Pages document: use `colophon import pages`)" };
        return Err(Error::Msg(format!("{} is not a Keynote presentation{hint}", src.display())));
    };
    let show = doc.msg_of(show_id, ty::KN_SHOW).ok_or_else(|| Error::Msg("the presentation's show archive is unreadable".into()))?;
    let (w, h) = show.pair(4).filter(|(w, h)| *w > 0.0 && *h > 0.0).unwrap_or((1024.0, 768.0));
    let nodes: Vec<u64> = show.msg(3).map(|t| t.references(2)).unwrap_or_default();
    if nodes.is_empty() {
        return Err(Error::Msg("the presentation has no slides".into()));
    }

    // Slide UUIDs (for slide links) come from the names of the slides' thumbnails.
    let mut links = LinkCtx { count: nodes.len(), deck: opts.deck.then(|| opts.key.clone().unwrap_or_else(|| deck_key(&stem))), ..LinkCtx::default() };
    for (i, node) in nodes.iter().enumerate() {
        let Some(n) = doc.msg_of(*node, ty::KN_SLIDE_NODE) else { continue };
        for t in n.msgs(16) {
            let uuid = t.u64(1).and_then(|d| doc.data_info(d)).and_then(|d| uuid_from_thumbnail(&d.file_name).or_else(|| uuid_from_thumbnail(&d.preferred_name)));
            if let Some(u) = uuid {
                links.slide_ids.insert(u, i + 1);
                break;
            }
        }
    }

    let mut project = Project::create(dest, &stem)?;
    let mut drawer = Drawer::new(&doc, pkg, project.assets_dir());
    drawer.links = links;
    drawer.report.title = stem.clone();
    drawer.report.page_size = (w, h);

    let mut slides: Vec<SlideOut> = vec![];
    let (mut builds, mut transitions, mut hidden_slides) = (0usize, 0usize, 0usize);
    for (i, node) in nodes.iter().enumerate() {
        let n = i + 1;
        drawer.links.current = n;
        let node_msg = doc.msg_of(*node, ty::KN_SLIDE_NODE);
        let Some(slide_id) = node_msg.as_ref().and_then(|m| m.reference(2)) else {
            warn(&mut drawer.report, format!("slide {n} could not be read and was skipped"));
            continue;
        };
        let Some(slide) = doc.of(slide_id, &[ty::KN_SLIDE, 6]).and_then(|o| o.msg()) else {
            warn(&mut drawer.report, format!("slide {n} could not be read and was skipped"));
            continue;
        };
        if node_msg.as_ref().and_then(|m| m.bool(4)) == Some(true) {
            hidden_slides += 1;
        }
        builds += slide.references(2).len();
        let effect = slide.msg(4).and_then(|t| t.msg(1)).and_then(|a| a.msg(1)).and_then(|a| a.str(2).map(String::from));
        if effect.is_some_and(|e| e != "none" && !e.is_empty()) {
            transitions += 1;
        }

        let mut objects: Vec<Object> = vec![];
        // Background: the slide style's fill (a colour, or a picture laid under everything).
        let chain = slide.reference(1).map(|s| drawer.styles.chain(s)).unwrap_or_default();
        let mut background = None;
        match drawer.styles.slide_fill(&chain) {
            Some(FillRes::Solid(c)) | Some(FillRes::Gradient(c)) => background = Some(c).filter(|c| c.a > 0),
            Some(FillRes::Image(Some(data))) => {
                if let Some((src, _)) = drawer.asset(data, None) {
                    let mut img = ImageBox::new(src);
                    img.fit = Fit::Cover;
                    let mut o = Object::new(format!("bg-s{n}"), "Background", Rect::new(0.0, 0.0, w, h), Kind::Image(img));
                    o.decorative = true;
                    objects.push(o);
                }
            }
            _ => {}
        }

        // Objects the layout (master slide) draws behind the slide's own, minus its placeholders.
        if let Some(tpl) = slide.reference(17).and_then(|t| doc.of(t, &[ty::KN_SLIDE, 6])).and_then(|o| o.msg()) {
            let order = if tpl.has(42) { tpl.references(42) } else { tpl.references(7) };
            let mut copied = 0;
            for d in order {
                if matches!(doc.first(d).map(|o| o.ty), Some(ty::KN_PLACEHOLDER | ty::KN_PLACEHOLDER_B)) {
                    continue;
                }
                for mut o in drawer.drawable(d) {
                    suffix_ids(&mut o, &format!("-s{n}"));
                    objects.push(o);
                    copied += 1;
                }
            }
            if copied > 0 {
                warn(&mut drawer.report, "objects drawn by a master slide (logos, decorations) were copied onto each slide that uses it");
            }
        }

        // The slide's own placeholders (title, body, object) when someone typed into them.
        let mut title = String::new();
        for (field, is_title) in [(5u32, true), (6, false), (30, false)] {
            let Some(ph) = slide.reference(field) else { continue };
            let objs = drawer.drawable(ph);
            if is_title {
                title = placeholder_text(&doc, &drawer, ph);
            }
            objects.extend(objs);
        }
        let order = if slide.has(42) { slide.references(42) } else { slide.references(7) };
        for d in order {
            objects.extend(drawer.drawable(d));
        }
        let title = if title.is_empty() { slide.str(10).map(str::trim).filter(|t| !t.is_empty() && !is_prompt(t)).map(String::from).unwrap_or_else(|| format!("Slide {n}")) } else { title };
        slides.push(SlideOut { title, background, objects });
    }
    if slides.is_empty() {
        return Err(Error::Msg("none of the slides could be read".into()));
    }
    if builds > 0 {
        *drawer.report.unsupported.entry("build animations (objects appearing on click)".into()).or_default() += builds;
    }
    if transitions > 0 {
        unsupported(&mut drawer.report, "slide transitions");
        *drawer.report.unsupported.get_mut("slide transitions").unwrap() = transitions;
    }
    if hidden_slides > 0 {
        warn(&mut drawer.report, format!("{hidden_slides} slide(s) are marked hidden in Keynote; they were imported anyway"));
    }

    // Assemble the book.
    let mut book = Book::new(&stem);
    book.pages.clear();
    book.page_size = colophon_core::Size { w, h };
    book.meta.title = stem.clone();
    match &drawer.links.deck {
        None => {
            for (i, s) in slides.into_iter().enumerate() {
                book.pages.push(Page { id: page_id(i + 1), title: s.title, chapter: None, master: None, no_master: false, background: s.background, objects: s.objects });
            }
        }
        Some(key) => {
            let first_bg = slides[0].background;
            let mut objects = vec![];
            for (i, s) in slides.into_iter().enumerate() {
                let n = i + 1;
                let mut group: Vec<Object> = vec![];
                if n > 1 {
                    if let Some(bg) = s.background.filter(|b| Some(*b) != first_bg) {
                        let mut o = Object::new(format!("bg-s{n}"), "Background", Rect::new(0.0, 0.0, w, h), Kind::Shape(ShapeBox::default()));
                        o.appearance.fill = Some(bg);
                        o.decorative = true;
                        group.push(o);
                    }
                }
                group.extend(s.objects);
                for o in &mut group {
                    o.tags = vec![format!("dk-{key}"), format!("dk-{key}-s{n}")];
                    o.hidden = n > 1;
                }
                objects.extend(group);
            }
            book.pages.push(Page { id: page_id(1), title: stem.clone(), chapter: None, master: None, no_master: false, background: first_bg, objects });
        }
    }
    drawer.report.pages = book.pages.len();
    book.sync_next_id();
    let report = drawer.report;
    project.book = book;
    project.save()?;
    Ok(report)
}

/// The typed text of a title placeholder (empty for an untouched one).
fn placeholder_text(doc: &Doc, drawer: &Drawer, id: u64) -> String {
    let Some(inner) = doc.of(id, &[ty::KN_PLACEHOLDER, ty::KN_PLACEHOLDER_B]).and_then(|o| o.msg()).and_then(|m| m.msg(1)) else { return String::new() };
    let Some(storage) = inner.reference(4).or_else(|| inner.reference(2)) else { return String::new() };
    let mut links = vec![];
    match text::storage_html(doc, &drawer.styles, storage, &mut links) {
        Some(t) if !is_prompt(&t.plain) => t.plain.lines().next().unwrap_or("").trim().to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slide_uuids_come_from_thumbnail_names() {
        assert_eq!(uuid_from_thumbnail("st-8e31fc27-7081-45de-a0b7-c5981d569560-11329.jpg"), Some("8E31FC27-7081-45DE-A0B7-C5981D569560".into()));
        assert_eq!(uuid_from_thumbnail("st-8E31FC27-7081-45DE-A0B7-C5981D569560.jpg"), Some("8E31FC27-7081-45DE-A0B7-C5981D569560".into()));
        assert_eq!(uuid_from_thumbnail("mt-8E31FC27-7081-45DE-A0B7-C5981D569560-11329.jpg"), None);
        assert_eq!(uuid_from_thumbnail("st-short.jpg"), None);
        assert_eq!(uuid_from_thumbnail("st-8E31FC27x7081-45DE-A0B7-C5981D569560-1.jpg"), None);
    }

    #[test]
    fn deck_keys_are_tag_safe() {
        assert_eq!(deck_key("coronal interactive"), "coronal-interactive");
        assert_eq!(deck_key("  Brainstem_re-Purves (motor)  "), "brainstem-re-purves-motor");
        assert_eq!(deck_key("***"), "deck");
    }

    #[test]
    fn ids_of_copied_objects_are_suffixed_recursively() {
        let child = Object::new("o2", "", Rect::new(0.0, 0.0, 1.0, 1.0), Kind::Shape(ShapeBox::default()));
        let mut g = Object::new("o1", "", Rect::new(0.0, 0.0, 1.0, 1.0), Kind::Group(Group { children: vec![child] }));
        suffix_ids(&mut g, "-s3");
        assert_eq!(g.id, "o1-s3");
        assert_eq!(g.children()[0].id, "o2-s3");
    }
}
