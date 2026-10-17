//! The editing session: the open project, its undo/redo history and rendering.

use colophon_core::*;
use colophon_epub::render::{self, RenderOptions};
use serde::Serialize;
use std::path::{Path, PathBuf};

const MAX_UNDO: usize = 300;

struct Entry {
    label: String,
    /// Ops that undo (or redo) this step, in the order they must be applied.
    ops: Vec<Op>,
}

#[derive(Default)]
pub struct Session {
    pub project: Option<Project>,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    dirty: bool,
    pub asset_prefix: String,
    /// Draw objects that start hidden (ghosted) so they can be selected and edited.
    pub show_hidden: bool,
    pub preview_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageStub {
    pub id: String,
    pub title: String,
    pub chapter: Option<String>,
    pub objects: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub open: bool,
    pub root: Option<String>,
    pub title: String,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_label: Option<String>,
    pub redo_label: Option<String>,
    pub pages: Vec<PageStub>,
    pub page_size: Size,
    pub masters: Vec<MasterStub>,
    pub default_master: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MasterStub {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Rendered {
    pub id: String,
    pub html: String,
    /// Inline style of the `.cl-page` element (size, background).
    pub style: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub touched: Touched,
    /// Post-edit content of every touched page that still exists.
    pub pages: Vec<Page>,
    pub rendered: Vec<Rendered>,
    pub status: Status,
}

type Res<T> = Result<T, String>;

fn run(book: &mut Book, ops: Vec<Op>) -> Result<(Vec<Op>, Touched), EditError> {
    let mut inverses = Vec::with_capacity(ops.len());
    let mut touched = Touched::default();
    for op in ops {
        match book.apply(op) {
            Ok((inv, t)) => {
                inverses.push(inv);
                touched.merge(t);
            }
            Err(e) => {
                // Leave the book exactly as it was.
                for inv in inverses.into_iter().rev() {
                    let _ = book.apply(inv);
                }
                return Err(e);
            }
        }
    }
    inverses.reverse();
    Ok((inverses, touched))
}

impl Session {
    pub fn new() -> Self {
        Session { asset_prefix: "/assets/".into(), show_hidden: true, ..Default::default() }
    }

    pub fn project(&self) -> Res<&Project> {
        self.project.as_ref().ok_or_else(|| "no project is open".to_string())
    }

    pub fn book(&self) -> Res<&Book> {
        Ok(&self.project()?.book)
    }

    pub fn book_mut(&mut self) -> Res<&mut Book> {
        self.project.as_mut().map(|p| &mut p.book).ok_or_else(|| "no project is open".to_string())
    }

    fn reset(&mut self, p: Option<Project>) {
        self.project = p;
        self.undo.clear();
        self.redo.clear();
        self.dirty = false;
    }

    pub fn open(&mut self, path: &Path) -> Res<()> {
        let p = Project::open(path).map_err(|e| e.to_string())?;
        self.reset(Some(p));
        Ok(())
    }

    pub fn create(&mut self, path: &Path, title: &str) -> Res<()> {
        let p = Project::create(path, title).map_err(|e| e.to_string())?;
        self.reset(Some(p));
        Ok(())
    }

    pub fn create_demo(&mut self, path: &Path) -> Res<()> {
        let p = colophon_core::demo::create(path).map_err(|e| e.to_string())?;
        self.reset(Some(p));
        Ok(())
    }

    pub fn close(&mut self) {
        self.reset(None);
    }

    pub fn save(&mut self) -> Res<()> {
        self.project.as_mut().ok_or_else(|| "no project is open".to_string())?.save().map_err(|e| e.to_string())?;
        self.dirty = false;
        Ok(())
    }

    pub fn status(&self) -> Status {
        match &self.project {
            None => Status {
                open: false,
                root: None,
                title: String::new(),
                dirty: false,
                can_undo: false,
                can_redo: false,
                undo_label: None,
                redo_label: None,
                pages: vec![],
                page_size: Size::default(),
                masters: vec![],
                default_master: None,
            },
            Some(p) => Status {
                open: true,
                root: Some(p.root.to_string_lossy().to_string()),
                title: p.book.meta.title.clone(),
                dirty: self.dirty,
                can_undo: !self.undo.is_empty(),
                can_redo: !self.redo.is_empty(),
                undo_label: self.undo.last().map(|e| e.label.clone()),
                redo_label: self.redo.last().map(|e| e.label.clone()),
                pages: p
                    .book
                    .pages
                    .iter()
                    .map(|pg| {
                        let mut n = 0;
                        walk_all(&pg.objects, &mut |_| n += 1);
                        PageStub { id: pg.id.clone(), title: pg.title.clone(), chapter: pg.chapter.clone(), objects: n }
                    })
                    .collect(),
                page_size: p.book.page_size,
                masters: p.book.masters.iter().map(|m| MasterStub { id: m.id.clone(), name: m.name.clone() }).collect(),
                default_master: p.book.default_master.clone(),
            },
        }
    }

    pub fn render(&self, id: &str) -> Res<Rendered> {
        let book = self.book()?;
        let page = book.page(id).ok_or_else(|| format!("page {id:?} does not exist"))?;
        let opts = RenderOptions { show_hidden: self.show_hidden, ..RenderOptions::editor(self.asset_prefix.clone()) };
        let html = render::render_page(book, page, &opts).html;
        Ok(Rendered { id: id.to_string(), html, style: render::page_style(book, page) })
    }

    pub fn render_master(&self, id: &str) -> Res<Rendered> {
        let book = self.book()?;
        let master = book.master(id).ok_or_else(|| format!("master {id:?} does not exist"))?;
        let opts = RenderOptions { show_hidden: self.show_hidden, ..RenderOptions::editor(self.asset_prefix.clone()) };
        let html = render::render_master(book, master, &opts).html;
        Ok(Rendered { id: id.to_string(), html, style: render::master_style(book, master) })
    }

    fn outcome(&self, touched: Touched) -> Res<Outcome> {
        let mut rendered = vec![];
        let mut pages = vec![];
        for id in &touched.pages {
            if let Some(p) = self.book()?.page(id) {
                pages.push(p.clone());
                rendered.push(self.render(id)?);
            }
        }
        Ok(Outcome { touched, pages, rendered, status: self.status() })
    }

    /// Applies ops as one undoable step.
    pub fn edit(&mut self, label: &str, ops: Vec<Op>) -> Res<Outcome> {
        let book = self.book_mut()?;
        let (inverse, touched) = run(book, ops).map_err(|e| e.to_string())?;
        self.undo.push(Entry { label: label.to_string(), ops: inverse });
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
        self.outcome(touched)
    }

    pub fn undo(&mut self) -> Res<Outcome> {
        let entry = self.undo.pop().ok_or("nothing to undo")?;
        let book = self.book_mut()?;
        match run(book, entry.ops) {
            Ok((redo_ops, touched)) => {
                self.redo.push(Entry { label: entry.label, ops: redo_ops });
                self.dirty = true;
                self.outcome(touched)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn redo(&mut self) -> Res<Outcome> {
        let entry = self.redo.pop().ok_or("nothing to redo")?;
        let book = self.book_mut()?;
        match run(book, entry.ops) {
            Ok((undo_ops, touched)) => {
                self.undo.push(Entry { label: entry.label, ops: undo_ops });
                self.dirty = true;
                self.outcome(touched)
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::new();
        s.create_demo(&dir.path().join("demo.colophon")).unwrap();
        (dir, s)
    }

    #[test]
    fn edit_undo_redo_cycle() {
        let (_d, mut s) = session();
        let before = s.book().unwrap().pages[1].clone();
        let mut page = before.clone();
        page.objects.remove(0);
        let out = s.edit("Delete heading", vec![Op::SetPage { page: page.clone() }]).unwrap();
        assert_eq!(out.touched.pages, vec![page.id.clone()]);
        assert_eq!(out.rendered.len(), 1);
        assert!(out.status.dirty && out.status.can_undo && !out.status.can_redo);
        assert_eq!(out.status.undo_label.as_deref(), Some("Delete heading"));
        assert_eq!(s.book().unwrap().pages[1], page);

        s.undo().unwrap();
        assert_eq!(s.book().unwrap().pages[1], before);
        assert!(s.status().can_redo);
        s.redo().unwrap();
        assert_eq!(s.book().unwrap().pages[1], page);

        // A new edit clears the redo stack.
        s.undo().unwrap();
        s.edit("noop", vec![Op::SetPage { page: before.clone() }]).unwrap();
        assert!(!s.status().can_redo);
    }

    #[test]
    fn failed_edit_changes_nothing() {
        let (_d, mut s) = session();
        let snapshot = s.book().unwrap().pages.clone();
        let mut p = s.book().unwrap().pages[0].clone();
        p.title = "Changed".into();
        let bad = Op::RemovePage { id: "ghost".into() };
        assert!(s.edit("bad", vec![Op::SetPage { page: p }, bad]).is_err());
        assert_eq!(s.book().unwrap().pages, snapshot, "the first op must be rolled back");
        assert!(!s.status().can_undo);
    }

    #[test]
    fn structural_edits_report_the_new_order() {
        let (_d, mut s) = session();
        let first = s.status().pages[0].id.clone();
        let out = s.edit("Move page", vec![Op::MovePage { id: first.clone(), to: 3 }]).unwrap();
        assert!(out.touched.structure);
        assert_eq!(out.status.pages[3].id, first);
        let out = s.undo().unwrap();
        assert_eq!(out.status.pages[0].id, first);
    }

    #[test]
    fn save_clears_dirty_and_persists() {
        let (d, mut s) = session();
        let mut p = s.book().unwrap().pages[0].clone();
        p.title = "Renamed".into();
        s.edit("Rename", vec![Op::SetPage { page: p }]).unwrap();
        assert!(s.status().dirty);
        s.save().unwrap();
        assert!(!s.status().dirty);
        let again = Project::open(d.path().join("demo.colophon")).unwrap();
        assert_eq!(again.book.pages[0].title, "Renamed");
    }

    #[test]
    fn rendering_uses_the_editor_asset_prefix() {
        let (_d, mut s) = session();
        s.asset_prefix = "http://x.test/assets/".into();
        let id = s.book().unwrap().pages.iter().find(|p| p.id == "gallery").unwrap().id.clone();
        let r = s.render(&id).unwrap();
        assert!(r.html.contains("http://x.test/assets/images/slice-1.svg"), "{}", r.html);
        assert!(r.style.contains("width:1024px"));
        assert!(!r.html.contains("data-on-tap"), "the canvas is not interactive");
    }
}
