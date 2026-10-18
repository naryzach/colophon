//! iBooks widgets -> Colophon objects.
//!
//! | iBooks widget | Colophon |
//! |---|---|
//! | gallery | gallery (items, captions, title) |
//! | review, multiple choice only | quiz |
//! | review with drag-the-label questions | one "slide" per question: quiz for multiple choice, tap-to-reveal labels for the rest, previous/next buttons |
//! | pop-over (viewport) | hidden card (group) shown by its trigger, tap the card to close |
//! | interactive image | the picture, a button per label, a hidden description card per label |
//! | frame (video) | media object with its title and caption |
//! | Keynote (`.kpf`) | a deck: one tagged group per slide (the slide drawn to a picture + transparent tap buttons); the cover picture if the slides cannot be drawn |

use super::text::{self, HtmlWriter, plain_text};
use super::{Doc, Importer, attr, el, find, geometry, viewbox};
use colophon_core::geom::{Color, Rect};
use colophon_core::*;
use roxmltree::Node;

fn wtype<'a>(n: Node<'a, '_>) -> &'a str {
    attr(n, "data-widget-object-type")
}

/// Descendants carrying `data-widget-object-type="kind"`, in document order, not descending into
/// another match.
fn parts<'a, 'i>(n: Node<'a, 'i>, kind: &str) -> Vec<Node<'a, 'i>> {
    n.descendants().filter(|d| d.is_element() && wtype(*d) == kind).collect()
}

fn fade() -> Effect {
    Effect { kind: EffectKind::Fade, duration_ms: 200 }
}

fn show(id: &str) -> Action {
    Action::Show { targets: vec![Target::Object(id.to_string())], effect: fade() }
}

fn hide_tag(tag: &str) -> Action {
    Action::Hide { targets: vec![Target::Tag(tag.to_string())], effect: Effect::default() }
}

fn show_tag(tag: &str) -> Action {
    Action::Show { targets: vec![Target::Tag(tag.to_string())], effect: Effect::default() }
}

/// `(x, y, w, h)` of a widget part from its `data-geometry`.
fn geo(n: Node) -> Option<Rect> {
    geometry(attr(n, "data-geometry")).map(|(w, h, x, y)| Rect::new(x, y, w, h))
}

impl Importer {
    pub(super) fn widget(&mut self, doc: &Doc, node: Node, frame: Rect, out: &mut Vec<Object>) {
        let kind = attr(node, "data-widget-type");
        let title = self.widget_title(doc, node);
        match kind {
            "gallery" => self.gallery(doc, node, frame, &title, out),
            "review" => self.review(doc, node, frame, &title, out),
            "viewport" => self.popover(doc, node, frame, out),
            "interactive-image" => self.interactive_image(doc, node, frame, &title, out),
            "keynote" => self.keynote(doc, node, frame, &title, out),
            "frame" => self.frame_widget(doc, node, frame, &title, out),
            other => {
                let o = self.placeholder(&format!("widget {other}"), &title, frame);
                out.push(o);
            }
        }
    }

    /// The text of the widget's own title shape ("HORIZONTAL WET BRAIN").
    fn widget_title(&self, doc: &Doc, node: Node) -> String {
        node.children()
            .find(|t| t.is_element() && wtype(*t) == "title" && attr(*t, "type") == "application/x-ibooks+shape")
            .and_then(|t| el(t, "div"))
            .map(|d| {
                let mut w = HtmlWriter::new(&doc.sheet, &self.links);
                w.para_styles = false;
                for p in d.children().filter(|c| c.is_element() && c.tag_name().name() == "p") {
                    w.write(p);
                }
                plain_text(&w.finish()).trim().to_string()
            })
            .unwrap_or_default()
    }

    /// The card a widget draws behind its content (`data-background-enabled`).
    fn card(&mut self, doc: &Doc, node: Node, frame: Rect, name: &str) -> Option<Object> {
        if attr(node, "data-background-enabled") != "yes" {
            return None;
        }
        let d = doc.sheet.classes_of(attr(node, "class"));
        let radius = attr(node, "data-corner-radius").parse().unwrap_or(0.0);
        let app = doc.appearance(&d, radius);
        if app.fill.is_none() && app.border.is_none() {
            return None;
        }
        let mut o = self.object(name.to_string(), frame, Kind::Shape(ShapeBox::default()));
        o.appearance = app;
        o.decorative = true;
        Some(o)
    }

    /// Paragraph HTML of a caption/answer shape without paragraph styling (the widget styles it).
    fn plain_html(&mut self, doc: &Doc, n: Node) -> String {
        let mut w = HtmlWriter::new(&doc.sheet, &self.links);
        w.para_styles = false;
        let mut count = 0;
        for p in n.descendants().filter(|c| c.is_element() && c.tag_name().name() == "p") {
            w.write(p);
            count += 1;
        }
        if count == 0 {
            w.write_children(n);
        }
        text::tidy(&w.finish())
    }

    // -------------------------------------------------------------------------------
    // gallery
    // -------------------------------------------------------------------------------

    fn gallery(&mut self, doc: &Doc, node: Node, frame: Rect, title: &str, out: &mut Vec<Object>) {
        let mut items = vec![];
        let mut caption_color = None;
        for item in parts(node, "gallery-item") {
            let Some(img) = find(item, "img") else { continue };
            let Some(src) = self.asset_href(attr(img, "src")) else { continue };
            let caption = parts(item, "caption").into_iter().next().map(|c| {
                if caption_color.is_none() {
                    caption_color = c.descendants().find(|p| p.is_element() && p.tag_name().name() == "p").and_then(|p| doc.sheet.classes_of(attr(p, "class")).get("color").and_then(text::css_color));
                }
                self.plain_html(doc, c)
            });
            items.push(GalleryItem { src, caption: caption.filter(|c| !text::is_blank(c)).unwrap_or_default(), alt: attr(img, "alt").trim().to_string() });
        }
        if items.is_empty() {
            let o = self.placeholder("gallery without pictures", title, frame);
            out.push(o);
            return;
        }
        let d = doc.sheet.classes_of(attr(node, "class"));
        let radius = attr(node, "data-corner-radius").parse().unwrap_or(0.0);
        let mut g = Gallery { items, title: title.to_string(), thumbnails: attr(node, "data-gallery-show-thumbs") == "yes", text_color: caption_color, ..Default::default() };
        g.fullscreen = true;
        let name = if title.is_empty() { "Gallery".to_string() } else { title.to_string() };
        let mut o = self.object(name, frame, Kind::Gallery(g));
        if attr(node, "data-background-enabled") == "yes" {
            o.appearance = doc.appearance(&d, radius);
        }
        out.push(o);
        self.report.converted("gallery");
    }

    // -------------------------------------------------------------------------------
    // pop-over
    // -------------------------------------------------------------------------------

    /// A pop-over: the card is hidden until its trigger (a picture wrapped in a note link) is tapped.
    fn popover(&mut self, doc: &Doc, node: Node, frame: Rect, out: &mut Vec<Object>) {
        let key = attr(node, "id").to_string();
        let card_id = self.popover_id(&key);
        self.popover_made.push(key.clone());
        let pad: f32 = attr(node, "data-content-padding").parse().unwrap_or(12.0);

        // background
        let bg = el(node, "svg");
        let mut app = Appearance::default();
        if let Some(rect) = bg.and_then(|s| find(s, "rect")) {
            app = doc.appearance(&doc.sheet.classes_of(attr(rect, "class")), 8.0);
        }
        if app.fill.is_none() {
            app.fill = Some(Color::rgb(255, 255, 255));
        }
        if app.border.is_none() {
            app.border = Some(Border { color: Color::rgba(0, 0, 0, 60), width: 1.0, style: BorderStyle::Solid });
        }
        if app.shadow.is_none() {
            app.shadow = Some(Shadow { color: Color::rgba(0, 0, 0, 90), dx: 0.0, dy: 3.0, blur: 12.0, spread: 0.0 });
        }
        app.radius = app.radius.max(8.0);

        let mut children: Vec<Object> = vec![];
        let local = Rect::new(0.0, 0.0, frame.w, frame.h);
        let mut bgo = self.object("Pop-over background", local, Kind::Shape(ShapeBox::default()));
        bgo.appearance = app;
        bgo.decorative = true;
        children.push(bgo);

        // content: text shapes and pictures in document order
        for n in node.children().filter(|c| c.is_element()) {
            match (n.tag_name().name(), attr(n, "type")) {
                ("object", "application/x-ibooks+shape") => {
                    let id = attr(n, "id");
                    let rule = doc.sheet.id(id);
                    let svg = el(n, "svg").and_then(viewbox);
                    let (w, h) = (rule.and_then(|r| r.len("width")).or(svg.map(|s| s.0)).unwrap_or(frame.w - 2.0 * pad), rule.and_then(|r| r.len("height")).or(svg.map(|s| s.1)).unwrap_or(frame.h - 2.0 * pad));
                    let (x, y) = (rule.and_then(|r| r.len("left")).unwrap_or(pad), rule.and_then(|r| r.len("top")).unwrap_or(pad));
                    let h = h.max(frame.h - y - pad);
                    let div = el(n, "div");
                    let html = div.map(|d| self.paragraphs(doc, d)).unwrap_or_default();
                    if !text::is_blank(&html) {
                        let mut t = TextBox::new(html);
                        t.scrollable = true;
                        let o = self.object("Pop-over text", Rect::new(x, y, w, h), Kind::Text(t));
                        children.push(o);
                    }
                }
                ("svg", _) if find(n, "image").is_some() => {
                    let id = attr(n, "id");
                    if id.ends_with("-background") {
                        continue;
                    }
                    let rule = doc.sheet.id(id);
                    let (w, h) = viewbox(n).unwrap_or((frame.w - 2.0 * pad, frame.h - 2.0 * pad));
                    let (x, y) = (rule.and_then(|r| r.len("left")).unwrap_or(pad), rule.and_then(|r| r.len("top")).unwrap_or(pad));
                    let mut tmp = vec![];
                    self.svg(doc, n, Rect::new(x, y, w, h), &mut tmp);
                    children.extend(tmp);
                }
                _ => {}
            }
        }
        let mut card = Object::new(card_id, "Pop-over", frame, Kind::Group(Group { children }));
        card.hidden = true;
        card.bindings.push(Binding { on: Trigger::Tap, actions: vec![Action::Hide { targets: vec![Target::This], effect: fade() }] });
        out.push(card);
        self.report.converted("pop-over -> hidden card");
    }

    // -------------------------------------------------------------------------------
    // review
    // -------------------------------------------------------------------------------

    fn review(&mut self, doc: &Doc, node: Node, frame: Rect, title: &str, out: &mut Vec<Object>) {
        let questions: Vec<Node> = node.children().filter(|c| c.is_element() && matches!(wtype(*c), "multiple-choice-question" | "associate-question")).collect();
        if questions.is_empty() {
            let o = self.placeholder("review without questions", title, frame);
            out.push(o);
            return;
        }
        let d = doc.sheet.classes_of(attr(node, "class"));
        let radius = attr(node, "data-corner-radius").parse().unwrap_or(0.0);
        let app = if attr(node, "data-background-enabled") == "yes" { doc.appearance(&d, radius) } else { Appearance::default() };

        if questions.iter().all(|q| wtype(*q) == "multiple-choice-question") {
            let quiz = self.quiz(doc, &questions, title);
            let mut o = self.object(if title.is_empty() { "Review".to_string() } else { title.to_string() }, frame, Kind::Quiz(quiz));
            o.appearance = app;
            out.push(o);
            self.report.converted("review (multiple choice) -> quiz");
            return;
        }
        self.review_deck(doc, &questions, frame, title, app, out);
    }

    fn quiz(&mut self, doc: &Doc, questions: &[Node], title: &str) -> Quiz {
        let mut qs = vec![];
        let mut answer_class: Option<String> = None;
        for q in questions.iter().filter(|q| wtype(**q) == "multiple-choice-question") {
            let qn = self.id("q");
            let text = parts(*q, "review-title").into_iter().next().map(|t| self.plain_html(doc, t)).unwrap_or_default();
            let mut answers = vec![];
            for (i, a) in parts(*q, "review-text").into_iter().enumerate() {
                if answer_class.is_none() {
                    answer_class = a.descendants().find(|p| p.is_element() && p.tag_name().name() == "p").map(|p| attr(p, "class").to_string());
                }
                let weight: f32 = attr(a, "data-review-answer-weight").parse().unwrap_or(0.0);
                answers.push(Answer { id: format!("{qn}a{}", i + 1), text: self.plain_html(doc, a), correct: weight > 0.0, feedback: String::new() });
            }
            if !answers.iter().any(|a| a.correct) {
                self.report.warn(format!("a review question without a marked correct answer was imported with its first answer marked correct: {}", plain_text(&text).chars().take(50).collect::<String>()));
                if let Some(a) = answers.first_mut() {
                    a.correct = true;
                }
            }
            qs.push(Question { id: qn, text, answers, explanation: String::new() });
        }
        let ad = answer_class.map(|c| doc.sheet.classes_of(&c)).unwrap_or_default();
        Quiz {
            title: title.to_string(),
            layout: QuizLayout::Paged,
            questions: qs,
            font_family: Some(ad.get("font-family").map(|f| text::font_stack(f, &self.links.fonts).split(',').next().unwrap_or("").trim_matches('"').to_string()).filter(|f| !f.is_empty()).unwrap_or_else(|| "Helvetica Neue".to_string())),
            font_size: text::font_size_of(&ad),
            text_color: ad.get("color").and_then(text::css_color),
            ..Default::default()
        }
    }

    /// A review that mixes question kinds: one slide per question with previous/next buttons.
    fn review_deck(&mut self, doc: &Doc, questions: &[Node], frame: Rect, title: &str, app: Appearance, out: &mut Vec<Object>) {
        let rid = self.id("rv");
        let n = questions.len();
        let tag = |i: usize| format!("{rid}-q{}", i + 1);
        let mut bg = self.object(if title.is_empty() { "Review".to_string() } else { format!("Review: {title}") }, frame, Kind::Shape(ShapeBox::default()));
        bg.appearance = app;
        bg.decorative = true;
        out.push(bg);
        if !title.is_empty() {
            let mut t = TextBox::new(format!("<p style=\"margin:0;font-size:18px;font-weight:bold;color:#333\">{}</p>", colophon_core::xhtml::escape_text(title)));
            t.selectable = false;
            let o = self.object("Review title", Rect::new(frame.x + 16.0, frame.y + 8.0, frame.w - 32.0, 26.0), Kind::Text(t));
            out.push(o);
        }
        for (i, q) in questions.iter().enumerate() {
            let slide_tag = tag(i);
            let start = out.len();
            match wtype(*q) {
                "multiple-choice-question" => {
                    let quiz = self.quiz(doc, std::slice::from_ref(q), "");
                    let r = Rect::new(frame.x + 12.0, frame.y + 40.0, frame.w - 24.0, frame.h - 100.0);
                    let o = self.object(format!("Question {}", i + 1), r, Kind::Quiz(quiz));
                    out.push(o);
                    self.report.converted("review question (multiple choice) -> quiz");
                }
                _ => self.associate_question(doc, *q, frame, out),
            }
            for o in &mut out[start..] {
                o.tags.push(slide_tag.clone());
                o.tags.push(format!("{rid}-all"));
                if i > 0 {
                    o.hidden = true;
                }
            }
        }
        // previous / next
        if n > 1 {
            for (dir, label, x) in [(-1i32, "‹ Previous", frame.x + 16.0), (1, "Next ›", frame.right() - 136.0)] {
                // Each slide gets its own pair of buttons (shown only with that slide), because an
                // action cannot ask which slide is showing.
                for i in 0..n {
                    let target = i as i32 + dir;
                    if target < 0 || target >= n as i32 {
                        continue;
                    }
                    let btn = Button { title: label.to_string(), font_family: None, font_size: Some(16.0), color: Some(Color::WHITE) };
                    let mut o = self.object(format!("{label} (slide {})", i + 1), Rect::new(x, frame.bottom() - 48.0, 120.0, 36.0), Kind::Button(btn));
                    o.appearance.fill = Some(Color::rgb(0x44, 0x44, 0x44));
                    o.appearance.radius = 6.0;
                    o.tags.push(tag(i));
                    o.tags.push(format!("{rid}-all"));
                    if i > 0 {
                        o.hidden = true;
                    }
                    o.bindings.push(Binding { on: Trigger::Tap, actions: vec![hide_tag(&format!("{rid}-all")), show_tag(&tag(target as usize))] });
                    out.push(o);
                }
            }
        }
        self.report.converted("review with drag-the-label questions -> slides");
    }

    /// "Drag the labels to the structures": interactive drag-and-drop quiz with targets, draggable cards, and reset.
    fn associate_question(&mut self, doc: &Doc, q: Node, frame: Rect, out: &mut Vec<Object>) {
        let qid = self.id("dd");
        // question text
        if let Some(t) = parts(q, "review-title").into_iter().next() {
            let r = geo(t).unwrap_or(Rect::new(26.0, 40.0, frame.w - 52.0, 40.0));
            let html = self.plain_html(doc, t);
            let mut tb = TextBox::new(html);
            tb.font_size = Some(16.0);
            let o = self.object("Question", Rect::new(frame.x + r.x, frame.y + r.y.min(frame.h - 60.0), r.w, r.h.max(24.0)), Kind::Text(tb));
            out.push(o);
        }
        let Some(img) = q.children().find(|c| c.is_element() && c.tag_name().name() == "img") else {
            let o = self.placeholder("drag-the-label question without a picture", "", frame);
            out.push(o);
            return;
        };
        let area = geometry(attr(img, "data-review-question-drop-area-geometry")).map(|(w, h, x, y)| Rect::new(x, y, w, h)).unwrap_or(Rect::new(26.0, 127.0, attr(img, "width").parse().unwrap_or(400.0), attr(img, "height").parse().unwrap_or(300.0)));
        let Some(src) = self.asset_href(attr(img, "src")) else { return };
        let img_rect = Rect::new(frame.x + area.x, frame.y + area.y, area.w, area.h);
        let mut io = self.object("Practice picture", img_rect, Kind::Image(ImageBox { fit: Fit::Fill, ..ImageBox::new(src) }));
        io.alt = "Practice picture: drag the labels to the corresponding drop targets".into();
        out.push(io);

        let mut items = Vec::new();
        for (k, label) in q.children().filter(|c| c.is_element() && wtype(*c) == "review-text").enumerate() {
            let text = self.plain_html(doc, label);
            let region = attr(label, "data-review-target-region");
            let pts = super::path_points(region);
            let Some(bb) = super::bbox(&pts) else { continue };
            items.push((k, text, bb));
        }

        if items.is_empty() {
            return;
        }

        // 1. Drop targets on the picture
        for (k, _text, bb) in &items {
            let match_tag = format!("{qid}-match-{k}");
            let target_rect = Rect::new(img_rect.x + bb.x, img_rect.y + bb.y, bb.w.max(28.0), bb.h.max(28.0));
            let mut target_obj = Object::new(self.id("o"), format!("Target {}", k + 1), target_rect, Kind::Shape(ShapeBox::default()));
            target_obj.appearance.fill = Some(Color::rgba(0x01, 0xa4, 0xbd, 30));
            target_obj.appearance.border = Some(Border { color: Color::rgb(0x01, 0xa4, 0xbd), width: 2.0, style: BorderStyle::Dashed });
            target_obj.appearance.radius = 6.0;
            target_obj.class = "cl-drop-target".into();
            target_obj.tags.push(match_tag);
            target_obj.alt = format!("Drop target {}", k + 1);
            out.push(target_obj);
        }

        // 2. Setup the Answer Bank container
        let n = items.len();
        let card_h = 34.0f32;
        let gap = 8.0f32;
        let header_h = 32.0f32;
        let reset_h = 34.0f32;
        let right_space = frame.right() - img_rect.right();

        let (bank_x, bank_y, bank_w, bank_h, two_col) = if right_space >= 180.0 {
            let bw = (right_space - 24.0).clamp(180.0, 260.0);
            let bh = (header_h + n as f32 * (card_h + gap) + reset_h + 16.0).max(img_rect.h.min(420.0));
            (img_rect.right() + 16.0, img_rect.y, bw, bh, false)
        } else {
            let bw = img_rect.w;
            let cols = if n > 4 { 2 } else { 1 };
            let rows = (n + cols - 1) / cols;
            let bh = header_h + rows as f32 * (card_h + gap) + reset_h + 16.0;
            (img_rect.x, img_rect.bottom() + 14.0, bw, bh, cols > 1)
        };

        // Bank background container shape
        let mut bank_bg = Object::new(self.id("o"), "Option Bank Container", Rect::new(bank_x, bank_y, bank_w, bank_h), Kind::Shape(ShapeBox::default()));
        bank_bg.appearance.fill = Some(Color::rgb(0xf6, 0xf8, 0xfa));
        bank_bg.appearance.border = Some(Border { color: Color::rgb(0xd0, 0xd7, 0xde), width: 1.5, style: BorderStyle::Solid });
        bank_bg.appearance.radius = 8.0;
        bank_bg.appearance.shadow = Some(Shadow { color: Color::rgba(0, 0, 0, 15), dx: 0.0, dy: 1.0, blur: 4.0, spread: 0.0 });
        bank_bg.alt = "Answer Option Bank".into();
        out.push(bank_bg);

        // Bank header label
        let header_html = "<div style=\"font-weight:700;font-size:12px;color:#57606a;letter-spacing:0.8px;text-align:center;text-transform:uppercase;\">Option Bank</div>".to_string();
        let mut header_tb = TextBox::new(header_html);
        header_tb.selectable = false;
        let header_obj = Object::new(self.id("o"), "Option Bank Header", Rect::new(bank_x, bank_y + 8.0, bank_w, 20.0), Kind::Text(header_tb));
        out.push(header_obj);

        // 3. Shuffled slot assignments for the draggable cards
        let mut slots: Vec<usize> = (0..n).collect();
        if n > 1 {
            // Deterministic pseudo-random shuffle so slots are mixed and not identical to target numbers
            let mut seed = (n * 37 + 17) as u64;
            for i in (1..n).rev() {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let j = (seed >> 33) as usize % (i + 1);
                slots.swap(i, j);
            }
            if slots[0] == 0 {
                slots.swap(0, 1);
            }
        }

        // 4. Draggable cards in their bank slots
        for (idx, (k, text, _bb)) in items.iter().enumerate() {
            let slot = slots[idx];
            let match_tag = format!("{qid}-match-{k}");

            let (card_x, card_y, card_w) = if two_col {
                let col = slot % 2;
                let row = slot / 2;
                let cw = (bank_w - 32.0) / 2.0;
                let cx = bank_x + 12.0 + col as f32 * (cw + 8.0);
                let cy = bank_y + header_h + 4.0 + row as f32 * (card_h + gap);
                (cx, cy, cw)
            } else {
                let cw = bank_w - 24.0;
                let cx = bank_x + 12.0;
                let cy = bank_y + header_h + 4.0 + slot as f32 * (card_h + gap);
                (cx, cy, cw)
            };

            let card_rect = Rect::new(card_x, card_y, card_w, card_h);

            let mut t = TextBox::new(text.clone());
            t.font_size = Some(14.0);
            t.color = Some(Color::rgb(0x22, 0x22, 0x22));
            t.padding = 6.0;
            t.valign = VAlign::Middle;
            t.selectable = false;

            let mut drag_obj = Object::new(self.id("o"), format!("Option {}", idx + 1), card_rect, Kind::Text(t));
            drag_obj.appearance.fill = Some(Color::WHITE);
            drag_obj.appearance.border = Some(Border { color: Color::rgb(0xb0, 0xb0, 0xb0), width: 1.5, style: BorderStyle::Solid });
            drag_obj.appearance.shadow = Some(Shadow { color: Color::rgba(0, 0, 0, 35), dx: 0.0, dy: 2.0, blur: 6.0, spread: 0.0 });
            drag_obj.appearance.radius = 6.0;
            drag_obj.class = "cl-draggable".into();
            drag_obj.tags.push(match_tag);
            out.push(drag_obj);
        }

        // 5. Reset button
        let max_cards_y = if two_col {
            let rows = (n + 1) / 2;
            bank_y + header_h + 4.0 + rows as f32 * (card_h + gap)
        } else {
            bank_y + header_h + 4.0 + n as f32 * (card_h + gap)
        };
        let reset_w = 110.0f32;
        let reset_rect = Rect::new(bank_x + (bank_w - reset_w) / 2.0, max_cards_y + 6.0, reset_w, 28.0);
        let btn = Button { title: "↺ Reset".into(), font_family: None, font_size: Some(13.0), color: Some(Color::rgb(0x44, 0x44, 0x44)) };
        let mut reset_obj = Object::new(self.id("o"), "Reset labels".to_string(), reset_rect, Kind::Button(btn));
        reset_obj.appearance.fill = Some(Color::rgb(0xee, 0xee, 0xee));
        reset_obj.appearance.border = Some(Border { color: Color::rgb(0xcc, 0xcc, 0xcc), width: 1.0, style: BorderStyle::Solid });
        reset_obj.appearance.radius = 6.0;
        reset_obj.class = "cl-dd-reset".into();
        reset_obj.tags.push(format!("{qid}-reset"));
        out.push(reset_obj);

        self.report.converted("drag-the-label question -> interactive drag-and-drop quiz with option bank");
    }

    // -------------------------------------------------------------------------------
    // interactive image
    // -------------------------------------------------------------------------------

    fn interactive_image(&mut self, doc: &Doc, node: Node, frame: Rect, title: &str, out: &mut Vec<Object>) {
        if let Some(c) = self.card(doc, node, frame, "Interactive image background") {
            out.push(c);
        }
        // The widget's own `title` attribute holds the instructions ("Click labels for a description ...").
        let instructions = attr(node, "title").trim().to_string();
        let title = if title.is_empty() { instructions.as_str() } else { title };
        let stage = geometry(attr(node, "data-stage-geometry")).map(|(w, h, x, y)| Rect::new(frame.x + x, frame.y + y, w, h)).unwrap_or(frame);
        let panel: f32 = attr(node, "data-interactive-image-description-width").trim_end_matches("pt").parse().unwrap_or(200.0);
        let panel_left = attr(node, "data-interactive-image-description-position") != "right";
        let Some(view) = parts(node, "interactive-image-view").into_iter().next() else {
            let o = self.placeholder("interactive image", title, frame);
            out.push(o);
            return;
        };
        let Some(svg) = view.children().find(|c| c.is_element() && c.tag_name().name() == "svg") else { return };
        let Some(image) = find(svg, "image") else { return };
        let Some(src) = self.asset_href(image.attribute(("http://www.w3.org/1999/xlink", "href")).or_else(|| image.attribute("href")).unwrap_or("")) else { return };
        let (iw, ih) = viewbox(svg).unwrap_or((1.0, 1.0));

        let callouts: Vec<Node> = view.children().filter(|c| c.is_element() && wtype(*c) == "interactive-image-callout").collect();
        let card_h = 150.0f32.min(stage.h * 0.3);
        let area = Rect::new(if panel_left { stage.x + panel + 10.0 } else { stage.x }, stage.y, (stage.w - panel - 10.0).max(100.0), (stage.h - card_h - 10.0).max(100.0));
        let s = (area.w / iw).min(area.h / ih);
        let img_rect = Rect::new(area.x + (area.w - iw * s) / 2.0, area.y + (area.h - ih * s) / 2.0, iw * s, ih * s);
        let mut io = self.object("Interactive picture", img_rect, Kind::Image(ImageBox { fit: Fit::Fill, ..ImageBox::new(src) }));
        io.alt = title.to_string();
        out.push(io);

        // One button per label down the side panel; each shows its description under the picture.
        let group_tag = format!("{}-cards", self.id("ii"));
        let desc_rect = Rect::new(area.x, area.bottom() + 10.0, area.w, card_h);
        let panel_x = if panel_left { stage.x } else { stage.right() - panel };
        let n = callouts.len().max(1) as f32;
        let gap = 8.0;
        let btn_h = ((stage.h - gap * (n - 1.0)) / n).clamp(24.0, 38.0);
        for (i, c) in callouts.iter().enumerate() {
            let ctitle = attr(*c, "title").to_string();
            let body = parts(*c, "caption").into_iter().find(|p| attr(*p, "type") == "application/x-ibooks+shape").and_then(|s| el(s, "div")).map(|d| self.paragraphs(doc, d)).unwrap_or_default();
            let card_id = self.id("o");
            let html = format!("<p style=\"margin:0 0 6px 0;font-size:16px;font-weight:bold;color:#333\">{}</p>{}", colophon_core::xhtml::escape_text(&ctitle), body);
            let mut t = TextBox::new(html);
            t.scrollable = true;
            t.padding = 10.0;
            let mut card = Object::new(card_id.clone(), format!("Description: {ctitle}"), desc_rect, Kind::Text(t));
            card.hidden = true;
            card.tags.push(group_tag.clone());
            card.appearance.fill = Some(Color::rgba(255, 255, 255, 240));
            card.appearance.border = Some(Border { color: Color::rgba(0, 0, 0, 40), width: 1.0, style: BorderStyle::Solid });
            card.appearance.radius = 6.0;
            let mut label = TextBox::new(format!("<p style=\"margin:0;font-size:13px;font-weight:bold;color:#222;text-align:center\">{}</p>", colophon_core::xhtml::escape_text(&ctitle)));
            label.valign = VAlign::Middle;
            label.selectable = false;
            let r = Rect::new(panel_x, stage.y + i as f32 * (btn_h + gap), panel, btn_h);
            let mut bo = self.object(format!("Label: {ctitle}"), r, Kind::Text(label));
            bo.appearance.fill = Some(Color::rgba(255, 255, 255, 235));
            bo.appearance.border = Some(Border { color: Color::rgba(0, 0, 0, 70), width: 1.0, style: BorderStyle::Solid });
            bo.appearance.radius = 8.0;
            bo.appearance.shadow = Some(Shadow { color: Color::rgba(0, 0, 0, 90), dx: 0.0, dy: 1.0, blur: 3.0, spread: 0.0 });
            bo.alt = ctitle.clone();
            bo.bindings.push(Binding { on: Trigger::Tap, actions: vec![hide_tag(&group_tag), show(&card_id)] });
            out.push(bo);
            out.push(card);
        }
        if !title.is_empty() {
            let mut t = TextBox::new(format!("<p style=\"margin:0;font-size:13px;color:#555\">{}</p>", colophon_core::xhtml::escape_text(title)));
            t.selectable = false;
            let o = self.object("Instructions", Rect::new(frame.x + 10.0, frame.y + 4.0, frame.w - 20.0, 30.0), Kind::Text(t));
            out.push(o);
        }
        self.report.converted(format!("interactive image -> picture + {} label buttons", callouts.len()));
        self.report.warn("interactive image: the original labels sat on the picture with leader lines; they were imported as a list of buttons beside it (drag them onto the structures in the editor)".to_string());
    }

    // -------------------------------------------------------------------------------
    // Keynote and frames
    // -------------------------------------------------------------------------------

    fn keynote(&mut self, doc: &Doc, node: Node, frame: Rect, title: &str, out: &mut Vec<Object>) {
        if let Some(c) = self.card(doc, node, frame, "Keynote background") {
            out.push(c);
        }
        let stage = geometry(attr(node, "data-stage-geometry")).map(|(w, h, x, y)| Rect::new(frame.x + x, frame.y + y, w, h)).unwrap_or(frame);
        let bundle = super::pack::resolve(&self.base.clone(), attr(node, "data-bundle-path"));
        let name = bundle.rsplit('/').next().unwrap_or("deck").trim_end_matches(".kpf").to_string();
        // The deck: every slide drawn to a picture, tap rectangles as buttons. If the slides cannot be
        // drawn, the cover picture stands in for the whole widget.
        if let Err(why) = self.keynote_deck(&bundle, &name, title, stage, out) {
            let (slides, taps) = super::keynote::load(&mut self.pack, &bundle).map(|d| (d.slides.len(), d.slides.iter().map(|s| s.taps.len()).sum::<usize>())).unwrap_or((0, 0));
            let poster = format!("{bundle}/thumbnail.jpeg");
            match self.asset(&poster) {
                Some(src) => {
                    let mut i = ImageBox::new(src);
                    i.fit = Fit::Contain;
                    let mut io = self.object(format!("Keynote cover: {name}"), stage, Kind::Image(i));
                    io.alt = if title.is_empty() { format!("{name} (interactive Keynote presentation, not imported)") } else { title.to_string() };
                    out.push(io);
                }
                None => {
                    let o = self.placeholder("Keynote widget", &name, stage);
                    out.push(o);
                    return;
                }
            }
            self.report.unsupported(format!("Keynote widget (interactive slides): {name}, {slides} slides, {taps} tap targets"));
            self.report.warn(format!("Keynote widget “{name}” ({slides} slides, {taps} tap targets) was imported as its cover picture only: its slides could not be drawn ({why}); rebuild it as a deck of tagged objects or re-import it from the original presentation"));
        }
        // widget title and caption
        for (kind, label) in [("title", "Title"), ("caption", "Caption")] {
            for s in parts(node, kind).into_iter().filter(|p| attr(*p, "type") == "application/x-ibooks+shape") {
                let html = el(s, "div").map(|d| self.paragraphs(doc, d)).unwrap_or_default();
                if text::is_blank(&html) {
                    continue;
                }
                let rule = doc.sheet.id(attr(s, "id"));
                let r = Rect::new(frame.x + rule.and_then(|r| r.len("left")).unwrap_or(10.0), frame.y + rule.and_then(|r| r.len("top")).unwrap_or(if kind == "title" { 8.0 } else { frame.h - 26.0 }), rule.and_then(|r| r.len("width")).unwrap_or(frame.w - 20.0), rule.and_then(|r| r.len("height")).unwrap_or(20.0));
                let o = self.object(label, r, Kind::Text(TextBox::new(html)));
                out.push(o);
            }
        }
    }

    fn frame_widget(&mut self, doc: &Doc, node: Node, frame: Rect, title: &str, out: &mut Vec<Object>) {
        if let Some(c) = self.card(doc, node, frame, "Frame background") {
            out.push(c);
        }
        let stage = geometry(attr(node, "data-stage-geometry")).map(|(w, h, x, y)| Rect::new(frame.x + x, frame.y + y, w, h)).unwrap_or(frame);
        let mut placed = false;
        if let Some(v) = find(node, "video") {
            if let Some(src) = self.asset_href(attr(v, "src")) {
                let w: f32 = attr(v, "width").parse().unwrap_or(stage.w);
                let h: f32 = attr(v, "height").parse().unwrap_or(stage.h);
                let r = Rect::new(stage.x, stage.y + (stage.h - h).max(0.0) / 2.0, w.min(stage.w), h.min(stage.h));
                let name = if title.is_empty() { "Video".to_string() } else { title.to_string() };
                let o = self.object(name, r, Kind::Media(Media { media: MediaKind::Video, src, poster: None, controls: true, autoplay: false, looping: v.attribute("loop").is_some(), muted: false }));
                out.push(o);
                placed = true;
                self.report.converted("frame (video) -> media");
            }
        }
        if !placed {
            let o = self.placeholder("frame widget", title, frame);
            out.push(o);
            return;
        }
        for (kind, label) in [("title", "Title"), ("caption", "Caption")] {
            for s in parts(node, kind).into_iter().filter(|p| attr(*p, "type") == "application/x-ibooks+shape") {
                let html = el(s, "div").map(|d| self.paragraphs(doc, d)).unwrap_or_default();
                if text::is_blank(&html) {
                    continue;
                }
                let rule = doc.sheet.id(attr(s, "id"));
                let r = Rect::new(frame.x + rule.and_then(|r| r.len("left")).unwrap_or(10.0), frame.y + rule.and_then(|r| r.len("top")).unwrap_or(if kind == "title" { 8.0 } else { frame.h - 50.0 }), rule.and_then(|r| r.len("width")).unwrap_or(frame.w - 20.0), rule.and_then(|r| r.len("height")).unwrap_or(40.0));
                let o = self.object(label, r, Kind::Text(TextBox::new(html)));
                out.push(o);
            }
        }
    }
}
