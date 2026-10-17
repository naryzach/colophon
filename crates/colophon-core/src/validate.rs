//! Book validation: the checks an author would otherwise discover in a reader app.

use crate::model::*;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub severity: Severity,
    /// Stable machine-readable code, e.g. `missing-asset`.
    pub code: &'static str,
    pub page: Option<String>,
    pub object: Option<String>,
    pub message: String,
}

struct Ctx<'a> {
    book: &'a Book,
    assets_root: Option<&'a Path>,
    issues: Vec<Issue>,
    seen: HashMap<String, Option<String>>,
}

impl Ctx<'_> {
    fn push(&mut self, severity: Severity, code: &'static str, page: Option<&str>, object: Option<&str>, message: String) {
        self.issues.push(Issue { severity, code, page: page.map(String::from), object: object.map(String::from), message });
    }

    fn check_asset(&mut self, page: Option<&str>, object: Option<&str>, src: &str) {
        if src.is_empty() {
            self.push(Severity::Error, "missing-asset", page, object, "an image/media file is not set".into());
        } else if let Some(root) = self.assets_root {
            if !root.join(src).is_file() {
                self.push(Severity::Error, "missing-asset", page, object, format!("asset not found: {src}"));
            }
        }
    }
}

/// Checks a whole book. `assets_root` (the project's `assets/` folder) enables file-existence checks.
pub fn validate(book: &Book, assets_root: Option<&Path>) -> Vec<Issue> {
    let mut cx = Ctx { book, assets_root, issues: vec![], seen: HashMap::new() };

    if book.meta.title.trim().is_empty() {
        cx.push(Severity::Warning, "no-title", None, None, "the book has no title".into());
    }
    if book.pages.is_empty() {
        cx.push(Severity::Error, "no-pages", None, None, "the book has no pages".into());
    }
    if let Some(m) = &book.default_master {
        if book.master(m).is_none() {
            cx.push(Severity::Error, "unknown-master", None, None, format!("default master {m:?} does not exist"));
        }
    }
    if let Some(c) = &book.cover {
        cx.check_asset(None, None, c);
    }
    for f in &book.fonts {
        cx.check_asset(None, None, &f.src);
    }

    let mut page_ids = HashSet::new();
    for p in &book.pages {
        if !page_ids.insert(p.id.as_str()) {
            cx.push(Severity::Error, "duplicate-id", Some(&p.id), None, format!("page id {:?} is used twice", p.id));
        }
    }

    for m in &book.masters {
        let mut scope = Scope::default();
        scope.collect(&m.below);
        scope.collect(&m.above);
        check_objects(&mut cx, None, &m.below, &scope);
        check_objects(&mut cx, None, &m.above, &scope);
    }

    for p in &book.pages {
        if let Some(m) = &p.master {
            if book.master(m).is_none() {
                cx.push(Severity::Error, "unknown-master", Some(&p.id), None, format!("master {m:?} does not exist"));
            }
        }
        if p.title.trim().is_empty() && p.chapter.is_none() {
            cx.push(Severity::Info, "no-page-title", Some(&p.id), None, "page has no title (navigation will show its number)".into());
        }
        let mut scope = Scope::default();
        scope.collect(&p.objects);
        if let Some(m) = book.master_for(p) {
            scope.collect(&m.below);
            scope.collect(&m.above);
        }
        check_objects(&mut cx, Some(&p.id), &p.objects, &scope);
    }

    cx.issues.sort_by(|a, b| b.severity.cmp(&a.severity));
    cx.issues
}

/// Ids and tags reachable by actions on one page (its own objects plus its master's).
#[derive(Default)]
struct Scope {
    ids: HashSet<String>,
    tags: HashSet<String>,
}

impl Scope {
    fn collect(&mut self, objects: &[Object]) {
        walk_all(objects, &mut |o| {
            self.ids.insert(o.id.clone());
            self.tags.extend(o.tags.iter().cloned());
        });
    }
}

fn check_objects(cx: &mut Ctx, page: Option<&str>, objects: &[Object], scope: &Scope) {
    for o in objects {
        check_object(cx, page, o, scope);
        check_objects(cx, page, o.children(), scope);
    }
}

fn check_object(cx: &mut Ctx, page: Option<&str>, o: &Object, scope: &Scope) {
    let oid = Some(o.id.as_str());

    if let Some(prev) = cx.seen.insert(o.id.clone(), page.map(String::from)) {
        let where_ = prev.map(|p| format!("page {p}")).unwrap_or_else(|| "a master".into());
        cx.push(Severity::Error, "duplicate-id", page, oid, format!("object id {:?} is also used in {where_}", o.id));
    }
    if o.frame.w <= 0.0 || o.frame.h <= 0.0 {
        cx.push(Severity::Warning, "empty-frame", page, oid, format!("{} has no size", o.kind.label()));
    }
    if page.is_some() && !o.hidden && o.frame.overflows(cx.book.page_size) && !matches!(o.kind, Kind::Shape(_)) {
        cx.push(Severity::Info, "off-page", page, oid, format!("{} extends past the page edge", o.kind.label()));
    }

    match &o.kind {
        Kind::Image(i) => {
            cx.check_asset(page, oid, &i.src);
            if o.alt.trim().is_empty() && !o.decorative {
                cx.push(Severity::Warning, "missing-alt", page, oid, "image has no alternative text (mark it decorative if it carries no meaning)".into());
            }
        }
        Kind::PanZoom(z) => {
            cx.check_asset(page, oid, &z.src);
            if o.alt.trim().is_empty() && !o.decorative {
                cx.push(Severity::Warning, "missing-alt", page, oid, "pan & zoom image has no alternative text".into());
            }
        }
        Kind::Shape(s) => {
            if let Some(p) = &s.pattern {
                cx.check_asset(page, oid, p);
            }
        }
        Kind::Media(m) => {
            cx.check_asset(page, oid, &m.src);
            if let Some(p) = &m.poster {
                cx.check_asset(page, oid, p);
            }
        }
        Kind::Gallery(g) => {
            if g.items.is_empty() {
                cx.push(Severity::Warning, "empty-gallery", page, oid, "gallery has no images".into());
            }
            for it in &g.items {
                cx.check_asset(page, oid, &it.src);
                if it.alt.trim().is_empty() && it.caption.trim().is_empty() {
                    cx.push(Severity::Warning, "missing-alt", page, oid, format!("gallery image {} has neither caption nor alt text", it.src));
                }
            }
        }
        Kind::Quiz(q) => {
            if q.questions.is_empty() {
                cx.push(Severity::Warning, "empty-quiz", page, oid, "quiz has no questions".into());
            }
            for (i, qu) in q.questions.iter().enumerate() {
                let n = i + 1;
                if qu.answers.len() < 2 {
                    cx.push(Severity::Warning, "quiz-answers", page, oid, format!("question {n} has fewer than two answers"));
                }
                if !qu.answers.iter().any(|a| a.correct) {
                    cx.push(Severity::Error, "quiz-no-correct", page, oid, format!("question {n} has no correct answer"));
                }
            }
        }
        Kind::Text(t) => {
            if t.html.trim().is_empty() {
                cx.push(Severity::Info, "empty-text", page, oid, "text box is empty".into());
            }
        }
        _ => {}
    }

    for b in &o.bindings {
        for a in &b.actions {
            check_action(cx, page, o, a, scope);
        }
    }
}

fn check_action(cx: &mut Ctx, page: Option<&str>, o: &Object, a: &Action, scope: &Scope) {
    let oid = Some(o.id.as_str());
    let targets = match a {
        Action::Show { targets, .. } | Action::Hide { targets, .. } | Action::Toggle { targets, .. } => targets.as_slice(),
        Action::GoToPage { page: dest } => {
            if cx.book.page(dest).is_none() {
                cx.push(Severity::Error, "bad-page-ref", page, oid, format!("action goes to page {dest:?}, which does not exist"));
            }
            return;
        }
        Action::OpenUrl { url } => {
            if url.trim().is_empty() {
                cx.push(Severity::Warning, "empty-url", page, oid, "open-link action has no URL".into());
            }
            return;
        }
        _ => return,
    };
    if targets.is_empty() {
        cx.push(Severity::Warning, "no-target", page, oid, "action has no target".into());
    }
    for t in targets {
        match t {
            Target::This => {}
            Target::Object(id) if !scope.ids.contains(id) => {
                cx.push(Severity::Error, "bad-target", page, oid, format!("action targets object {id:?}, which is not on this page"));
            }
            Target::Tag(tag) if !scope.tags.contains(tag) => {
                cx.push(Severity::Error, "bad-target", page, oid, format!("action targets tag {tag:?}, but no object has it"));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;

    fn text(id: &str) -> Object {
        Object::new(id, "t", Rect::new(0.0, 0.0, 100.0, 40.0), Kind::Text(TextBox::new("<p>x</p>")))
    }

    fn codes(issues: &[Issue]) -> Vec<&'static str> {
        issues.iter().map(|i| i.code).collect()
    }

    #[test]
    fn clean_book_has_no_errors() {
        let mut b = Book::new("Clean");
        b.pages[0].objects.push(text("o1"));
        let issues = validate(&b, None);
        assert!(issues.iter().all(|i| i.severity < Severity::Warning), "{issues:?}");
    }

    #[test]
    fn finds_broken_wiring() {
        let mut b = Book::new("Broken");
        let mut btn = Object::new("o1", "b", Rect::new(0.0, 0.0, 80.0, 30.0), Kind::Button(Button { title: "Go".into(), font_family: None, font_size: None, color: None }));
        btn.bindings.push(Binding {
            on: Trigger::Tap,
            actions: vec![
                Action::Show { targets: vec![Target::Object("ghost".into()), Target::Tag("nope".into())], effect: Effect::default() },
                Action::GoToPage { page: "p999".into() },
            ],
        });
        b.pages[0].objects.push(btn);
        let c = codes(&validate(&b, None));
        assert_eq!(c.iter().filter(|c| **c == "bad-target").count(), 2, "{c:?}");
        assert!(c.contains(&"bad-page-ref"));
    }

    #[test]
    fn tags_resolve_through_the_master() {
        let mut b = Book::new("Tags");
        let mut shown = text("o2");
        shown.tags.push("card".into());
        b.masters.push(Master { id: "m1".into(), name: "M".into(), background: None, below: vec![shown], above: vec![] });
        b.default_master = Some("m1".into());
        let mut btn = text("o1");
        btn.bindings.push(Binding { on: Trigger::Tap, actions: vec![Action::Hide { targets: vec![Target::Tag("card".into())], effect: Effect::default() }] });
        b.pages[0].objects.push(btn);
        assert!(!codes(&validate(&b, None)).contains(&"bad-target"));
    }

    #[test]
    fn quiz_and_alt_rules() {
        let mut b = Book::new("Q");
        let quiz = Quiz {
            questions: vec![Question {
                id: "q1".into(),
                text: "?".into(),
                answers: vec![
                    Answer { id: "a1".into(), text: "x".into(), correct: false, feedback: String::new() },
                    Answer { id: "a2".into(), text: "y".into(), correct: false, feedback: String::new() },
                ],
                explanation: String::new(),
            }],
            ..Default::default()
        };
        b.pages[0].objects.push(Object::new("o1", "q", Rect::new(0.0, 0.0, 300.0, 300.0), Kind::Quiz(quiz)));
        b.pages[0].objects.push(Object::new("o2", "i", Rect::new(0.0, 0.0, 10.0, 10.0), Kind::Image(ImageBox::new(""))));
        let c = codes(&validate(&b, None));
        assert!(c.contains(&"quiz-no-correct"));
        assert!(c.contains(&"missing-alt"));
        assert!(c.contains(&"missing-asset"));
    }

    #[test]
    fn duplicate_ids_across_page_and_master() {
        let mut b = Book::new("Dup");
        b.masters.push(Master { id: "m1".into(), name: "M".into(), background: None, below: vec![text("o1")], above: vec![] });
        b.default_master = Some("m1".into());
        b.pages[0].objects.push(text("o1"));
        assert!(codes(&validate(&b, None)).contains(&"duplicate-id"));
    }
}
