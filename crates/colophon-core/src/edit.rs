//! Invertible edit operations.
//!
//! Every change the editor makes is an [`Op`]. Applying an op returns its inverse, so undo and
//! redo are just "apply the inverse, keep the inverse of that". Ops are plain data (serde), so
//! the UI, the CLI and scripts can all submit them.

use crate::geom::Size;
use crate::model::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum EditError {
    #[error("page {0:?} does not exist")]
    NoSuchPage(String),
    #[error("page id {0:?} already exists")]
    DuplicatePage(String),
    #[error("a book needs at least one page")]
    LastPage,
    #[error("position {0} is out of range")]
    BadIndex(usize),
}

/// Book-wide settings edited together (page size, fonts, stylesheet, default master, cover).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookProps {
    pub page_size: Size,
    #[serde(default)]
    pub fonts: Vec<FontFace>,
    #[serde(default)]
    pub css: String,
    #[serde(default)]
    pub js: String,
    #[serde(default)]
    pub default_master: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Replaces a page's whole content (the id selects which page).
    SetPage { page: Page },
    InsertPage { index: usize, page: Page },
    RemovePage { id: String },
    MovePage { id: String, to: usize },
    SetMeta { meta: Metadata },
    SetBookProps { props: BookProps },
    SetMasters { masters: Vec<Master> },
}

/// What an applied op changed, so the UI knows what to refresh.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Touched {
    /// Pages whose content changed or that were added.
    pub pages: Vec<String>,
    /// Page order or page count changed.
    pub structure: bool,
    /// Metadata, fonts, CSS, masters or page size changed (every page may look different).
    pub book: bool,
}

impl Touched {
    pub fn merge(&mut self, other: Touched) {
        for p in other.pages {
            if !self.pages.contains(&p) {
                self.pages.push(p);
            }
        }
        self.structure |= other.structure;
        self.book |= other.book;
    }
}

/// Rewrites object ids in `o` (and its descendants) and every `Target::Object` that points at a
/// renamed object, so copies stay wired to each other and not to the originals.
fn remap_object(o: &mut Object, map: &std::collections::HashMap<String, String>) {
    if let Some(n) = map.get(&o.id) {
        o.id = n.clone();
    }
    for b in &mut o.bindings {
        for a in &mut b.actions {
            if let Action::Show { targets, .. } | Action::Hide { targets, .. } | Action::Toggle { targets, .. } = a {
                for t in targets {
                    if let Target::Object(id) = t {
                        if let Some(n) = map.get(id) {
                            *id = n.clone();
                        }
                    }
                }
            }
        }
    }
    if let Kind::Group(g) = &mut o.kind {
        for c in &mut g.children {
            remap_object(c, map);
        }
    }
}

impl Book {
    /// Copies objects with fresh ids; actions between the copied objects are rewired to the copies.
    pub fn clone_objects(&mut self, objects: &[Object]) -> Vec<Object> {
        let mut map = std::collections::HashMap::new();
        walk_all(objects, &mut |o| {
            map.insert(o.id.clone(), String::new());
        });
        let old: Vec<String> = map.keys().cloned().collect();
        for id in old {
            let fresh = self.new_id("o");
            map.insert(id, fresh);
        }
        let mut copies = objects.to_vec();
        for o in &mut copies {
            remap_object(o, &map);
        }
        copies
    }

    /// A copy of a page (new page id, new object ids) ready for `Op::InsertPage`.
    pub fn duplicate_page(&mut self, id: &str) -> Result<Page, EditError> {
        let i = self.index_of(id)?;
        let mut page = self.pages[i].clone();
        page.id = self.new_id("p");
        page.title = if page.title.is_empty() { String::new() } else { format!("{} copy", page.title) };
        page.chapter = None;
        page.objects = self.clone_objects(&page.objects);
        Ok(page)
    }

    pub fn props(&self) -> BookProps {
        BookProps {
            page_size: self.page_size,
            fonts: self.fonts.clone(),
            css: self.css.clone(),
            js: self.js.clone(),
            default_master: self.default_master.clone(),
            cover: self.cover.clone(),
        }
    }

    fn index_of(&self, id: &str) -> Result<usize, EditError> {
        self.pages.iter().position(|p| p.id == id).ok_or_else(|| EditError::NoSuchPage(id.to_string()))
    }

    /// Applies an op and returns `(inverse, what changed)`.
    pub fn apply(&mut self, op: Op) -> Result<(Op, Touched), EditError> {
        match op {
            Op::SetPage { page } => {
                let i = self.index_of(&page.id)?;
                let id = page.id.clone();
                let old = std::mem::replace(&mut self.pages[i], page);
                self.sync_next_id();
                Ok((Op::SetPage { page: old }, Touched { pages: vec![id], ..Default::default() }))
            }
            Op::InsertPage { index, page } => {
                if index > self.pages.len() {
                    return Err(EditError::BadIndex(index));
                }
                if self.pages.iter().any(|p| p.id == page.id) {
                    return Err(EditError::DuplicatePage(page.id));
                }
                let id = page.id.clone();
                self.pages.insert(index, page);
                self.sync_next_id();
                Ok((Op::RemovePage { id: id.clone() }, Touched { pages: vec![id], structure: true, ..Default::default() }))
            }
            Op::RemovePage { id } => {
                if self.pages.len() <= 1 {
                    return Err(EditError::LastPage);
                }
                let i = self.index_of(&id)?;
                let page = self.pages.remove(i);
                Ok((Op::InsertPage { index: i, page }, Touched { structure: true, ..Default::default() }))
            }
            Op::MovePage { id, to } => {
                let from = self.index_of(&id)?;
                if to >= self.pages.len() {
                    return Err(EditError::BadIndex(to));
                }
                let page = self.pages.remove(from);
                self.pages.insert(to, page);
                Ok((Op::MovePage { id, to: from }, Touched { structure: true, ..Default::default() }))
            }
            Op::SetMeta { meta } => {
                let old = std::mem::replace(&mut self.meta, meta);
                Ok((Op::SetMeta { meta: old }, Touched { book: true, ..Default::default() }))
            }
            Op::SetBookProps { props } => {
                let old = self.props();
                self.page_size = props.page_size;
                self.fonts = props.fonts;
                self.css = props.css;
                self.js = props.js;
                self.default_master = props.default_master;
                self.cover = props.cover;
                Ok((Op::SetBookProps { props: old }, Touched { book: true, ..Default::default() }))
            }
            Op::SetMasters { masters } => {
                let old = std::mem::replace(&mut self.masters, masters);
                self.sync_next_id();
                Ok((Op::SetMasters { masters: old }, Touched { book: true, ..Default::default() }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;

    fn book3() -> Book {
        let mut b = Book::new("T");
        for n in 2..=3 {
            let p = b.blank_page(&format!("Page {n}"));
            b.pages.push(p);
        }
        b
    }

    /// Applies `op`, then its inverse, and expects the book to be back where it started.
    fn roundtrip(b: &mut Book, op: Op) {
        let before = b.clone();
        let (inv, _) = b.apply(op).unwrap();
        assert_ne!(b.pages, before.pages, "op should change something");
        b.apply(inv).unwrap();
        assert_eq!(b.pages, before.pages);
        assert_eq!(b.meta, before.meta);
    }

    #[test]
    fn every_page_op_inverts() {
        let mut b = book3();
        let mut edited = b.pages[1].clone();
        let id = b.new_id("o");
        edited.objects.push(Object::new(id, "x", Rect::new(1.0, 2.0, 3.0, 4.0), Kind::Shape(ShapeBox::default())));
        roundtrip(&mut b, Op::SetPage { page: edited });
        let extra = b.blank_page("New");
        roundtrip(&mut b, Op::InsertPage { index: 1, page: extra });
        let first = b.pages[0].id.clone();
        roundtrip(&mut b, Op::RemovePage { id: first.clone() });
        roundtrip(&mut b, Op::MovePage { id: first, to: 2 });
    }

    #[test]
    fn meta_and_props_invert() {
        let mut b = book3();
        let before = b.clone();
        let mut meta = b.meta.clone();
        meta.title = "Changed".into();
        let (i1, t) = b.apply(Op::SetMeta { meta }).unwrap();
        assert!(t.book);
        let mut props = b.props();
        props.css = "p{color:red}".into();
        props.page_size = Size { w: 800.0, h: 600.0 };
        let (i2, _) = b.apply(Op::SetBookProps { props }).unwrap();
        assert_eq!(b.page_size.w, 800.0);
        b.apply(i2).unwrap();
        b.apply(i1).unwrap();
        assert_eq!(b.meta, before.meta);
        assert_eq!(b.page_size, before.page_size);
        assert_eq!(b.css, before.css);
    }

    #[test]
    fn guards() {
        let mut b = Book::new("One");
        let only = b.pages[0].id.clone();
        assert_eq!(b.apply(Op::RemovePage { id: only }).unwrap_err(), EditError::LastPage);
        assert_eq!(b.apply(Op::MovePage { id: "nope".into(), to: 0 }).unwrap_err(), EditError::NoSuchPage("nope".into()));
        let dup = b.pages[0].clone();
        assert!(matches!(b.apply(Op::InsertPage { index: 0, page: dup }), Err(EditError::DuplicatePage(_))));
        let p = b.blank_page("x");
        assert_eq!(b.apply(Op::InsertPage { index: 9, page: p }).unwrap_err(), EditError::BadIndex(9));
    }

    #[test]
    fn duplicated_objects_stay_wired_to_each_other() {
        let mut b = Book::new("D");
        let card = Object::new("o1", "card", Rect::new(0.0, 0.0, 10.0, 10.0), Kind::Shape(ShapeBox::default()));
        let mut btn = Object::new("o2", "btn", Rect::new(0.0, 0.0, 10.0, 10.0), Kind::Shape(ShapeBox::default()));
        btn.bindings.push(Binding {
            on: Trigger::Tap,
            actions: vec![Action::Show { targets: vec![Target::Object("o1".into()), Target::Object("elsewhere".into())], effect: Effect::default() }],
        });
        b.pages[0].objects = vec![card, btn];
        b.sync_next_id();
        let page_id = b.pages[0].id.clone();
        let copy = b.duplicate_page(&page_id).unwrap();
        assert_ne!(copy.id, page_id);
        let new_card = copy.objects[0].id.clone();
        assert_ne!(new_card, "o1");
        match &copy.objects[1].bindings[0].actions[0] {
            Action::Show { targets, .. } => {
                assert_eq!(targets[0], Target::Object(new_card), "points at the copy of the card");
                assert_eq!(targets[1], Target::Object("elsewhere".into()), "outside targets are left alone");
            }
            _ => unreachable!(),
        }
        b.apply(Op::InsertPage { index: 1, page: copy }).unwrap();
        assert!(crate::validate(&b, None).iter().all(|i| i.code != "duplicate-id"));
    }

    #[test]
    fn ops_are_json() {
        let op = Op::MovePage { id: "p1".into(), to: 3 };
        let json = serde_json::to_string(&op).unwrap();
        assert_eq!(json, r#"{"op":"move_page","id":"p1","to":3}"#);
        assert_eq!(serde_json::from_str::<Op>(&json).unwrap(), op);
    }
}
