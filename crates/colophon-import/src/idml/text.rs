//! Stories: `Stories/Story_*.xml` turned into styled paragraphs, and those paragraphs into
//! inline-styled HTML.
//!
//! A story is a flat run of text with paragraph and character formatting. IDML nests it as
//! `ParagraphStyleRange > CharacterStyleRange > Content`, with `<Br/>` ending each paragraph.
//! Styles are resolved through their `BasedOn` chains and baked into `style` attributes: each
//! `<p>` carries its paragraph layout plus the character formatting of its paragraph style, and
//! a run only gets a `<span style>` for what differs from that.

use super::color::Paint;
use super::styles::{Props, props_of};
use super::{Shared, State, items};
use colophon_core::geom::fmt_num;
use colophon_core::xhtml::{escape_attr, escape_text};
use roxmltree::Node;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    Url(String),
    /// Self of an IDML page.
    Page(String),
    /// Self of a text destination (an anchor inside a story).
    Dest(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text { text: String, css: String },
    LineBreak,
    PageNumber { css: String },
    /// Already-rendered inline HTML (anchored pictures).
    Raw(String),
    LinkStart(LinkTarget),
    LinkEnd,
    /// A text destination: produces no output but ties the anchor to the page it lands on.
    Dest(String),
    /// Footnote reference: index into `Story::footnotes`.
    Footnote(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brk {
    Column,
    Frame,
    Page,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Para {
    pub tag: &'static str,
    /// `text-align` (and `text-align-last`) declarations.
    pub align: String,
    /// Layout in px.
    pub before: f64,
    pub after: f64,
    pub left: f64,
    pub right: f64,
    pub first: f64,
    /// Rules above/below the paragraph, as borders (already `;`-terminated).
    pub rule_css: String,
    /// Character formatting shared by the whole paragraph (already `;`-terminated).
    pub char_css: String,
    pub inlines: Vec<Inline>,
    /// Bullet or number text and the width reserved for it.
    pub marker: Option<(String, f64)>,
    /// Font size and line height in px (for the flow estimate).
    pub size: f64,
    pub leading: f64,
    pub break_before: Option<Brk>,
    pub break_after: Option<Brk>,
    /// The tail of a paragraph that continues from the previous frame.
    pub continued: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Para(Para),
    Html { html: String, height: f64 },
}

#[derive(Debug, Default)]
pub struct Story {
    pub blocks: Vec<Block>,
    pub footnotes: Vec<Vec<Para>>,
}

// ---------------------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------------------

type Css = BTreeMap<&'static str, String>;

fn num(p: &Props, key: &str) -> Option<f64> {
    p.get(key).and_then(|v| v.trim().parse::<f64>().ok())
}

fn flag(p: &Props, key: &str) -> bool {
    p.get(key).is_some_and(|v| v == "true")
}

/// Values a CSS reader assumes anyway; left out of the paragraph baseline to keep markup short.
fn css_default(prop: &str, val: &str) -> bool {
    matches!((prop, val), ("font-weight", "400") | ("font-style", "normal") | ("text-transform", "none") | ("font-variant", "normal") | ("text-decoration", "none") | ("vertical-align", "baseline") | ("letter-spacing", "0"))
}

fn css_string(c: &Css, keep_defaults: bool) -> String {
    c.iter().filter(|(k, v)| keep_defaults || !css_default(k, v)).map(|(k, v)| format!("{k}:{v};")).collect()
}

fn css_family(name: &str) -> String {
    let l = name.to_ascii_lowercase();
    let generic = if ["mono", "courier", "consolas", "menlo", "code"].iter().any(|k| l.contains(k)) {
        "monospace"
    } else if ["sans", "arial", "helvetica", "myriad", "verdana", "calibri", "segoe", "gotham", "futura", "frutiger", "univers", "avenir", "roboto", "lato", "tahoma", "trebuchet", "gill", "optima", "din"].iter().any(|k| l.contains(k)) {
        "sans-serif"
    } else {
        "serif"
    };
    let q = name.replace(['\'', '"', ';', '<', '>'], "");
    format!("'{q}',{generic}")
}

fn ucs_char(code: &str) -> Option<char> {
    code.trim().parse::<u32>().ok().and_then(char::from_u32)
}

fn roman(mut n: u32, upper: bool) -> String {
    let t = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
    let mut s = String::new();
    for (v, r) in t {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    if upper { s.to_ascii_uppercase() } else { s }
}

fn alpha(n: u32, upper: bool) -> String {
    let mut n = n.max(1) - 1;
    let mut s = String::new();
    loop {
        s.insert(0, (b'a' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    if upper { s.to_ascii_uppercase() } else { s }
}

fn number_text(n: u32, format: &str) -> String {
    let f = format.trim();
    if f.starts_with('a') {
        alpha(n, false)
    } else if f.starts_with('A') {
        alpha(n, true)
    } else if f.starts_with("i,") || f.starts_with("i ") {
        roman(n, false)
    } else if f.starts_with("I,") || f.starts_with("I ") {
        roman(n, true)
    } else {
        n.to_string()
    }
}

/// Maps a paragraph style name like `Heading 2` to an HTML heading level.
fn heading_level(name: &str) -> Option<u8> {
    let l = name.to_ascii_lowercase();
    let l = l.trim_start_matches("$id/").trim();
    let rest = l.strip_prefix("heading").or_else(|| l.strip_prefix("head")).or_else(|| l.strip_prefix('h'))?;
    let digits: String = rest.trim_start_matches([' ', '_', '-']).chars().take_while(char::is_ascii_digit).collect();
    let tail = rest.trim_start_matches([' ', '_', '-']).trim_start_matches(|c: char| c.is_ascii_digit());
    let n: u8 = digits.parse().ok()?;
    ((1..=6).contains(&n) && (tail.is_empty() || tail.starts_with([' ', '_', '-']))).then_some(n)
}

struct Walk<'a> {
    sh: &'a Shared,
    st: &'a mut State,
    story: Story,
    cur: Option<Para>,
    pf: Props,
    pstyle: String,
    /// Character formatting of the current paragraph (baseline for run diffs).
    base: Css,
    /// Number of the last numbered paragraph, when the previous paragraph was numbered.
    numbered: Option<u32>,
    open_links: usize,
    pending_break_after: Option<Brk>,
}

pub fn parse_story(sh: &Shared, st: &mut State, root: Node) -> Story {
    let mut w = Walk::new(sh, st);
    let story = root.children().find(|c| c.is_element() && c.tag_name().name() == "Story").unwrap_or(root);
    for c in story.children().filter(|c| c.is_element()) {
        w.walk(c, &Props::new());
    }
    w.flush();
    w.story
}

impl<'a> Walk<'a> {
    fn new(sh: &'a Shared, st: &'a mut State) -> Self {
        Walk { sh, st, story: Story::default(), cur: None, pf: Props::new(), pstyle: String::new(), base: Css::new(), numbered: None, open_links: 0, pending_break_after: None }
    }

    fn walk(&mut self, n: Node, cf: &Props) {
        match n.tag_name().name() {
            "ParagraphStyleRange" => self.psr(n),
            "CharacterStyleRange" => {
                let id = n.attribute("AppliedCharacterStyle").unwrap_or("");
                let mut c = self.pf.clone();
                c.extend(self.sh.styles.chr(id));
                let local = props_of(n);
                c.extend(local.iter().map(|(k, v)| (k.clone(), v.clone())));
                if let Some(b) = n.attribute("ParagraphBreakType") {
                    self.pending_break_after = match b {
                        "NextColumn" => Some(Brk::Column),
                        "NextFrame" => Some(Brk::Frame),
                        "NextPage" | "NextOddPage" | "NextEvenPage" => Some(Brk::Page),
                        _ => None,
                    };
                }
                for ch in n.children() {
                    self.inline(ch, &c);
                }
            }
            "XMLElement" | "Change" | "Story" => {
                for ch in n.children().filter(|c| c.is_element()) {
                    self.walk(ch, cf);
                }
            }
            "Properties" | "StoryPreference" | "InCopyExportOption" | "Note" | "HiddenText" | "EndnoteRange" => {}
            _ => self.inline(n, cf),
        }
    }

    fn psr(&mut self, n: Node) {
        self.flush();
        let id = n.attribute("AppliedParagraphStyle").unwrap_or("");
        let mut pf = defaults();
        pf.extend(self.sh.styles.para(id));
        for (k, v) in props_of(n) {
            pf.insert(k, v);
        }
        self.pf = pf;
        self.pstyle = id.to_string();
        for ch in n.children() {
            if ch.is_element() {
                let base = self.pf.clone();
                self.walk(ch, &base);
            }
        }
        self.flush();
    }

    fn inline(&mut self, n: Node, cf: &Props) {
        if n.is_pi() {
            self.pi(n, cf);
            return;
        }
        if !n.is_element() {
            return;
        }
        match n.tag_name().name() {
            "Content" => self.content(n, cf),
            "Br" => {
                self.ensure_para();
                self.end_para();
            }
            "HyperlinkTextSource" | "CrossReferenceSource" => {
                let target = n.attribute("Self").and_then(|s| self.sh.links.get(s)).cloned();
                let mut c = cf.clone();
                if let Some(id) = n.attribute("AppliedCharacterStyle").filter(|s| *s != "n") {
                    c.extend(self.sh.styles.chr(id));
                }
                if let Some(t) = &target {
                    self.ensure_para();
                    self.push(Inline::LinkStart(t.clone()));
                    self.open_links += 1;
                }
                for ch in n.children() {
                    if ch.is_element() && ch.tag_name().name() == "CharacterStyleRange" {
                        self.walk(ch, &c);
                    } else {
                        self.inline(ch, &c);
                    }
                }
                if target.is_some() {
                    self.push(Inline::LinkEnd);
                    self.open_links -= 1;
                }
            }
            "HyperlinkTextDestination" | "ParagraphDestination" => {
                if let Some(id) = n.attribute("Self") {
                    self.ensure_para();
                    self.push(Inline::Dest(id.to_string()));
                }
            }
            "TextVariableInstance" => {
                if let Some(t) = n.attribute("ResultText") {
                    self.text(t, cf);
                }
            }
            "Table" => self.table(n),
            "Footnote" => self.footnote(n, cf),
            "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "Group" | "TextFrame" => {
                self.ensure_para();
                match items::inline_object(self.sh, self.st, n) {
                    Some(html) => self.push(Inline::Raw(html)),
                    None => {
                        let what = format!("anchored {}", n.tag_name().name());
                        *self.st.report.unsupported.entry(what.clone()).or_default() += 1;
                        self.st.warn(format!("{what} objects inside text are not converted"));
                    }
                }
            }
            "XMLElement" | "Change" | "ParagraphStyleRange" | "CharacterStyleRange" => self.walk(n, cf),
            "Properties" | "Note" | "HiddenText" | "PageReference" | "Label" | "KeyValuePair" => {}
            other => {
                // Unknown wrapper: look inside, but say so once.
                self.st.warn(format!("story element <{other}> is not understood; its text, if any, was kept"));
                for ch in n.children() {
                    self.inline(ch, cf);
                }
            }
        }
    }

    fn content(&mut self, n: Node, cf: &Props) {
        for part in n.children() {
            if part.is_text() {
                if let Some(t) = part.text() {
                    self.text(t, cf);
                }
            } else if part.is_pi() {
                self.pi(part, cf);
            }
        }
    }

    /// `<?ACE 18?>` is the current-page-number marker, `<?ACE 19?>` the section marker.
    fn pi(&mut self, n: Node, cf: &Props) {
        let Some(pi) = n.pi() else { return };
        if pi.target != "ACE" {
            return;
        }
        match pi.value.map(str::trim) {
            Some("18") => {
                self.ensure_para();
                let css = self.run_css(cf);
                self.push(Inline::PageNumber { css });
            }
            Some("19") => {
                let m = self.sh.section_marker.clone();
                self.text(&m, cf);
            }
            _ => {}
        }
    }

    fn text(&mut self, raw: &str, cf: &Props) {
        let mut buf = String::new();
        let mut parts: Vec<Option<String>> = vec![];
        for ch in raw.chars() {
            match ch {
                '\u{2028}' => {
                    if !buf.is_empty() {
                        parts.push(Some(std::mem::take(&mut buf)));
                    }
                    parts.push(None);
                }
                '\t' => buf.push('\u{2003}'),
                '\u{feff}' => {}
                c if (c as u32) < 0x20 => {}
                c => buf.push(c),
            }
        }
        if !buf.is_empty() {
            parts.push(Some(buf));
        }
        if parts.is_empty() {
            return;
        }
        self.ensure_para();
        let css = self.run_css(cf);
        for p in parts {
            match p {
                Some(text) => self.push(Inline::Text { text, css: css.clone() }),
                None => self.push(Inline::LineBreak),
            }
        }
    }

    fn push(&mut self, i: Inline) {
        if let Some(p) = self.cur.as_mut() {
            p.inlines.push(i);
        }
    }

    // -- paragraphs --

    fn ensure_para(&mut self) {
        if self.cur.is_some() {
            return;
        }
        let k = self.sh.k;
        let pf = &self.pf.clone();
        let size_pt = num(pf, "PointSize").unwrap_or(12.0);
        let name = self.sh.styles.para_name(&self.pstyle);
        let tag = heading_level(&name).map_or("p", |l| ["h1", "h2", "h3", "h4", "h5", "h6"][usize::from(l) - 1]);
        let base = self.char_css(pf);
        let leading = match num(pf, "Leading") {
            Some(l) if l > 0.0 => l * k,
            _ => size_pt * k * num(pf, "AutoLeading").unwrap_or(120.0) / 100.0,
        };
        let just = pf.get("Justification").map_or("LeftAlign", String::as_str);
        let align = match just {
            "CenterAlign" => "text-align:center;",
            "RightAlign" => "text-align:right;",
            "FullyJustified" => "text-align:justify;",
            "LeftJustified" => "text-align:justify;text-align-last:left;",
            "CenterJustified" => "text-align:justify;text-align-last:center;",
            "RightJustified" => "text-align:justify;text-align-last:right;",
            _ => "text-align:left;",
        };
        let first = num(pf, "FirstLineIndent").unwrap_or(0.0) * k;
        let rule_css = self.rules(pf, &base, size_pt * k, leading, just);
        let (marker, numbered) = self.marker(first, size_pt * k);
        self.numbered = numbered;
        let break_before = match pf.get("StartParagraph").map(String::as_str) {
            Some("NextColumn") => Some(Brk::Column),
            Some("NextFrame") => Some(Brk::Frame),
            Some("NextPage" | "NextOddPage" | "NextEvenPage") => Some(Brk::Page),
            _ => None,
        };
        let para = Para {
            tag,
            align: align.to_string(),
            before: num(pf, "SpaceBefore").unwrap_or(0.0) * k,
            after: num(pf, "SpaceAfter").unwrap_or(0.0) * k,
            left: num(pf, "LeftIndent").unwrap_or(0.0) * k,
            right: num(pf, "RightIndent").unwrap_or(0.0) * k,
            first,
            rule_css,
            char_css: css_string(&base, tag != "p"),
            inlines: vec![],
            marker,
            size: size_pt * k,
            leading,
            break_before,
            break_after: None,
            continued: false,
        };
        self.base = base;
        self.cur = Some(para);
    }

    /// Paragraph rules as CSS borders. The offset is measured from the text, so the part of
    /// the line box that sits between the text and the border is subtracted.
    fn rules(&mut self, pf: &Props, base: &Css, size: f64, leading: f64, just: &str) -> String {
        let k = self.sh.k;
        let mut out = String::new();
        let mut text_width = false;
        for (name, side) in [("RuleAbove", "top"), ("RuleBelow", "bottom")] {
            let weight = num(pf, &format!("{name}LineWeight")).unwrap_or(1.0) * k;
            if !flag(pf, name) || weight <= 0.0 {
                continue;
            }
            let tint = num(pf, &format!("{name}Tint"));
            let color = match pf.get(&format!("{name}Color")) {
                Some(id) if !id.contains("Text") => match self.sh.swatches.solid(id, tint) {
                    Some(Some(c)) => Some(c.css()),
                    Some(None) => continue,
                    None => base.get("color").cloned(),
                },
                _ => base.get("color").cloned(),
            };
            let ty = pf.get(&format!("{name}Type")).map_or("", String::as_str);
            let style = if ty.contains("Dashed") {
                "dashed"
            } else if ty.contains("Dotted") {
                "dotted"
            } else {
                "solid"
            };
            let offset = num(pf, &format!("{name}Offset")).unwrap_or(0.0) * k;
            let slack = (leading - size) / 2.0 + 0.2 * size;
            let pad = if side == "bottom" { offset - slack } else { offset - (leading - size) / 2.0 }.max(0.0);
            out.push_str(&format!("border-{side}:{}px {style} {};padding-{side}:{}px;", fmt_num(weight as f32), color.unwrap_or_else(|| "#000000".into()), fmt_num(pad as f32)));
            text_width |= pf.get(&format!("{name}Width")).is_some_and(|w| w == "TextWidth");
            if num(pf, &format!("{name}LeftIndent")).is_some_and(|v| v != 0.0) || num(pf, &format!("{name}RightIndent")).is_some_and(|v| v != 0.0) {
                self.st.warn("paragraph rules with their own indents are drawn at the paragraph's width");
            }
        }
        if text_width {
            out.push_str("width:fit-content;");
            match just {
                "CenterAlign" | "CenterJustified" => out.push_str("margin-left:auto;margin-right:auto;"),
                "RightAlign" | "RightJustified" => out.push_str("margin-left:auto;"),
                _ => {}
            }
        }
        out
    }

    /// Bullet or number for a list paragraph, and the running number when it is numbered.
    fn marker(&self, first: f64, size_px: f64) -> (Option<(String, f64)>, Option<u32>) {
        let pf = &self.pf;
        let width = if first < -1.0 { -first } else { size_px * 1.5 };
        match pf.get("BulletsAndNumberingListType").map(String::as_str) {
            Some("BulletList") => {
                let ch = pf.get("BulletChar.BulletCharacterValue").and_then(|v| ucs_char(v)).unwrap_or('\u{2022}');
                (Some((ch.to_string(), width)), None)
            }
            Some("NumberedList") => {
                let n = self.numbered.map_or_else(|| num(pf, "NumberingStartAt").map_or(1, |s| s.max(0.0) as u32), |p| p + 1);
                let expr = pf.get("NumberingExpression").map_or("^#.^t", String::as_str);
                let text = expr.replace("^#", &number_text(n, pf.get("NumberingFormat").map_or("1", String::as_str))).replace("^t", "").replace("^.", ".");
                (Some((text, width)), Some(n))
            }
            _ => (None, None),
        }
    }

    fn end_para(&mut self) {
        if let Some(mut p) = self.cur.take() {
            p.break_after = self.pending_break_after.take();
            self.story.blocks.push(Block::Para(p));
        }
    }

    fn flush(&mut self) {
        if let Some(p) = &self.cur {
            if !p.inlines.is_empty() || p.marker.is_some() {
                self.end_para();
            } else {
                self.cur = None;
            }
        }
    }

    // -- character formatting --

    /// The `style` for a run: only what differs from the paragraph's baseline.
    fn run_css(&mut self, cf: &Props) -> String {
        let run = self.char_css(cf);
        let diff: Css = run.into_iter().filter(|(k, v)| self.base.get(k) != Some(v)).collect();
        css_string(&diff, true)
    }

    fn char_css(&mut self, cf: &Props) -> Css {
        let k = self.sh.k;
        let mut c = Css::new();
        let mut size = num(cf, "PointSize").unwrap_or(12.0);
        if let Some(f) = cf.get("AppliedFont").map(|s| s.trim()).filter(|s| !s.is_empty() && !s.starts_with("$ID/")) {
            self.st.fonts_used.insert(f.to_string());
            c.insert("font-family", css_family(f));
        }
        let style = cf.get("FontStyle").map(|s| s.to_ascii_lowercase()).unwrap_or_default();
        let weight = if style.contains("semi") || style.contains("demi") {
            600
        } else if style.contains("extra") || style.contains("heavy") || style.contains("black") {
            800
        } else if style.contains("bold") {
            700
        } else if style.contains("medium") {
            500
        } else if style.contains("light") {
            300
        } else if style.contains("thin") {
            100
        } else {
            400
        };
        c.insert("font-weight", weight.to_string());
        c.insert("font-style", if style.contains("italic") || style.contains("oblique") { "italic" } else { "normal" }.to_string());
        if let Some(id) = cf.get("FillColor") {
            let tint = num(cf, "FillTint");
            match self.sh.swatches.solid(id, tint) {
                Some(Some(col)) => {
                    c.insert("color", col.css());
                }
                Some(None) => {
                    c.insert("color", "transparent".to_string());
                }
                None => {}
            }
        }
        let tracking = num(cf, "Tracking").unwrap_or(0.0);
        c.insert("letter-spacing", if tracking == 0.0 { "0".to_string() } else { format!("{}em", fmt_num((tracking / 1000.0) as f32)) });
        let caps = cf.get("Capitalization").map_or("Normal", String::as_str);
        c.insert("text-transform", if caps == "AllCaps" { "uppercase" } else { "none" }.to_string());
        c.insert("font-variant", if caps == "SmallCaps" || caps == "CapToSmallCap" { "small-caps" } else { "normal" }.to_string());
        let mut deco = vec![];
        if flag(cf, "Underline") {
            deco.push("underline");
        }
        if flag(cf, "StrikeThru") {
            deco.push("line-through");
        }
        c.insert("text-decoration", if deco.is_empty() { "none".to_string() } else { deco.join(" ") });
        let mut raise = num(cf, "BaselineShift").unwrap_or(0.0);
        match cf.get("Position").map(String::as_str) {
            Some("Superscript" | "OTSuperscript") => {
                raise += size * 0.333;
                size *= 0.583;
            }
            Some("Subscript" | "OTSubscript") => {
                raise -= size * 0.143;
                size *= 0.583;
            }
            _ => {}
        }
        c.insert("font-size", format!("{}px", fmt_num((size * k) as f32)));
        c.insert("vertical-align", if raise == 0.0 { "baseline".to_string() } else { format!("{}px", fmt_num((raise * k) as f32)) });
        let leading = match cf.get("Leading").map(String::as_str) {
            Some("Auto") | None => fmt_num((num(cf, "AutoLeading").unwrap_or(120.0) / 100.0) as f32),
            Some(v) => match v.parse::<f64>() {
                Ok(l) if l > 0.0 => format!("{}px", fmt_num((l * k) as f32)),
                _ => fmt_num((num(cf, "AutoLeading").unwrap_or(120.0) / 100.0) as f32),
            },
        };
        c.insert("line-height", leading);
        for attr in ["HorizontalScale", "VerticalScale"] {
            if num(cf, attr).is_some_and(|v| (v - 100.0).abs() > 0.5) {
                self.st.warn("character scaling (horizontal/vertical scale) is not reproduced");
            }
        }
        c
    }

    // -- tables, footnotes --

    fn footnote(&mut self, n: Node, cf: &Props) {
        let mut w = Walk::new(self.sh, &mut *self.st);
        for ch in n.children().filter(|c| c.is_element()) {
            w.walk(ch, cf);
        }
        w.flush();
        let paras: Vec<Para> = w.story.blocks.into_iter().filter_map(|b| if let Block::Para(p) = b { Some(p) } else { None }).collect();
        self.ensure_para();
        let idx = self.story.footnotes.len();
        self.story.footnotes.push(paras);
        self.push(Inline::Footnote(idx));
    }

    fn table(&mut self, n: Node) {
        let html = render_table(self.sh, &mut *self.st, n);
        let height = html.1;
        self.flush();
        self.story.blocks.push(Block::Html { html: html.0, height });
        // Text after the table starts a new paragraph.
        self.numbered = None;
    }
}

fn defaults() -> Props {
    let mut p = Props::new();
    for (k, v) in [("PointSize", "12"), ("AutoLeading", "120"), ("Justification", "LeftAlign"), ("FillColor", "Color/Black")] {
        p.insert(k.to_string(), v.to_string());
    }
    p
}

// ---------------------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------------------

/// A table as HTML and its estimated height in px.
fn render_table(sh: &Shared, st: &mut State, t: Node) -> (String, f64) {
    use std::fmt::Write;
    let k = sh.k;
    let kids = |name: &str| -> Vec<Node> { t.children().filter(|c| c.is_element() && c.tag_name().name() == name).collect() };
    let cols: Vec<f64> = kids("Column").iter().map(|c| c.attribute("SingleColumnWidth").and_then(|v| v.parse().ok()).unwrap_or(72.0)).collect();
    let rows: Vec<f64> = kids("Row").iter().map(|r| r.attribute("SingleRowHeight").or_else(|| r.attribute("MinimumHeight")).and_then(|v| v.parse().ok()).unwrap_or(18.0)).collect();
    let total_w: f64 = cols.iter().sum::<f64>() * k;
    let total_h: f64 = rows.iter().sum::<f64>() * k;
    let tp = props_of(t);
    let mut out = format!("<table style=\"border-collapse:collapse;table-layout:fixed;width:{}px;margin:0;break-inside:avoid\"><colgroup>", fmt_num(total_w as f32));
    for w in &cols {
        let _ = write!(out, "<col style=\"width:{}px\"/>", fmt_num((*w * k) as f32));
    }
    out.push_str("</colgroup>");
    // Cells by (row, col) origin; "Name" is "col:row".
    let mut cells: BTreeMap<(usize, usize), Node> = BTreeMap::new();
    for c in kids("Cell") {
        let mut it = c.attribute("Name").unwrap_or("0:0").split(':').map(|v| v.parse::<usize>().unwrap_or(0));
        let (col, row) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
        cells.insert((row, col), c);
    }
    let edge = |c: &Props, tp: &Props, side: &str, outer: bool| -> String {
        let w = num(c, &format!("{side}EdgeStrokeWeight")).or_else(|| if outer { num(tp, &format!("{side}BorderStrokeWeight")) } else { None }).unwrap_or(0.0);
        let color = c.get(&format!("{side}EdgeStrokeColor")).or_else(|| if outer { tp.get(&format!("{side}BorderStrokeColor")) } else { None });
        let col = color.and_then(|id| sh.swatches.solid(id, c.get(&format!("{side}EdgeStrokeTint")).and_then(|v| v.parse().ok())));
        match (w > 0.0, col) {
            (true, Some(Some(col))) => format!("border-{}:{}px solid {};", side.to_ascii_lowercase(), fmt_num((w * k) as f32), col.css()),
            _ => String::new(),
        }
    };
    let nrows = rows.len().max(cells.keys().map(|(r, _)| r + 1).max().unwrap_or(0));
    let ncols = cols.len().max(cells.keys().map(|(_, c)| c + 1).max().unwrap_or(0));
    for r in 0..nrows {
        let _ = write!(out, "<tr style=\"height:{}px\">", fmt_num((rows.get(r).copied().unwrap_or(18.0) * k) as f32));
        for c in 0..ncols {
            let Some(cell) = cells.get(&(r, c)) else { continue };
            let cp = props_of(*cell);
            let mut style = String::from("vertical-align:top;overflow:hidden;");
            let inset = |key: &str| num(&cp, key).unwrap_or(4.0) * k;
            let _ = write!(style, "padding:{}px {}px {}px {}px;", fmt_num(inset("TopInset") as f32), fmt_num(inset("RightInset") as f32), fmt_num(inset("BottomInset") as f32), fmt_num(inset("LeftInset") as f32));
            if let Some(id) = cp.get("FillColor")
                && let Some(Paint::Solid(col)) = sh.swatches.paint(id, num(&cp, "FillTint"))
            {
                let _ = write!(style, "background-color:{};", col.css());
            }
            match cp.get("VerticalJustification").map(String::as_str) {
                Some("CenterAlign") => style.push_str("vertical-align:middle;"),
                Some("BottomAlign") => style.push_str("vertical-align:bottom;"),
                _ => {}
            }
            let (rs, cs) = (num(&cp, "RowSpan").unwrap_or(1.0) as usize, num(&cp, "ColumnSpan").unwrap_or(1.0) as usize);
            for (side, outer) in [("Top", r == 0), ("Left", c == 0), ("Bottom", r + rs >= nrows), ("Right", c + cs >= ncols)] {
                style.push_str(&edge(&cp, &tp, side, outer));
            }
            let mut w = Walk::new(sh, &mut *st);
            for ch in cell.children().filter(|c| c.is_element()) {
                w.walk(ch, &Props::new());
            }
            w.flush();
            let blocks = w.story.blocks;
            let body = render_blocks(&blocks, &Resolver::none(), true);
            let span = format!("{}{}", if rs > 1 { format!(" rowspan=\"{rs}\"") } else { String::new() }, if cs > 1 { format!(" colspan=\"{cs}\"") } else { String::new() });
            let _ = write!(out, "<td{span} style=\"{style}\">{body}</td>");
        }
        out.push_str("</tr>");
    }
    out.push_str("</table>");
    (out, total_h)
}

// ---------------------------------------------------------------------------------------
// Flow: estimating how a story splits across threaded frames
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Slot {
    /// Width and height available to text inside the frame (insets removed), px.
    pub w: f64,
    pub h: f64,
    pub columns: u32,
}

impl Para {
    pub fn plain_len(&self) -> usize {
        let mut n = self.marker.as_ref().map_or(0, |m| m.0.chars().count() + 1);
        for i in &self.inlines {
            n += match i {
                Inline::Text { text, .. } => text.chars().count(),
                Inline::LineBreak | Inline::PageNumber { .. } | Inline::Raw(_) | Inline::Footnote(_) => 1,
                _ => 0,
            };
        }
        n
    }

    fn lines(&self, width: f64) -> usize {
        let avail = (width - self.left - self.right).max(self.size * 2.0);
        let per_line = (avail / (self.size * 0.5).max(1.0)).floor().max(1.0);
        let breaks = self.inlines.iter().filter(|i| matches!(i, Inline::LineBreak)).count();
        (((self.plain_len() as f64) / per_line).ceil() as usize).max(1) + breaks
    }

    fn height(&self, width: f64) -> f64 {
        self.lines(width) as f64 * self.leading + self.before + self.after
    }
}

fn block_height(b: &Block, col_w: f64) -> f64 {
    match b {
        Block::Para(p) => p.height(col_w),
        Block::Html { height, .. } => *height,
    }
}

/// Splits `p` after roughly `lines` lines, at a space. `None` when it has no usable space.
fn split_para(p: &Para, lines: usize, col_w: f64) -> Option<(Para, Para)> {
    let avail = (col_w - p.left - p.right).max(p.size * 2.0);
    let per_line = (avail / (p.size * 0.5).max(1.0)).floor().max(1.0) as usize;
    let want = lines * per_line;
    // Candidate cut points: char offsets just after a space inside a Text inline.
    let mut offset = p.marker.as_ref().map_or(0, |m| m.0.chars().count() + 1);
    let mut best: Option<(usize, usize)> = None; // (inline index, byte index in that inline's text)
    'outer: for (ii, i) in p.inlines.iter().enumerate() {
        match i {
            Inline::Text { text, .. } => {
                for (ci, (bi, ch)) in text.char_indices().enumerate() {
                    if offset + ci > want {
                        break 'outer;
                    }
                    if ch == ' ' && bi + 1 < text.len() {
                        best = Some((ii, bi + 1));
                    }
                }
                offset += text.chars().count();
            }
            Inline::LineBreak | Inline::PageNumber { .. } | Inline::Raw(_) | Inline::Footnote(_) => offset += 1,
            _ => {}
        }
    }
    let (ii, bi) = best?;
    let mut first = p.clone();
    let mut second = p.clone();
    let Inline::Text { text, css } = &p.inlines[ii] else { return None };
    first.inlines.truncate(ii);
    first.inlines.push(Inline::Text { text: text[..bi].to_string(), css: css.clone() });
    second.inlines.drain(..ii);
    second.inlines[0] = Inline::Text { text: text[bi..].to_string(), css: css.clone() };
    // Links that are open at the cut close in the first part and reopen in the second.
    let mut open: Vec<LinkTarget> = vec![];
    for i in &first.inlines {
        match i {
            Inline::LinkStart(t) => open.push(t.clone()),
            Inline::LinkEnd => {
                open.pop();
            }
            _ => {}
        }
    }
    for _ in &open {
        first.inlines.push(Inline::LinkEnd);
    }
    for (n, t) in open.into_iter().enumerate() {
        second.inlines.insert(n, Inline::LinkStart(t));
    }
    first.after = 0.0;
    first.break_after = None;
    second.before = 0.0;
    second.first = 0.0;
    second.marker = None;
    second.break_before = None;
    second.continued = true;
    Some((first, second))
}

/// Assigns a story's blocks to its frames in thread order. This is an estimate (average glyph
/// width of half the font size): InDesign's real line breaking is not reproduced.
pub fn distribute(blocks: Vec<Block>, slots: &[Slot]) -> Vec<Vec<Block>> {
    let n = slots.len().max(1);
    let mut out: Vec<Vec<Block>> = vec![vec![]; n];
    if slots.len() <= 1 {
        out[0] = blocks;
        return out;
    }
    let col_w = |s: &Slot| (s.w / f64::from(s.columns.max(1))).max(1.0);
    let cap = |s: &Slot| s.h * f64::from(s.columns.max(1));
    let mut fi = 0;
    let mut remaining = cap(&slots[0]);
    let mut queue: std::collections::VecDeque<Block> = blocks.into();
    while let Some(block) = queue.pop_front() {
        if let Block::Para(p) = &block
            && p.break_before.is_some()
            && fi + 1 < n
            && !out[fi].is_empty()
        {
            fi += 1;
            remaining = cap(&slots[fi]);
        }
        let w = col_w(&slots[fi]);
        let need = block_height(&block, w);
        let empty = out[fi].is_empty();
        if need <= remaining + 0.5 || fi == n - 1 {
            remaining -= need;
            let brk_after = matches!(&block, Block::Para(p) if p.break_after.is_some());
            out[fi].push(block);
            if brk_after && fi + 1 < n {
                fi += 1;
                remaining = cap(&slots[fi]);
            }
            continue;
        }
        // Does not fit: split a paragraph so that at least two lines stay on each side.
        if let Block::Para(p) = &block {
            let total = p.lines(w);
            let fit = if p.leading > 0.0 { ((remaining - p.before) / p.leading).floor() as isize } else { 0 };
            if total >= 4
                && fit >= 2
                && (total as isize - fit) >= 2
                && let Some((a, b)) = split_para(p, fit as usize, w)
            {
                out[fi].push(Block::Para(a));
                queue.push_front(Block::Para(b));
                fi += 1;
                remaining = cap(&slots[fi]);
                continue;
            }
        }
        if empty {
            // Bigger than a whole frame and not splittable: keep it here.
            out[fi].push(block);
            fi += 1;
            remaining = cap(&slots[fi]);
        } else {
            fi += 1;
            remaining = cap(&slots[fi]);
            queue.push_front(block);
        }
    }
    out
}

/// Anchors (destination ids) found in `blocks`.
pub fn dests(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .filter_map(|b| if let Block::Para(p) = b { Some(p) } else { None })
        .flat_map(|p| p.inlines.iter())
        .filter_map(|i| if let Inline::Dest(d) = i { Some(d.clone()) } else { None })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------------------

/// Turns link targets into hrefs (`None`: no usable destination, leave the text unlinked).
pub struct Resolver<'a> {
    pub href: Option<HrefFn<'a>>,
}

pub type HrefFn<'a> = &'a dyn Fn(&LinkTarget) -> Option<String>;

impl Resolver<'_> {
    pub fn none() -> Resolver<'static> {
        Resolver { href: None }
    }
}

fn render_para(p: &Para, r: &Resolver, first_in_frame: bool, out: &mut String) {
    let before = if first_in_frame || p.continued { 0.0 } else { p.before };
    let mut style = format!("margin:{}px 0 {}px;", fmt_num(before as f32), fmt_num(p.after as f32));
    style.push_str(&p.align);
    if p.left != 0.0 {
        style.push_str(&format!("padding-left:{}px;", fmt_num(p.left as f32)));
    }
    if p.right != 0.0 {
        style.push_str(&format!("padding-right:{}px;", fmt_num(p.right as f32)));
    }
    let first = if p.continued { 0.0 } else { p.first };
    if first != 0.0 {
        style.push_str(&format!("text-indent:{}px;", fmt_num(first as f32)));
    }
    style.push_str(&p.rule_css);
    style.push_str(&p.char_css);
    out.push_str(&format!("<{} style=\"{}\">", p.tag, escape_attr(&style)));
    if let Some((text, width)) = &p.marker {
        out.push_str(&format!("<span style=\"display:inline-block;min-width:{}px;text-indent:0\">{}</span>", fmt_num(*width as f32), escape_text(text)));
    }
    let mut stack: Vec<bool> = vec![];
    for i in &p.inlines {
        match i {
            Inline::Text { text, css } => {
                if css.is_empty() {
                    out.push_str(&escape_text(text));
                } else {
                    out.push_str(&format!("<span style=\"{}\">{}</span>", escape_attr(css), escape_text(text)));
                }
            }
            Inline::LineBreak => out.push_str("<br/>"),
            Inline::PageNumber { css } => {
                if css.is_empty() {
                    out.push_str("<span data-field=\"page\">#</span>");
                } else {
                    out.push_str(&format!("<span style=\"{}\"><span data-field=\"page\">#</span></span>", escape_attr(css)));
                }
            }
            Inline::Raw(h) => out.push_str(h),
            Inline::LinkStart(t) => {
                let href = r.href.and_then(|f| f(t));
                match href {
                    Some(h) => {
                        out.push_str(&format!("<a href=\"{}\">", escape_attr(&h)));
                        stack.push(true);
                    }
                    None => stack.push(false),
                }
            }
            Inline::LinkEnd => {
                if stack.pop() == Some(true) {
                    out.push_str("</a>");
                }
            }
            Inline::Dest(_) => {}
            Inline::Footnote(n) => out.push_str(&format!("<span style=\"vertical-align:super;font-size:70%\">{}</span>", n + 1)),
        }
    }
    while stack.pop() == Some(true) {
        out.push_str("</a>");
    }
    if p.inlines.is_empty() && p.marker.is_none() {
        out.push_str("<br/>");
    }
    out.push_str(&format!("</{}>", p.tag));
}

pub fn render_blocks(blocks: &[Block], r: &Resolver, first_frame_block: bool) -> String {
    let mut out = String::new();
    for (i, b) in blocks.iter().enumerate() {
        match b {
            Block::Para(p) => render_para(p, r, first_frame_block && i == 0, &mut out),
            Block::Html { html, .. } => out.push_str(html),
        }
    }
    out
}

/// A frame's HTML: its blocks, then the footnotes its text refers to.
pub fn render_frame(blocks: &[Block], story: &Story, r: &Resolver) -> String {
    let mut out = render_blocks(blocks, r, true);
    let mut notes = vec![];
    for b in blocks {
        if let Block::Para(p) = b {
            for i in &p.inlines {
                if let Inline::Footnote(n) = i {
                    notes.push(*n);
                }
            }
        }
    }
    if !notes.is_empty() {
        out.push_str("<div style=\"margin-top:6px;padding-top:3px;border-top:1px solid #888\">");
        for n in notes {
            if let Some(paras) = story.footnotes.get(n) {
                for (i, p) in paras.iter().enumerate() {
                    let mut p = p.clone();
                    p.before = 0.0;
                    if i == 0 {
                        p.inlines.insert(0, Inline::Raw(format!("<span style=\"vertical-align:super;font-size:70%\">{}</span> ", n + 1)));
                    }
                    render_para(&p, r, true, &mut out);
                }
            }
        }
        out.push_str("</div>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn para(text: &str, size: f64) -> Para {
        Para {
            tag: "p",
            align: "text-align:left;".into(),
            before: 0.0,
            after: 0.0,
            left: 0.0,
            right: 0.0,
            first: 0.0,
            rule_css: String::new(),
            char_css: String::new(),
            inlines: vec![Inline::Text { text: text.to_string(), css: String::new() }],
            marker: None,
            size,
            leading: size * 1.2,
            break_before: None,
            break_after: None,
            continued: false,
        }
    }

    #[test]
    fn headings_and_numbers() {
        assert_eq!(heading_level("Heading 2"), Some(2));
        assert_eq!(heading_level("H1"), Some(1));
        assert_eq!(heading_level("Head_3"), Some(3));
        assert_eq!(heading_level("Header"), None);
        assert_eq!(heading_level("Heading 7"), None);
        assert_eq!(heading_level("Body"), None);
        assert_eq!(number_text(3, "1, 2, 3, 4..."), "3");
        assert_eq!(number_text(3, "a, b, c, d..."), "c");
        assert_eq!(number_text(28, "A, B, C, D..."), "AB");
        assert_eq!(number_text(4, "i, ii, iii, iv..."), "iv");
    }

    #[test]
    fn fonts_become_css() {
        assert_eq!(css_family("Minion Pro"), "'Minion Pro',serif");
        assert_eq!(css_family("Myriad Pro"), "'Myriad Pro',sans-serif");
        assert_eq!(css_family("Courier New"), "'Courier New',monospace");
    }

    #[test]
    fn rendering_escapes_and_nests_links() {
        let mut p = para("", 16.0);
        p.inlines = vec![
            Inline::Text { text: "A & B ".into(), css: String::new() },
            Inline::LinkStart(LinkTarget::Url("http://x.org/?a=1&b=2".into())),
            Inline::Text { text: "link".into(), css: "font-weight:700;".into() },
            Inline::LinkEnd,
            Inline::LinkStart(LinkTarget::Page("nowhere".into())),
            Inline::Text { text: "dead".into(), css: String::new() },
            Inline::LinkEnd,
            Inline::PageNumber { css: "color:#fff;".into() },
        ];
        let href = |t: &LinkTarget| if let LinkTarget::Url(u) = t { Some(u.clone()) } else { None };
        let mut out = String::new();
        render_para(&p, &Resolver { href: Some(&href) }, true, &mut out);
        assert!(out.contains("A &amp; B <a href=\"http://x.org/?a=1&amp;b=2\"><span style=\"font-weight:700;\">link</span></a>dead"), "{out}");
        assert!(out.contains("<span style=\"color:#fff;\"><span data-field=\"page\">#</span></span>"), "{out}");
        assert!(out.starts_with("<p style=\"margin:0px 0 0px;") || out.starts_with("<p style=\"margin:0px 0px 0px;") || out.starts_with("<p style=\"margin:0 0 0;"), "{out}");
    }

    #[test]
    fn long_story_splits_across_frames_at_spaces() {
        let words: Vec<String> = (0..400).map(|i| format!("word{i}")).collect();
        let text = words.join(" ");
        // 16px font: 8px per glyph; 400px wide = 50 glyphs per line; leading 19.2px.
        let blocks = vec![Block::Para(para(&text, 16.0))];
        let slots = vec![Slot { w: 400.0, h: 200.0, columns: 1 }, Slot { w: 400.0, h: 200.0, columns: 1 }, Slot { w: 400.0, h: 5000.0, columns: 1 }];
        let out = distribute(blocks, &slots);
        assert_eq!(out.len(), 3);
        let lens: Vec<usize> = out.iter().map(|f| f.iter().map(|b| if let Block::Para(p) = b { p.plain_len() } else { 0 }).sum()).collect();
        assert!(lens[0] > 100 && lens[1] > 100, "{lens:?}");
        // Nothing is lost and no word is cut in half.
        let joined: String = out
            .iter()
            .flatten()
            .filter_map(|b| if let Block::Para(p) = b { Some(p) } else { None })
            .flat_map(|p| p.inlines.iter())
            .filter_map(|i| if let Inline::Text { text, .. } = i { Some(text.as_str()) } else { None })
            .collect();
        assert_eq!(joined, text);
        let Block::Para(second) = &out[1][0] else { panic!() };
        assert!(second.continued);
    }

    #[test]
    fn page_breaks_and_short_stories() {
        let mut a = para("one", 12.0);
        a.break_after = Some(Brk::Frame);
        let blocks = vec![Block::Para(a), Block::Para(para("two", 12.0))];
        let slots = vec![Slot { w: 300.0, h: 400.0, columns: 1 }, Slot { w: 300.0, h: 400.0, columns: 1 }];
        let out = distribute(blocks, &slots);
        assert_eq!((out[0].len(), out[1].len()), (1, 1));
        // A single frame keeps everything, however long.
        let one = distribute(vec![Block::Para(para(&"x ".repeat(5000), 12.0))], &slots[..1]);
        assert_eq!(one.len(), 1);
    }

    #[test]
    fn links_open_at_a_cut_are_closed_and_reopened() {
        let mut p = para("", 16.0);
        p.inlines = vec![Inline::LinkStart(LinkTarget::Url("u".into())), Inline::Text { text: "aaa bbb ccc ddd eee fff ggg hhh".into(), css: String::new() }, Inline::LinkEnd];
        let (a, b) = split_para(&p, 1, 80.0).unwrap();
        assert!(matches!(a.inlines.last(), Some(Inline::LinkEnd)));
        assert!(matches!(b.inlines.first(), Some(Inline::LinkStart(_))));
        assert!(matches!(b.inlines.last(), Some(Inline::LinkEnd)));
    }
}
