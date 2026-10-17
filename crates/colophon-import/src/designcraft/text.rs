//! Stories to inline-styled HTML.
//!
//! A DesignCraft story is one string plus paragraph and character run lists, styled through
//! paragraph and character styles (based-on chains) and local overrides. Everything is resolved
//! here and written as inline CSS, so the Colophon text box carries no dependency on DesignCraft's
//! style sheet. A story threaded through several frames is cut into one HTML chunk per frame by an
//! *estimate* of how much text each frame holds (the real line breaks come from DesignCraft's own
//! composer, which a browser cannot reproduce); forced frame/page breaks are honoured exactly.

use super::Notes;
use super::model::*;
use super::paint::Paint;
use colophon_core::geom::fmt_num;
use colophon_core::xhtml::{escape_attr, escape_text};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

pub const PAGE_NUMBER: char = '\u{E000}';
pub const SECTION_MARKER: char = '\u{E001}';
const COLUMN_BREAK: char = '\u{E002}';
const FRAME_BREAK: char = '\u{E003}';
const PAGE_BREAK: char = '\u{E004}';
const INDENT_HERE: char = '\u{E005}';
const RIGHT_INDENT_TAB: char = '\u{E006}';
pub const NEXT_PAGE_NUMBER: char = '\u{E007}';
pub const PREV_PAGE_NUMBER: char = '\u{E008}';
const TABLE_ANCHOR: char = '\u{E009}';
const FOOTNOTE_REF: char = '\u{E00A}';
const OBJECT_MARK: char = '\u{E00E}';
const ODD_PAGE_BREAK: char = '\u{E011}';
const EVEN_PAGE_BREAK: char = '\u{E012}';
const FORCED_LINE_BREAK: char = '\u{2028}';

fn is_break(c: char) -> bool {
    matches!(c, COLUMN_BREAK | FRAME_BREAK | PAGE_BREAK | ODD_PAGE_BREAK | EVEN_PAGE_BREAK)
}

fn is_private_use(c: char) -> bool {
    ('\u{E000}'..='\u{F8FF}').contains(&c)
}

/// A hyperlink on a byte range of a story.
#[derive(Debug, Clone)]
pub struct TextLink {
    pub start: usize,
    pub end: usize,
    pub href: String,
}

/// What the splitter needs to know about a text frame (points).
#[derive(Debug, Clone)]
pub struct FrameGeom {
    pub width: f64,
    pub height: f64,
    pub columns: u32,
    pub gutter: f64,
    /// Top, left, bottom, right.
    pub inset: [f64; 4],
}

impl FrameGeom {
    fn column_width(&self) -> f64 {
        let cols = f64::from(self.columns.max(1));
        ((self.width - self.inset[1] - self.inset[3] - self.gutter * (cols - 1.0)) / cols).max(8.0)
    }

    /// Text height of all columns taken as one tall column.
    fn capacity(&self) -> f64 {
        ((self.height - self.inset[0] - self.inset[2]).max(0.0)) * f64::from(self.columns.max(1))
    }
}

// ---------------------------------------------------------------------------------------------
// Small helpers shared with the rest of the importer
// ---------------------------------------------------------------------------------------------

/// `1` -> "1", "i", "I", "a", "A", "01", ... (DesignCraft's number styles, camelCase names).
pub fn number_label(style: &str, n: u32) -> String {
    fn roman(mut n: u32) -> String {
        if n == 0 {
            return "0".into();
        }
        let table = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")];
        let mut s = String::new();
        for (v, r) in table {
            while n >= v {
                s.push_str(r);
                n -= v;
            }
        }
        s
    }
    // A, B, ..., Z, AA, BB, ... (the letter repeats, as in InDesign).
    fn letters(n: u32) -> String {
        if n == 0 {
            return String::new();
        }
        let ch = char::from(b'A' + ((n - 1) % 26) as u8);
        std::iter::repeat_n(ch, ((n - 1) / 26 + 1) as usize).collect()
    }
    let big = n > 3999;
    match style {
        "upperRoman" if !big => roman(n),
        "lowerRoman" if !big => roman(n).to_lowercase(),
        "upperLetters" if !big => letters(n),
        "lowerLetters" if !big => letters(n).to_lowercase(),
        "arabicLeadingZero" => format!("{n:02}"),
        "arabicThreeDigits" => format!("{n:03}"),
        "arabicFourDigits" => format!("{n:04}"),
        "symbols" if !big => {
            const SYM: [char; 6] = ['*', '\u{2020}', '\u{2021}', '\u{a7}', '\u{b6}', '\u{2016}'];
            let i = n.max(1) as usize - 1;
            std::iter::repeat_n(SYM[i % SYM.len()], i / SYM.len() + 1).collect()
        }
        _ => n.to_string(),
    }
}

/// BCP 47 tag for a DesignCraft language name ("English: USA", "de_DE", ...).
pub fn lang_tag(language: &str) -> Option<String> {
    let l = language.trim().to_lowercase();
    if l.is_empty() || l.contains("no language") {
        return None;
    }
    let looks_like_code = {
        let mut parts = l.split(['-', '_']);
        let first = parts.next().unwrap_or("");
        (2..=3).contains(&first.len()) && first.chars().all(|c| c.is_ascii_lowercase()) && parts.all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric()))
    };
    if looks_like_code {
        let mut parts = l.split(['-', '_']);
        let first = parts.next().unwrap_or("").to_string();
        return Some(match parts.next() {
            Some(region) if region.len() == 2 => format!("{first}-{}", region.to_uppercase()),
            _ => first,
        });
    }
    let table: [(&str, &str); 24] = [
        ("english: usa", "en-US"),
        ("english: uk", "en-GB"),
        ("english", "en"),
        ("french", "fr"),
        ("german", "de"),
        ("spanish", "es"),
        ("italian", "it"),
        ("portuguese", "pt"),
        ("dutch", "nl"),
        ("swedish", "sv"),
        ("danish", "da"),
        ("norwegian", "nb"),
        ("finnish", "fi"),
        ("polish", "pl"),
        ("russian", "ru"),
        ("japanese", "ja"),
        ("korean", "ko"),
        ("chinese", "zh"),
        ("arabic", "ar"),
        ("hebrew", "he"),
        ("greek", "el"),
        ("turkish", "tr"),
        ("czech", "cs"),
        ("hungarian", "hu"),
    ];
    table.iter().find(|(k, _)| l.starts_with(k)).map(|(_, v)| (*v).to_string())
}

fn fmt3(v: f64) -> String {
    let mut s = format!("{v:.3}");
    while s.contains('.') && s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" { "0".into() } else { s }
}

fn px(v: f64) -> String {
    format!("{}px", fmt_num(v as f32))
}

/// CSS `font-family` value with a generic fallback guessed from the font's name.
pub fn font_stack(family: &str) -> String {
    let name: String = family.chars().filter(|c| !matches!(c, '\'' | '"' | ';' | '{' | '}' | '<' | '>')).collect();
    let name = name.trim();
    if name.is_empty() {
        return "serif".into();
    }
    let l = name.to_lowercase();
    let generic = if ["mono", "courier", "consolas", "code", "typewriter"].iter().any(|k| l.contains(k)) {
        "monospace"
    } else if ["sans", "helvetica", "arial", "gothic", "inter", "verdana", "tahoma", "calibri", "grotesk", "futura", "avenir", "frutiger", "myriad"].iter().any(|k| l.contains(k)) {
        "sans-serif"
    } else {
        "serif"
    };
    format!("'{name}',{generic}")
}

/// (CSS weight, italic) from a font style name ("Bold Italic", "Semibold", ...).
pub fn weight_style(style: &str) -> (u16, bool) {
    let l = style.to_lowercase();
    let italic = l.contains("italic") || l.contains("oblique");
    let weight = if l.contains("extrabold") || l.contains("ultrabold") || l.contains("extra bold") {
        800
    } else if l.contains("semibold") || l.contains("demibold") || l.contains("demi bold") || l.contains("semi bold") || l.contains("demi") {
        600
    } else if l.contains("bold") {
        700
    } else if l.contains("black") || l.contains("heavy") {
        900
    } else if l.contains("extralight") || l.contains("ultralight") || l.contains("extra light") {
        200
    } else if l.contains("thin") || l.contains("hairline") {
        100
    } else if l.contains("light") {
        300
    } else if l.contains("medium") {
        500
    } else {
        400
    };
    (weight, italic)
}

// ---------------------------------------------------------------------------------------------
// CSS property lists
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct CssProp {
    name: &'static str,
    value: String,
    /// The value an element has without the property (not worth writing on a paragraph).
    is_default: bool,
}

fn prop(name: &'static str, value: impl Into<String>, is_default: bool) -> CssProp {
    CssProp { name, value: value.into(), is_default }
}

fn css_string(props: &[CssProp]) -> String {
    props.iter().filter(|p| !p.is_default).map(|p| format!("{}:{}", p.name, p.value)).collect::<Vec<_>>().join(";")
}

/// The properties of `run` that differ from `base` (as written on the enclosing paragraph).
fn css_diff(base: &[CssProp], run: &[CssProp]) -> String {
    run.iter()
        .filter(|r| match base.iter().find(|b| b.name == r.name) {
            Some(b) => b.value != r.value,
            None => !r.is_default,
        })
        .map(|p| format!("{}:{}", p.name, p.value))
        .collect::<Vec<_>>()
        .join(";")
}

// ---------------------------------------------------------------------------------------------
// Blocks (paragraphs with their resolved formatting)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Run {
    start: usize,
    end: usize,
    props: CharProps,
}

#[derive(Debug, Clone)]
struct Block {
    start: usize,
    end: usize,
    style: String,
    props: ParaProps,
    base: CharProps,
    runs: Vec<Run>,
    break_after: Option<char>,
    table: Option<u64>,
}

#[derive(Debug, Clone)]
struct Piece {
    block: usize,
    start: usize,
    end: usize,
    first: bool,
    last: bool,
}

/// Mutable state while one story is written out.
struct Ctx<'s> {
    story: &'s Story,
    links: &'s [TextLink],
    /// List counters: the list currently being numbered and its last number.
    list_key: Option<String>,
    list_number: u32,
    footnote_index: usize,
    pending_notes: Vec<(String, &'s Story)>,
    allow_notes: bool,
}

pub struct TextEngine<'a> {
    doc: &'a Document,
    paint: &'a Paint,
    scale: f64,
    para_styles: HashMap<&'a str, &'a ParagraphStyle>,
    char_styles: HashMap<&'a str, &'a CharacterStyle>,
    hidden_conditions: HashSet<&'a str>,
}

impl<'a> TextEngine<'a> {
    pub fn new(doc: &'a Document, paint: &'a Paint, scale: f64) -> Self {
        TextEngine {
            doc,
            paint,
            scale,
            para_styles: doc.styles.paragraph.iter().map(|s| (s.name.as_str(), s)).collect(),
            char_styles: doc.styles.character.iter().map(|s| (s.name.as_str(), s)).collect(),
            hidden_conditions: doc.conditions.iter().filter(|c| !c.visible).map(|c| c.name.as_str()).collect(),
        }
    }

    fn para_chain(&self, name: &str) -> Vec<&'a ParagraphStyle> {
        let mut chain: Vec<&ParagraphStyle> = vec![];
        let mut cur = self.para_styles.get(name).copied();
        while let Some(s) = cur {
            if chain.len() >= 32 || chain.iter().any(|c| c.name == s.name) {
                break;
            }
            chain.push(s);
            cur = s.based_on.as_deref().and_then(|b| self.para_styles.get(b).copied());
        }
        chain.reverse();
        chain
    }

    fn char_chain(&self, name: &str) -> Vec<&'a CharacterStyle> {
        let mut chain: Vec<&CharacterStyle> = vec![];
        let mut cur = self.char_styles.get(name).copied();
        while let Some(s) = cur {
            if chain.len() >= 32 || chain.iter().any(|c| c.name == s.name) {
                break;
            }
            chain.push(s);
            cur = s.based_on.as_deref().and_then(|b| self.char_styles.get(b).copied());
        }
        chain.reverse();
        chain
    }

    fn resolve_para(&self, pf: &ParaFormat) -> (ParaProps, CharProps) {
        let (mut pp, mut cp) = (ParaProps::default(), CharProps::default());
        for s in self.para_chain(&pf.style) {
            pp.apply(&s.para);
            cp.apply(&s.chars);
        }
        pp.apply(&pf.para);
        cp.apply(&pf.chars);
        (pp, cp)
    }

    fn resolve_char(&self, base: &CharProps, run: &CharRun) -> CharProps {
        let mut cp = base.clone();
        for s in self.char_chain(&run.style) {
            cp.apply(&s.chars);
        }
        cp.apply(&run.over);
        cp
    }

    /// The language of the default paragraph style (the book language).
    pub fn default_language_tag(&self) -> Option<String> {
        let (_, cp) = self.resolve_para(&ParaFormat::default());
        lang_tag(&cp.language)
    }

    fn blocks(&self, story: &Story, notes: &mut Notes) -> Vec<Block> {
        // Byte ranges of the runs.
        let mut spans: Vec<(usize, usize, &CharRun)> = vec![];
        let mut pos = 0;
        for r in &story.chars {
            spans.push((pos, pos + r.len, r));
            pos += r.len;
        }
        let mut blocks = vec![];
        let mut start = 0;
        let text = story.text.as_str();
        let mut index = 0;
        loop {
            let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
            let default_pf = ParaFormat::default();
            let pf = story.paras.get(index).unwrap_or(&default_pf);
            let (props, base) = self.resolve_para(pf);
            let mut e = end;
            let mut break_after = None;
            if let Some(c) = text[start..end].chars().next_back().filter(|c| is_break(*c)) {
                break_after = Some(c);
                e = end - c.len_utf8();
            }
            let mut runs = vec![];
            for (rs, re, run) in &spans {
                let (s, t) = (start.max(*rs), e.min(*re));
                if s < t {
                    runs.push(Run { start: s, end: t, props: self.resolve_char(&base, run) });
                }
            }
            if pf.table.is_some() && !text[start..end].contains(TABLE_ANCHOR) {
                notes.warn("a table anchor paragraph has no table marker; the table was skipped");
            }
            blocks.push(Block { start, end: e, style: pf.style.clone(), props, base, runs, break_after, table: pf.table });
            index += 1;
            if end >= text.len() {
                break;
            }
            start = end + 1;
        }
        blocks
    }

    // -----------------------------------------------------------------------------------------
    // Estimation (only used to cut a threaded story into frames)
    // -----------------------------------------------------------------------------------------

    fn leading_pt(&self, b: &Block) -> f64 {
        let size = b.runs.iter().map(|r| r.props.size).fold(b.base.size, f64::max);
        let explicit = b.runs.iter().filter_map(|r| if let Leading::Points(n) = r.props.leading { Some(n) } else { None }).fold(None::<f64>, |a, n| Some(a.map_or(n, |a| a.max(n))));
        match (&b.base.leading, explicit) {
            (_, Some(n)) => n,
            (Leading::Points(n), None) => *n,
            _ => size * b.props.auto_leading,
        }
        .max(1.0)
    }

    fn glyph_factor(p: &CharProps) -> f64 {
        let l = p.font_family.to_lowercase();
        let mut f = if l.contains("mono") || l.contains("courier") { 0.6 } else if l.contains("condensed") || l.contains("narrow") { 0.42 } else { 0.5 };
        if weight_style(&p.font_style).0 >= 600 {
            f *= 1.06;
        }
        if p.capitalization == "allCaps" {
            f *= 1.3;
        }
        f * p.h_scale.max(0.2) + p.tracking / 1000.0
    }

    fn text_width_pt(&self, story: &Story, b: &Block, s: usize, e: usize) -> f64 {
        let mut w = 0.0;
        for r in &b.runs {
            let (rs, re) = (r.start.max(s), r.end.min(e));
            if rs < re {
                let n = story.text[rs..re].chars().filter(|c| !is_private_use(*c)).count() as f64;
                w += n * r.props.size * Self::glyph_factor(&r.props);
            }
        }
        w
    }

    fn est_lines(&self, story: &Story, b: &Block, s: usize, e: usize, first: bool, col_w: f64) -> usize {
        let avail = (col_w - b.props.left_indent - b.props.right_indent).max(col_w * 0.25).max(8.0);
        let indent = if first { b.props.first_line_indent.max(-b.props.left_indent) } else { 0.0 };
        let w = self.text_width_pt(story, b, s, e) + indent;
        ((w / avail).ceil() as usize).max(1)
    }

    fn est_table_height(&self, id: u64, story: &Story, col_w: f64) -> f64 {
        let Some(t) = story.tables.get(&id.to_string()).and_then(|v| serde_json::from_value::<TableModel>(v.clone()).ok()) else { return 0.0 };
        let ncols = t.columns.len().max(1);
        let mut total = 0.0;
        for (ri, row) in t.rows.iter().enumerate() {
            let mut h = row.height.max(0.0);
            for ci in 0..ncols {
                if let Some(cell) = t.cells.get(ri * ncols + ci) {
                    let width = t.columns.get(ci).map_or(col_w / ncols as f64, |c| c.width) - cell.insets[1] - cell.insets[3];
                    h = h.max(self.est_story_height(&cell.text, width.max(8.0)) + cell.insets[0] + cell.insets[2]);
                }
            }
            total += h;
        }
        total
    }

    /// Height of a frameless story (table cell, footnote) set `width` points wide.
    fn est_story_height(&self, story: &Story, width: f64) -> f64 {
        let mut scratch = Notes::default();
        self.blocks(story, &mut scratch)
            .iter()
            .map(|b| {
                let lines = self.est_lines(story, b, b.start, b.end, true, width);
                lines as f64 * self.leading_pt(b) + b.props.space_before + b.props.space_after
            })
            .sum()
    }

    fn block_height(&self, story: &Story, b: &Block, s: usize, e: usize, first: bool, geom: &FrameGeom) -> f64 {
        if let Some(id) = b.table {
            return self.est_table_height(id, story, geom.column_width());
        }
        let lines = self.est_lines(story, b, s, e, first, geom.column_width());
        lines as f64 * self.leading_pt(b) + if first { b.props.space_before } else { 0.0 } + b.props.space_after
    }

    /// Byte offset to cut `[s, e)` after roughly `fraction` of its text, at a space.
    fn cut_point(story: &Story, s: usize, e: usize, fraction: f64) -> Option<usize> {
        let text = &story.text[s..e];
        let total = text.chars().count();
        let target = ((total as f64) * fraction.clamp(0.0, 1.0)) as usize;
        let mut best: Option<usize> = None;
        let mut after_target: Option<usize> = None;
        for (i, (byte, c)) in text.char_indices().enumerate() {
            if c == ' ' {
                let cut = s + byte + 1;
                if i <= target {
                    best = Some(cut);
                } else if after_target.is_none() {
                    after_target = Some(cut);
                }
            }
        }
        best.or(after_target).filter(|c| *c > s && *c < e)
    }

    /// Assigns slices of paragraphs to frames.
    fn split(&self, story: &Story, blocks: &[Block], geoms: &[Option<FrameGeom>], notes: &mut Notes) -> Vec<Vec<Piece>> {
        let nframes = story.frames.len().max(1);
        let mut frames: Vec<Vec<Piece>> = vec![vec![]; nframes];
        let mut cur = 0usize;
        let mut used = 0.0f64;
        let mut estimated = false;
        // Footnotes take room at the bottom of the column their reference lands in.
        let mut note_costs: Vec<(usize, f64)> = vec![];
        if !story.notes.is_empty() {
            let col_w = geoms.iter().flatten().next().map_or(200.0, FrameGeom::column_width);
            let mut k = 0usize;
            for (pos, c) in story.text.char_indices() {
                if c == FOOTNOTE_REF {
                    if let Some(n) = story.notes.get(k) {
                        note_costs.push((pos, self.est_story_height(&n.text, col_w) + 4.0));
                    }
                    k += 1;
                }
            }
        }
        let notes_in = |s: usize, e: usize| note_costs.iter().filter(|(p, _)| *p >= s && *p < e).map(|(_, h)| *h).sum::<f64>();
        for (bi, b) in blocks.iter().enumerate() {
            let mut s = b.start;
            let mut first = true;
            match b.props.start_paragraph.as_str() {
                "nextFrame" | "nextPage" | "nextOddPage" | "nextEvenPage" => {
                    if (used > 0.0 || !frames[cur].is_empty()) && cur + 1 < nframes {
                        cur += 1;
                        used = 0.0;
                    }
                }
                "nextColumn" => {
                    if let Some(Some(g)) = geoms.get(cur) {
                        if g.columns > 1 && used > 0.0 {
                            let col_h = g.capacity() / f64::from(g.columns);
                            used = (used / col_h).ceil() * col_h;
                        }
                    }
                }
                _ => {}
            }
            loop {
                let last_frame = cur + 1 >= nframes;
                let geom = geoms.get(cur).and_then(Option::as_ref);
                let (Some(geom), false) = (geom, last_frame) else {
                    frames[cur].push(Piece { block: bi, start: s, end: b.end, first, last: true });
                    break;
                };
                estimated = true;
                // Keep a little in hand: text that is cut off is worse than a gap.
                let cap = geom.capacity() * 0.96;
                let h = self.block_height(story, b, s, b.end, first, geom) + notes_in(s, b.end);
                if used + h <= cap {
                    frames[cur].push(Piece { block: bi, start: s, end: b.end, first, last: true });
                    used += h;
                    break;
                }
                let leading = self.leading_pt(b);
                let avail = cap - used - if first { b.props.space_before } else { 0.0 };
                let lines_fit = if b.table.is_some() || avail <= 0.0 { 0 } else { (avail / leading).floor() as usize };
                let total_lines = self.est_lines(story, b, s, b.end, first, geom.column_width());
                if b.table.is_none() && lines_fit >= 2 && total_lines >= lines_fit + 2 {
                    if let Some(cut) = Self::cut_point(story, s, b.end, lines_fit as f64 / total_lines as f64) {
                        frames[cur].push(Piece { block: bi, start: s, end: cut, first, last: false });
                        s = cut;
                        first = false;
                        cur += 1;
                        used = 0.0;
                        continue;
                    }
                }
                if used > 0.0 {
                    cur += 1;
                    used = 0.0;
                    continue;
                }
                // An empty frame that cannot hold even this much: put it here anyway.
                frames[cur].push(Piece { block: bi, start: s, end: b.end, first, last: true });
                used = cap;
                break;
            }
            if b.break_after.is_some_and(|c| c != COLUMN_BREAK) && cur + 1 < nframes {
                cur += 1;
                used = 0.0;
            }
        }
        if estimated {
            notes.warn(format!(
                "story {} flows through {} threaded frames; where it breaks between them was estimated, so check those pages",
                story.id,
                story.frames.len()
            ));
        }
        frames
    }

    // -----------------------------------------------------------------------------------------
    // Output
    // -----------------------------------------------------------------------------------------

    /// One HTML chunk per frame of the story, in thread order. Page-number characters
    /// (`PAGE_NUMBER`, `SECTION_MARKER`, `NEXT_PAGE_NUMBER`, `PREV_PAGE_NUMBER`) are left in the text for the
    /// caller to resolve per page.
    pub fn convert_story(&self, story: &Story, geoms: &[Option<FrameGeom>], links: &[TextLink], notes: &mut Notes) -> Vec<String> {
        if story.vertical {
            notes.unsupported("vertical text (set horizontally)");
        }
        if !story.xrefs.is_empty() {
            notes.unsupported("cross-references (their text was dropped)");
        }
        if !story.objects.is_empty() {
            notes.unsupported("anchored objects inside text");
        }
        if !story.index_refs.is_empty() {
            notes.unsupported("index markers");
        }
        let blocks = self.blocks(story, notes);
        let pieces = self.split(story, &blocks, geoms, notes);
        let mut ctx = Ctx { story, links, list_key: None, list_number: 0, footnote_index: 0, pending_notes: vec![], allow_notes: true };
        let mut out = vec![];
        for frame in &pieces {
            let mut html = String::new();
            for (n, piece) in frame.iter().enumerate() {
                html.push_str(&self.render_piece(&mut ctx, &blocks, piece, n == 0, false, notes));
            }
            if !ctx.pending_notes.is_empty() {
                html.push_str(&self.render_notes(&mut ctx, notes));
            }
            out.push(html);
        }
        out
    }

    /// A frameless story (table cell, footnote text) as HTML paragraphs.
    fn render_loose(&self, story: &Story, prefix: Option<&str>, notes: &mut Notes) -> String {
        let blocks = self.blocks(story, notes);
        let mut ctx = Ctx { story, links: &[], list_key: None, list_number: 0, footnote_index: 0, pending_notes: vec![], allow_notes: false };
        let mut html = String::new();
        let n = blocks.len();
        for (i, _) in blocks.iter().enumerate() {
            let piece = Piece { block: i, start: blocks[i].start, end: blocks[i].end, first: true, last: true };
            let mut p = self.render_piece(&mut ctx, &blocks, &piece, i == 0, i + 1 == n, notes);
            if i == 0 {
                if let Some(prefix) = prefix {
                    if let Some(at) = p.find('>') {
                        p.insert_str(at + 1, prefix);
                    }
                }
            }
            html.push_str(&p);
        }
        html
    }

    fn footnote_label(&self, n: u32, in_text: bool) -> String {
        let o = &self.doc.footnote_options;
        let style = if o.style.is_empty() { "arabic" } else { o.style.as_str() };
        let num = number_label(style, n);
        let affix = match o.affix_in.as_str() {
            "both" => true,
            "reference" => !in_text,
            "text" => in_text,
            _ => false,
        };
        if affix { format!("{}{num}{}", o.prefix, o.suffix) } else { num }
    }

    fn render_notes(&self, ctx: &mut Ctx, notes: &mut Notes) -> String {
        let mut html = String::from("<div style=\"margin-top:8px;padding-top:4px;border-top:0.5px solid #888888\">");
        for (label, story) in std::mem::take(&mut ctx.pending_notes) {
            let prefix = format!("<sup>{}</sup>\u{2002}", escape_text(&label));
            html.push_str(&self.render_loose(story, Some(&prefix), notes));
        }
        html.push_str("</div>");
        html
    }

    fn char_css(&self, p: &CharProps, auto_leading: f64) -> Vec<CssProp> {
        let s = self.scale;
        let (weight, italic) = weight_style(&p.font_style);
        let mut v = vec![
            prop("font-family", font_stack(&p.font_family), false),
            prop("font-weight", weight.to_string(), false),
            prop("font-style", if italic { "italic" } else { "normal" }, false),
        ];
        let sup = matches!(p.position.as_str(), "superscript" | "otSuperscript" | "otNumerator");
        let sub = matches!(p.position.as_str(), "subscript" | "otSubscript" | "otDenominator");
        let size = if sup || sub { p.size * 0.583 } else { p.size };
        v.push(prop("font-size", px(size * s), false));
        v.push(prop(
            "line-height",
            match p.leading {
                Leading::Points(n) => px(n.max(1.0) * s),
                Leading::Auto => fmt_num(auto_leading as f32),
            },
            false,
        ));
        let color = match self.paint.resolve(&p.fill, p.fill_tint) {
            Some(c) => c.css(),
            None => "transparent".into(),
        };
        v.push(prop("color", color, false));
        v.push(prop("letter-spacing", if p.tracking == 0.0 { "normal".to_string() } else { format!("{}em", fmt3(p.tracking / 1000.0)) }, p.tracking == 0.0));
        v.push(prop("text-transform", if p.capitalization == "allCaps" { "uppercase" } else { "none" }, p.capitalization != "allCaps"));
        let small = matches!(p.capitalization.as_str(), "smallCaps" | "openTypeAllSmallCaps");
        v.push(prop("font-variant", if small { "small-caps" } else { "normal" }, !small));
        let shift = p.baseline_shift * s + if sup { p.size * 0.333 * s } else if sub { -p.size * 0.333 * s } else { 0.0 };
        v.push(prop("vertical-align", if shift == 0.0 { "baseline".to_string() } else { px(shift) }, shift == 0.0));
        let deco = match (p.underline, p.strikethrough) {
            (true, true) => "underline line-through",
            (true, false) => "underline",
            (false, true) => "line-through",
            _ => "none",
        };
        v.push(prop("text-decoration", deco, deco == "none"));
        v.push(prop("font-variant-ligatures", if p.ligatures { "normal" } else { "none" }, p.ligatures));
        v.push(prop("white-space", if p.no_break { "nowrap" } else { "normal" }, !p.no_break));
        v
    }

    fn para_css(&self, b: &Block, piece: &Piece, first_in_chunk: bool, trim_last_after: bool, base_css: &[CssProp]) -> String {
        let s = self.scale;
        let p = &b.props;
        let top = if first_in_chunk || !piece.first { 0.0 } else { p.space_before };
        let bottom = if piece.last && !trim_last_after { p.space_after } else { 0.0 };
        let mut parts = vec![format!("margin:{} {} {} {}", px(top * s), px(p.right_indent * s), px(bottom * s), px(p.left_indent * s))];
        if piece.first && p.first_line_indent != 0.0 {
            parts.push(format!("text-indent:{}", px(p.first_line_indent * s)));
        }
        let (align, last) = match p.align.as_str() {
            "center" => ("center", None),
            "right" => ("right", None),
            "leftJustified" => ("justify", Some("left")),
            "centerJustified" => ("justify", Some("center")),
            "rightJustified" => ("justify", Some("right")),
            "fullyJustified" => ("justify", Some("justify")),
            "awayFromSpine" => ("right", None),
            _ => ("left", None),
        };
        if align != "left" {
            parts.push(format!("text-align:{align}"));
        }
        if let Some(l) = last {
            if l != "left" || align != "left" {
                parts.push(format!("text-align-last:{l}"));
            }
        }
        if p.direction == "rightToLeft" {
            parts.push("direction:rtl".into());
        }
        if p.hyphenate {
            parts.push("hyphens:auto".into());
            parts.push("-webkit-hyphens:auto".into());
        }
        if piece.last {
            if let Some(color) = self.rule_color(&p.rule_below, &b.base) {
                if p.rule_below.on {
                    parts.push(format!("border-bottom:{} solid {color}", px(p.rule_below.weight * s)));
                    parts.push(format!("padding-bottom:{}", px(p.rule_below.offset.max(0.0) * s)));
                }
            }
        }
        if piece.first {
            if let Some(color) = self.rule_color(&p.rule_above, &b.base) {
                if p.rule_above.on {
                    parts.push(format!("border-top:{} solid {color}", px(p.rule_above.weight * s)));
                    parts.push(format!("padding-top:{}", px(p.rule_above.offset.max(0.0) * s)));
                }
            }
        }
        if p.shading_on {
            if let Some(c) = self.paint.resolve(&p.shading_color, p.shading_tint) {
                parts.push(format!("background-color:{}", c.css()));
            }
        }
        if b.break_after == Some(COLUMN_BREAK) && piece.last {
            parts.push("break-after:column".into());
        }
        if b.props.start_paragraph == "nextColumn" && piece.first {
            parts.push("break-before:column".into());
        }
        let base = css_string(base_css);
        if !base.is_empty() {
            parts.push(base);
        }
        parts.join(";")
    }

    fn rule_color(&self, r: &Rule, base: &CharProps) -> Option<String> {
        if r.color == "Text Color" {
            self.paint.resolve(&base.fill, base.fill_tint).map(|c| c.css())
        } else {
            self.paint.resolve(&r.color, r.tint).map(|c| c.css())
        }
    }

    fn list_label(&self, ctx: &mut Ctx, b: &Block) -> Option<String> {
        let p = &b.props;
        match p.list_type.as_str() {
            "bullets" => {
                ctx.list_key = None;
                Some(format!("{}\u{2002}", p.bullet_char))
            }
            "numbers" => {
                let key = p.list_name.clone();
                if ctx.list_key.as_deref() == Some(key.as_str()) {
                    ctx.list_number += 1;
                } else {
                    ctx.list_number = p.start_at.unwrap_or(1);
                    ctx.list_key = Some(key);
                }
                let num = number_label(&p.number_style, ctx.list_number);
                let mut label = String::new();
                let mut it = p.number_expression.chars();
                while let Some(c) = it.next() {
                    if c != '^' {
                        if c != '\n' && c != '\r' {
                            label.push(c);
                        }
                        continue;
                    }
                    match it.next() {
                        Some('#') => label.push_str(&num),
                        Some('t') | Some('>') | Some('m') => label.push('\u{2002}'),
                        Some('^') => label.push('^'),
                        Some('_') => label.push('\u{2014}'),
                        Some('=') => label.push('\u{2013}'),
                        _ => {}
                    }
                }
                Some(label)
            }
            _ => {
                ctx.list_key = None;
                None
            }
        }
    }

    fn render_piece(&self, ctx: &mut Ctx, blocks: &[Block], piece: &Piece, first_in_chunk: bool, trim_last_after: bool, notes: &mut Notes) -> String {
        let b = &blocks[piece.block];
        if let Some(id) = b.table {
            return self.render_table(ctx.story, id, b.props.start_paragraph == "nextColumn", notes);
        }
        let base_css = self.char_css(&b.base, b.props.auto_leading);
        let style = self.para_css(b, piece, first_in_chunk, trim_last_after, &base_css);
        let class: String = b.style.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>().trim_matches('-').to_string();
        let lang = lang_tag(&b.base.language).map(|l| format!(" lang=\"{}\" xml:lang=\"{}\"", escape_attr(&l), escape_attr(&l))).unwrap_or_default();
        let mut html = format!("<p{}{lang} style=\"{}\">", if class.is_empty() { String::new() } else { format!(" class=\"dc-{}\"", escape_attr(&class)) }, escape_attr(&style));
        if piece.first {
            if b.props.drop_cap_lines > 1 && b.props.drop_cap_chars > 0 {
                notes.unsupported("drop caps (set as ordinary letters)");
            }
            if let Some(label) = self.list_label(ctx, b) {
                html.push_str(&escape_text(&label));
            }
        }
        if b.props.border_on {
            notes.unsupported("paragraph borders");
        }
        let before = html.len();
        self.render_runs(ctx, b, piece, &base_css, &mut html, notes);
        if html.len() == before && (b.table.is_none()) {
            html.push_str("<br/>");
        }
        html.push_str("</p>");
        html
    }

    fn render_runs(&self, ctx: &mut Ctx, b: &Block, piece: &Piece, base_css: &[CssProp], html: &mut String, notes: &mut Notes) {
        for run in &b.runs {
            let (s, e) = (run.start.max(piece.start), run.end.min(piece.end));
            if s >= e {
                continue;
            }
            let p = &run.props;
            if p.change == "deleted" || (!p.conditions.is_empty() && p.conditions.iter().all(|c| self.hidden_conditions.contains(c.as_str()))) {
                continue;
            }
            if !p.ruby.is_empty() {
                notes.unsupported("ruby text");
            }
            if p.kenten || p.warichu || p.tate_chu_yoko {
                notes.unsupported("kenten, warichu and tate-chu-yoko");
            }
            if (p.h_scale - 1.0).abs() > 0.001 || (p.v_scale - 1.0).abs() > 0.001 {
                notes.unsupported("horizontal/vertical character scaling");
            }
            if p.skew != 0.0 {
                notes.unsupported("skewed (false italic) text");
            }
            if p.stroke != "[None]" && self.paint.exists(&p.stroke) {
                notes.unsupported("outlined text (stroke on characters)");
            }
            let run_css = css_diff(base_css, &self.char_css(p, b.props.auto_leading));
            // Split at link boundaries.
            let mut cuts = vec![s, e];
            for l in ctx.links {
                for c in [l.start, l.end] {
                    if c > s && c < e {
                        cuts.push(c);
                    }
                }
            }
            cuts.sort_unstable();
            cuts.dedup();
            for w in cuts.windows(2) {
                let (a, z) = (w[0], w[1]);
                if !ctx.story.text.is_char_boundary(a) || !ctx.story.text.is_char_boundary(z) {
                    continue;
                }
                let link = ctx.links.iter().find(|l| l.start <= a && z <= l.end).map(|l| l.href.clone());
                let inner = self.text_html(ctx, a, z, notes);
                if inner.is_empty() {
                    continue;
                }
                if let Some(href) = &link {
                    html.push_str(&format!("<a href=\"{}\" style=\"color:inherit;text-decoration:inherit\">", escape_attr(href)));
                }
                if run_css.is_empty() {
                    html.push_str(&inner);
                } else {
                    html.push_str(&format!("<span style=\"{}\">{inner}</span>", escape_attr(&run_css)));
                }
                if link.is_some() {
                    html.push_str("</a>");
                }
            }
        }
    }

    /// Text of `story[a..z]` as HTML, with the special characters turned into markup.
    fn text_html(&self, ctx: &mut Ctx, a: usize, z: usize, notes: &mut Notes) -> String {
        let mut out = String::new();
        for c in ctx.story.text[a..z].chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '\t' | RIGHT_INDENT_TAB => out.push('\u{2003}'),
                FORCED_LINE_BREAK => out.push_str("<br/>"),
                PAGE_NUMBER | SECTION_MARKER | NEXT_PAGE_NUMBER | PREV_PAGE_NUMBER => out.push(c),
                INDENT_HERE | TABLE_ANCHOR => {}
                FOOTNOTE_REF => {
                    let idx = ctx.footnote_index;
                    ctx.footnote_index += 1;
                    let n = self.doc.footnote_options.start_at.max(1) + idx as u32;
                    let label = self.footnote_label(n, false);
                    out.push_str(&format!("<sup>{}</sup>", escape_text(&label)));
                    if ctx.allow_notes {
                        match ctx.story.notes.get(idx) {
                            Some(note) => {
                                let text_label = self.footnote_label(n, true);
                                ctx.pending_notes.push((text_label, &note.text));
                            }
                            None => notes.warn("a footnote reference has no footnote text"),
                        }
                    }
                }
                OBJECT_MARK => notes.unsupported("anchored objects inside text"),
                c if is_break(c) => {}
                c if is_private_use(c) => notes.unsupported("cross-references, index markers and text variables (their text was dropped)"),
                c if c.is_control() => {}
                c => out.push(c),
            }
        }
        out
    }

    // -----------------------------------------------------------------------------------------
    // Tables
    // -----------------------------------------------------------------------------------------

    fn render_table(&self, story: &Story, id: u64, break_before: bool, notes: &mut Notes) -> String {
        let Some(t) = story.tables.get(&id.to_string()).and_then(|v| serde_json::from_value::<TableModel>(v.clone()).ok()) else {
            notes.warn(format!("table {id} could not be read and was skipped"));
            return String::new();
        };
        let s = self.scale;
        let ncols = t.columns.len();
        if ncols == 0 || t.rows.is_empty() {
            return String::new();
        }
        notes.converted("table");
        let width: f64 = t.columns.iter().map(|c| c.width).sum();
        let mut html = format!(
            "<table style=\"border-collapse:collapse;table-layout:fixed;width:{};margin:0{}\"><colgroup>",
            px(width * s),
            if break_before { ";break-before:column" } else { "" }
        );
        for c in &t.columns {
            html.push_str(&format!("<col style=\"width:{}\"/>", px(c.width * s)));
        }
        html.push_str("</colgroup>");
        let body_rows = t.rows.iter().filter(|r| r.kind == "body").count();
        let mut body_index = 0usize;
        let mut covered = vec![false; t.rows.len() * ncols];
        for (ri, row) in t.rows.iter().enumerate() {
            let mut stripe = None;
            if row.kind == "body" {
                if let Some(alt) = &t.options.alt_rows {
                    stripe = alt.fill_for(body_index, body_rows);
                }
                body_index += 1;
            }
            html.push_str("<tr>");
            for ci in 0..ncols {
                if covered[ri * ncols + ci] {
                    continue;
                }
                let Some(cell) = t.cells.get(ri * ncols + ci) else { continue };
                let (rs, cs) = (cell.row_span.max(1) as usize, cell.col_span.max(1) as usize);
                for dr in 0..rs {
                    for dc in 0..cs {
                        if (dr, dc) != (0, 0) && ri + dr < t.rows.len() && ci + dc < ncols {
                            covered[(ri + dr) * ncols + ci + dc] = true;
                        }
                    }
                }
                let mut css = vec![format!("padding:{} {} {} {}", px(cell.insets[0] * s), px(cell.insets[3] * s), px(cell.insets[2] * s), px(cell.insets[1] * s))];
                css.push(format!("vertical-align:{}", match cell.vj.as_str() { "center" => "middle", "bottom" => "bottom", _ => "top" }));
                let fill = if cell.fill != "[None]" { self.paint.resolve(&cell.fill, cell.fill_tint) } else { stripe.and_then(|(name, tint)| self.paint.resolve(name, tint)) };
                if let Some(c) = fill {
                    css.push(format!("background-color:{}", c.css()));
                }
                for (i, side) in ["top", "left", "bottom", "right"].iter().enumerate() {
                    let st = &cell.strokes[i];
                    if st.weight > 0.0 && st.color != "[None]" {
                        if let Some(c) = self.paint.resolve(&st.color, st.tint) {
                            css.push(format!("border-{side}:{} solid {}", px(st.weight * s), c.css()));
                        }
                    }
                }
                if row.height > 6.0 {
                    css.push(format!("height:{}", px(row.height * s)));
                }
                let span = format!("{}{}", if cs > 1 { format!(" colspan=\"{cs}\"") } else { String::new() }, if rs > 1 { format!(" rowspan=\"{rs}\"") } else { String::new() });
                html.push_str(&format!("<td{span} style=\"{}\">{}</td>", escape_attr(&css.join(";")), self.render_loose(&cell.text, None, notes)));
            }
            html.push_str("</tr>");
        }
        html.push_str("</table>");
        html
    }
}

// ---------------------------------------------------------------------------------------------
// Table model (only what the HTML table needs)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TableModel {
    rows: Vec<RowModel>,
    columns: Vec<ColumnModel>,
    cells: Vec<CellModel>,
    options: TableOptionsModel,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RowModel {
    height: f64,
    /// `header`, `body` or `footer`.
    kind: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ColumnModel {
    width: f64,
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CellModel {
    row_span: u32,
    col_span: u32,
    text: Story,
    fill: String,
    fill_tint: f32,
    insets: [f64; 4],
    vj: String,
    strokes: [CellStrokeModel; 4],
}

impl Default for CellModel {
    fn default() -> Self {
        CellModel { row_span: 1, col_span: 1, text: Story::default(), fill: "[None]".into(), fill_tint: 1.0, insets: [4.0; 4], vj: "top".into(), strokes: Default::default() }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CellStrokeModel {
    weight: f64,
    color: String,
    tint: f32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TableOptionsModel {
    alt_rows: Option<AltFillsModel>,
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AltFillsModel {
    first: u32,
    first_color: String,
    first_tint: f32,
    next: u32,
    next_color: String,
    next_tint: f32,
    skip_first: u32,
    skip_last: u32,
}

impl Default for AltFillsModel {
    fn default() -> Self {
        AltFillsModel { first: 1, first_color: "[Black]".into(), first_tint: 0.2, next: 1, next_color: "[None]".into(), next_tint: 1.0, skip_first: 0, skip_last: 0 }
    }
}

impl AltFillsModel {
    fn fill_for(&self, i: usize, n: usize) -> Option<(&str, f32)> {
        let (sf, sl) = (self.skip_first as usize, self.skip_last as usize);
        if i < sf || i >= n.saturating_sub(sl) {
            return None;
        }
        let period = (u64::from(self.first) + u64::from(self.next)).max(1);
        let k = (i - sf) as u64 % period;
        let (c, t) = if k < u64::from(self.first) { (&self.first_color, self.first_tint) } else { (&self.next_color, self.next_tint) };
        (c != "[None]").then_some((c.as_str(), t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(v: serde_json::Value) -> Document {
        serde_json::from_value(v).unwrap()
    }

    fn body_doc() -> Document {
        doc(json!({
            "swatches": [
                {"name": "[None]", "value": {"kind": "none"}},
                {"name": "[Black]", "value": {"kind": "color", "color": {"model": "cmyk", "c": 0, "m": 0, "y": 0, "k": 1}}},
                {"name": "Red", "value": {"kind": "color", "color": {"model": "rgb", "r": 1, "g": 0, "b": 0}}}
            ],
            "styles": {
                "paragraph": [
                    {"name": "[Basic Paragraph]"},
                    {"name": "Body", "basedOn": "[Basic Paragraph]", "para": {"align": "leftJustified", "firstLineIndent": 12.0, "spaceAfter": 6.0},
                     "chars": {"fontFamily": "Source Serif 4", "fontStyle": "Regular", "size": 10.0, "leading": {"kind": "points", "value": 14.0}}},
                    {"name": "Lead", "basedOn": "Body", "para": {"firstLineIndent": 0.0}}
                ],
                "character": [{"name": "[None]"}, {"name": "Strong", "chars": {"fontStyle": "Bold", "fill": "Red"}}]
            }
        }))
    }

    fn engine<'a>(d: &'a Document, p: &'a Paint) -> TextEngine<'a> {
        TextEngine::new(d, p, 1.0)
    }

    fn story(v: serde_json::Value) -> Story {
        serde_json::from_value(v).unwrap()
    }

    fn paint_for(d: &Document) -> Paint {
        Paint::new(d.swatches.clone())
    }

    #[test]
    fn styles_are_resolved_into_inline_css() {
        let d = body_doc();
        let p = paint_for(&d);
        let e = engine(&d, &p);
        let s = story(json!({
            "id": 1, "text": "Hello & <world>\nSecond", "frames": [5],
            "paras": [{"style": "Body"}, {"style": "Lead"}],
            "chars": [{"len": 6, "style": "[None]"}, {"len": 9, "style": "Strong"}, {"len": 7, "style": "[None]"}]
        }));
        let mut notes = Notes::default();
        let out = e.convert_story(&s, &[None], &[], &mut notes);
        assert_eq!(out.len(), 1);
        let html = &out[0];
        assert!(html.contains("font-family:'Source Serif 4',serif"), "{html}");
        assert!(html.contains("font-size:10px"));
        assert!(html.contains("line-height:14px"));
        assert!(html.contains("text-align:justify"));
        assert!(html.contains("text-indent:12px"));
        // The character style only writes what differs from the paragraph.
        assert!(html.contains("<span style=\"font-weight:700;color:#ff0000\">"), "{html}");
        assert!(html.contains("Hello "));
        assert!(html.contains("&amp; &lt;world&gt;"));
        // First paragraph of the chunk has no space before; the based-on style removed the indent.
        assert!(html.contains("class=\"dc-Lead\""));
        let lead = html.split("<p ").nth(2).unwrap();
        assert!(!lead.contains("text-indent"), "{lead}");
        assert!(notes.unsupported.is_empty(), "{:?}", notes.unsupported);
    }

    #[test]
    fn empty_paragraphs_keep_their_height() {
        let d = body_doc();
        let p = paint_for(&d);
        let s = story(json!({"id": 1, "text": "a\n\nb", "frames": [1], "paras": [{"style": "Body"}, {"style": "Body"}, {"style": "Body"}], "chars": [{"len": 4, "style": "[None]"}]}));
        let out = engine(&d, &p).convert_story(&s, &[None], &[], &mut Notes::default());
        assert!(out[0].contains("><br/></p>"), "{}", out[0]);
    }

    #[test]
    fn special_characters_become_markup() {
        let d = body_doc();
        let p = paint_for(&d);
        let s = story(json!({"id": 1, "text": "A\tB\u{2028}C\u{E000}D\u{E00E}", "frames": [1], "paras": [{"style": "Body"}], "chars": [{"len": 16, "style": "[None]"}]}));
        let mut notes = Notes::default();
        let out = engine(&d, &p).convert_story(&s, &[None], &[], &mut notes);
        assert!(out[0].contains("A\u{2003}B<br/>C\u{E000}D"), "{}", out[0]);
        assert!(notes.unsupported.contains_key("anchored objects inside text"));
    }

    #[test]
    fn hyperlinks_wrap_the_linked_range() {
        let d = body_doc();
        let p = paint_for(&d);
        let s = story(json!({"id": 1, "text": "See the site now", "frames": [1], "paras": [{"style": "Body"}], "chars": [{"len": 16, "style": "[None]"}]}));
        let links = vec![TextLink { start: 8, end: 12, href: "https://example.org/?a=1&b=2".into() }];
        let out = engine(&d, &p).convert_story(&s, &[None], &links, &mut Notes::default());
        assert!(out[0].contains("See the </span>") || out[0].contains("See the "), "{}", out[0]);
        assert!(out[0].contains("<a href=\"https://example.org/?a=1&amp;b=2\""), "{}", out[0]);
        assert!(out[0].contains(">site</a>") || out[0].contains("site</span></a>"), "{}", out[0]);
    }

    #[test]
    fn lists_are_numbered_and_bulleted() {
        let d = doc(json!({"styles": {"paragraph": [
            {"name": "[Basic Paragraph]"},
            {"name": "Steps", "para": {"listType": "numbers", "numberStyle": "lowerRoman"}},
            {"name": "Dots", "para": {"listType": "bullets"}}
        ]}}));
        let p = Paint::new(vec![]);
        let s = story(json!({"id": 1, "text": "one\ntwo\nplain\nthree\nitem", "frames": [1],
            "paras": [{"style": "Steps"}, {"style": "Steps"}, {"style": "[Basic Paragraph]"}, {"style": "Steps"}, {"style": "Dots"}],
            "chars": [{"len": 24, "style": "[None]"}]}));
        let out = TextEngine::new(&d, &p, 1.0).convert_story(&s, &[None], &[], &mut Notes::default());
        let h = &out[0];
        assert!(h.contains(">i.\u{2002}one"), "{h}");
        assert!(h.contains(">ii.\u{2002}two"), "{h}");
        // A plain paragraph restarts the list.
        assert!(h.contains(">i.\u{2002}three"), "{h}");
        assert!(h.contains(">\u{2022}\u{2002}item"), "{h}");
    }

    #[test]
    fn footnotes_get_a_mark_and_a_block_after_the_frame_text() {
        let d = doc(json!({"styles": {"paragraph": [{"name": "[Basic Paragraph]"}]}}));
        let p = Paint::new(vec![]);
        let s = story(json!({"id": 1, "text": "Fact\u{E00A} here", "frames": [1], "paras": [{"style": "[Basic Paragraph]"}],
            "chars": [{"len": 12, "style": "[None]"}],
            "notes": [{"id": 1, "text": {"id": 0, "text": "Source: a book", "paras": [{"style": "[Basic Paragraph]"}], "chars": [{"len": 14, "style": "[None]"}]}}]}));
        let out = TextEngine::new(&d, &p, 1.0).convert_story(&s, &[None], &[], &mut Notes::default());
        assert!(out[0].contains("Fact<sup>1</sup> here"), "{}", out[0]);
        assert!(out[0].contains("<sup>1</sup>\u{2002}Source: a book"), "{}", out[0]);
    }

    #[test]
    fn a_threaded_story_is_cut_between_frames() {
        let d = doc(json!({"styles": {"paragraph": [
            {"name": "[Basic Paragraph]"},
            {"name": "Body", "chars": {"size": 10.0, "leading": {"kind": "points", "value": 12.0}}}
        ]}}));
        let p = Paint::new(vec![]);
        // Ten 1-line paragraphs; each frame holds about four lines.
        let text = (1..=10).map(|i| format!("Paragraph {i}")).collect::<Vec<_>>().join("\n");
        let paras: Vec<_> = (0..10).map(|_| json!({"style": "Body"})).collect();
        let s = story(json!({"id": 1, "text": text, "frames": [1, 2, 3], "paras": paras, "chars": [{"len": text.len(), "style": "[None]"}]}));
        let g = FrameGeom { width: 200.0, height: 52.0, columns: 1, gutter: 12.0, inset: [0.0; 4] };
        let mut notes = Notes::default();
        let out = TextEngine::new(&d, &p, 1.0).convert_story(&s, &[Some(g.clone()), Some(g), None], &[], &mut notes);
        assert_eq!(out.len(), 3);
        let counts: Vec<usize> = out.iter().map(|h| h.matches("Paragraph").count()).collect();
        assert_eq!(counts.iter().sum::<usize>(), 10, "{counts:?}");
        assert!(counts[0] >= 3 && counts[0] <= 4, "{counts:?}");
        assert!(out[0].contains("Paragraph 1<") && !out[0].contains("Paragraph 10"));
        assert!(out[2].contains("Paragraph 10"));
        assert!(notes.warnings.iter().any(|w| w.contains("estimated")));
    }

    #[test]
    fn frame_breaks_are_exact() {
        let d = doc(json!({"styles": {"paragraph": [{"name": "[Basic Paragraph]"}]}}));
        let p = Paint::new(vec![]);
        let s = story(json!({"id": 1, "text": "first\u{E003}\nsecond", "frames": [1, 2], "paras": [{"style": "[Basic Paragraph]"}, {"style": "[Basic Paragraph]"}],
            "chars": [{"len": 15, "style": "[None]"}]}));
        let g = FrameGeom { width: 500.0, height: 500.0, columns: 1, gutter: 12.0, inset: [0.0; 4] };
        let out = TextEngine::new(&d, &p, 1.0).convert_story(&s, &[Some(g.clone()), Some(g)], &[], &mut Notes::default());
        assert!(out[0].contains("first") && !out[0].contains("second"), "{out:?}");
        assert!(out[1].contains("second") && !out[1].contains("first"));
    }

    #[test]
    fn a_table_becomes_html() {
        let d = doc(json!({"swatches": [{"name": "[None]", "value": {"kind": "none"}}, {"name": "Ink", "value": {"kind": "color", "color": {"model": "rgb", "r": 0, "g": 0, "b": 1}}}],
            "styles": {"paragraph": [{"name": "[Basic Paragraph]"}]}}));
        let p = paint_for(&d);
        let cell = |t: &str, fill: &str| json!({"text": {"id": 0, "text": t, "paras": [{"style": "[Basic Paragraph]"}], "chars": [{"len": t.len(), "style": "[None]"}]}, "fill": fill,
            "strokes": [{"weight": 0.5, "color": "Ink", "tint": 1.0}, {"weight": 0.0}, {"weight": 0.5, "color": "Ink", "tint": 1.0}, {"weight": 0.0}]});
        let s = story(json!({"id": 1, "text": "\u{E009}", "frames": [1], "paras": [{"style": "[Basic Paragraph]", "table": 7}], "chars": [{"len": 3, "style": "[None]"}],
            "tables": {"7": {"id": 7, "rows": [{"height": 3, "kind": "header"}, {"height": 3, "kind": "body"}], "columns": [{"width": 80}, {"width": 60}],
                "cells": [cell("Head A", "Ink"), cell("Head B", "Ink"), cell("a", "[None]"), cell("b", "[None]")], "options": {}}}}));
        let mut notes = Notes::default();
        let out = engine(&d, &p).convert_story(&s, &[None], &[], &mut notes);
        let h = &out[0];
        assert!(h.starts_with("<table "), "{h}");
        assert!(h.contains("<col style=\"width:80px\"/>") && h.contains("width:140px"));
        assert!(h.contains("background-color:#0000ff"), "{h}");
        assert!(h.contains("border-top:0.5px solid #0000ff") && !h.contains("border-left"));
        assert!(h.matches("<tr>").count() == 2 && h.matches("<td ").count() == 4);
        assert_eq!(notes.converted.get("table"), Some(&1));
    }

    #[test]
    fn labels_languages_and_fonts() {
        assert_eq!(number_label("lowerRoman", 4), "iv");
        assert_eq!(number_label("upperLetters", 28), "BB");
        assert_eq!(number_label("arabicLeadingZero", 3), "03");
        assert_eq!(number_label("symbols", 2), "\u{2020}");
        assert_eq!(lang_tag("English: USA").as_deref(), Some("en-US"));
        assert_eq!(lang_tag("de_DE").as_deref(), Some("de-DE"));
        assert_eq!(lang_tag("[No Language]"), None);
        assert_eq!(weight_style("Bold Italic"), (700, true));
        assert_eq!(weight_style("Semibold"), (600, false));
        assert_eq!(weight_style("ExtraLight"), (200, false));
        assert_eq!(font_stack("Source Sans 3"), "'Source Sans 3',sans-serif");
        assert_eq!(font_stack("JetBrains Mono"), "'JetBrains Mono',monospace");
        assert_eq!(font_stack(""), "serif");
    }
}
