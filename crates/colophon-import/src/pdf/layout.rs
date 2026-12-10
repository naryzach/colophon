//! Text layout: from a stream of positioned glyphs to lines, and from lines to paragraphs.
//!
//! The PDF interpreter hands over one glyph at a time with its origin on the baseline. A PDF has no
//! notion of words, lines or paragraphs, so this module rebuilds them from geometry:
//!
//! 1. **Lines.** Glyphs are read in content-stream order (which is almost always reading order) and
//!    appended to the open line whose baseline they sit on. A big horizontal jump starts a new line,
//!    which is what keeps table cells and columns apart. Word gaps become spaces.
//! 2. **Blocks.** A line joins the block of the line above it when the spacing, type size and
//!    alignment (left edge, center or right edge) fit. Each block becomes one text box.
//! 3. **Paragraphs.** Inside a block, a larger gap, an indent after a full line or a bullet starts a new
//!    `<p>`; ordinary wraps are re-joined (a hyphen at the end of a line is removed when the word continues).
//!
//! Everything here is pure (no PDF types), so it is unit-tested with synthetic glyphs.

use colophon_core::geom::{Color, Rect};
use colophon_core::xhtml::escape_text;

/// What the importer needs to know about a font to describe it in CSS.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FontInfo {
    /// A `font-family` value such as `'Avenir Next', sans-serif`.
    pub css: String,
    pub bold: bool,
    pub italic: bool,
}

/// One positioned glyph in book pixels (origin top-left, y down).
#[derive(Debug, Clone)]
pub(crate) struct GlyphRec {
    pub ch: String,
    /// Origin on the baseline.
    pub x: f32,
    pub y: f32,
    /// Direction of the baseline in degrees, clockwise (CSS convention); 0 is left to right.
    pub angle: f32,
    pub size: f32,
    /// Advance along the baseline, when the font reports one.
    pub adv: Option<f32>,
    pub font: u32,
    pub color: Color,
    /// Render mode 3 text (the OCR layer of a scan): kept as text, never drawn.
    pub invisible: bool,
    /// Position in the content stream, used to keep the stacking order.
    pub seq: u32,
}

/// A stretch of text in one style.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Run {
    pub text: String,
    pub font: u32,
    pub size: f32,
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
}

/// A line of text: runs along one baseline.
#[derive(Debug, Clone)]
pub(crate) struct Line {
    pub runs: Vec<Run>,
    /// Origin of the first glyph.
    pub x: f32,
    pub y: f32,
    pub angle: f32,
    /// Length along the baseline.
    pub len: f32,
    /// Type size of the line (the size most of its characters have).
    pub size: f32,
    pub seq: u32,
    pub invisible: bool,
}

impl Line {
    pub fn x1(&self) -> f32 {
        self.x + self.len
    }

    pub fn is_horizontal(&self) -> bool {
        self.angle.abs() < 2.0
    }

    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }

}

/// Offset of the baseline from the top of a line box of height `line_height * size` (CSS places the
/// glyphs' ascent + descent in the middle of the line box).
pub(crate) fn baseline_offset(size: f32, line_height: f32) -> f32 {
    size * (0.5 * (line_height - 1.12) + 0.9)
}

fn is_space(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_whitespace())
}

fn clean(ch: &str) -> String {
    ch.chars().filter(|c| !c.is_control() && *c != '\u{ad}' && *c != '\u{200b}' && *c != '\u{feff}').collect()
}

struct Builder {
    runs: Vec<Run>,
    angle: f32,
    sin: f32,
    cos: f32,
    /// Baseline position across the line.
    perp: f32,
    along_start: f32,
    along_end: f32,
    /// End of the last non-space glyph.
    ink_end: f32,
    size_max: f32,
    origin: (f32, f32),
    seq: u32,
    invisible: bool,
    last_space: bool,
}

impl Builder {
    fn new(g: &GlyphRec) -> Builder {
        let (sin, cos) = g.angle.to_radians().sin_cos();
        let (a, p) = (g.x * cos + g.y * sin, -g.x * sin + g.y * cos);
        Builder { runs: vec![], angle: g.angle, sin, cos, perp: p, along_start: a, along_end: a, ink_end: a, size_max: g.size, origin: (g.x, g.y), seq: g.seq, invisible: g.invisible, last_space: true }
    }

    fn frame(&self, g: &GlyphRec) -> (f32, f32) {
        (g.x * self.cos + g.y * self.sin, -g.x * self.sin + g.y * self.cos)
    }

    fn accepts(&self, g: &GlyphRec) -> bool {
        if g.invisible != self.invisible || (g.angle - self.angle).abs() > 3.0 {
            return false;
        }
        let (a, p) = self.frame(g);
        let size = self.size_max.max(g.size);
        let gap = a - self.along_end;
        (p - self.perp).abs() <= 0.35 * size.min(self.size_max.min(g.size) * 1.6) && gap >= -0.6 * g.size.min(self.size_max) && gap <= 2.2 * size
    }

    fn push(&mut self, g: &GlyphRec, fonts: &[FontInfo]) {
        let text = clean(&g.ch);
        let (a, _) = self.frame(g);
        let adv = g.adv.unwrap_or(g.size * 0.5).max(0.0);
        if is_space(&text) {
            if !self.last_space && !self.runs.is_empty() {
                self.push_text(" ", g, fonts);
                self.last_space = true;
            }
            self.along_end = self.along_end.max(a + adv);
            return;
        }
        if text.is_empty() {
            return;
        }
        let gap = a - self.along_end;
        if !self.last_space && gap > 0.2 * g.size && !self.runs.is_empty() {
            self.push_text(" ", g, fonts);
        }
        if self.runs.is_empty() {
            self.along_start = a;
            self.origin = (g.x, g.y);
        }
        self.push_text(&text, g, fonts);
        self.last_space = false;
        self.along_end = (a + adv).max(self.along_end);
        self.ink_end = self.along_end;
        self.size_max = self.size_max.max(g.size);
    }

    fn push_text(&mut self, text: &str, g: &GlyphRec, fonts: &[FontInfo]) {
        let f = fonts.get(g.font as usize);
        let (bold, italic) = f.map_or((false, false), |f| (f.bold, f.italic));
        if let Some(last) = self.runs.last_mut() {
            let same_size = (last.size - g.size).abs() <= 0.04 * g.size.max(last.size);
            if last.font == g.font && same_size && last.color == g.color && last.bold == bold && last.italic == italic {
                last.text.push_str(text);
                return;
            }
        }
        self.runs.push(Run { text: text.to_string(), font: g.font, size: g.size, color: g.color, bold, italic });
    }

    fn finish(mut self) -> Option<Line> {
        // Trailing space belongs to nothing.
        if let Some(last) = self.runs.last_mut() {
            let trimmed = last.text.trim_end().len();
            last.text.truncate(trimmed);
        }
        self.runs.retain(|r| !r.text.is_empty());
        if self.runs.is_empty() {
            return None;
        }
        let mut by_size: Vec<(f32, usize)> = vec![];
        for r in &self.runs {
            let n = r.text.chars().count();
            match by_size.iter_mut().find(|(s, _)| (s - r.size).abs() <= 0.04 * r.size) {
                Some(e) => e.1 += n,
                None => by_size.push((r.size, n)),
            }
        }
        let size = by_size.iter().max_by_key(|(_, n)| *n).map_or(self.size_max, |(s, _)| *s);
        Some(Line { runs: self.runs, x: self.origin.0, y: self.origin.1, angle: self.angle, len: (self.ink_end - self.along_start).max(0.0), size, seq: self.seq, invisible: self.invisible })
    }
}

/// Builds lines from glyphs in content-stream order.
pub(crate) fn lines(glyphs: &[GlyphRec], fonts: &[FontInfo]) -> Vec<Line> {
    let mut open: Vec<Builder> = vec![];
    let mut done: Vec<Builder> = vec![];
    for g in glyphs {
        if g.size <= 0.0 || !g.x.is_finite() || !g.y.is_finite() {
            continue;
        }
        let found = open.iter().rposition(|b| b.accepts(g));
        match found {
            Some(i) => open[i].push(g, fonts),
            None => {
                // Keep a small window of open lines; older ones are complete.
                if open.len() >= 8 {
                    done.push(open.remove(0));
                }
                let mut b = Builder::new(g);
                b.push(g, fonts);
                open.push(b);
            }
        }
    }
    done.extend(open);
    let mut out: Vec<Line> = done.into_iter().filter_map(Builder::finish).collect();
    out.sort_by_key(|l| l.seq);
    out
}

/// Groups horizontal lines into blocks (indexes into `lines`, top to bottom). Rotated lines are not grouped.
pub(crate) fn blocks(lines: &[Line]) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].is_horizontal()).collect();
    order.sort_by(|&a, &b| lines[a].y.total_cmp(&lines[b].y).then(lines[a].x.total_cmp(&lines[b].x)));
    let mut next: Vec<Option<usize>> = vec![None; lines.len()];
    let mut has_prev = vec![false; lines.len()];

    for (pos, &j) in order.iter().enumerate() {
        let lj = &lines[j];
        let mut best: Option<(f32, usize)> = None;
        for &i in order[..pos].iter().rev() {
            let li = &lines[i];
            let s = li.size.max(lj.size);
            let dy = lj.y - li.y;
            if dy > 2.8 * s {
                break;
            }
            if next[i].is_some() || li.invisible != lj.invisible || dy < 0.25 * s || dy > 2.4 * s {
                continue;
            }
            let ratio = lj.size / li.size;
            if !(0.8..=1.25).contains(&ratio) {
                continue;
            }
            let overlap = li.x1().min(lj.x1()) - li.x.max(lj.x);
            if overlap < 0.3 * li.len.min(lj.len).max(1.0) && overlap < 2.0 * s {
                continue;
            }
            let left = (lj.x - li.x).abs() <= 0.9 * s;
            let indent = lj.x < li.x && li.x - lj.x <= 3.0 * s || lj.x > li.x && lj.x - li.x <= 3.0 * s && li.len > 12.0 * s;
            let center = ((li.x + li.x1()) - (lj.x + lj.x1())).abs() <= 2.0 * s && (li.x - lj.x).abs() > 0.9 * s;
            let right = (li.x1() - lj.x1()).abs() <= 0.9 * s && (li.x - lj.x).abs() > 0.9 * s;
            if !(left || indent || center || right) {
                continue;
            }
            if best.is_none_or(|(d, _)| dy < d) {
                best = Some((dy, i));
            }
        }
        if let Some((_, i)) = best {
            next[i] = Some(j);
            has_prev[j] = true;
        }
    }

    let mut out = vec![];
    for &i in &order {
        if has_prev[i] {
            continue;
        }
        let mut chain = vec![i];
        let mut cur = i;
        while let Some(n) = next[cur] {
            chain.push(n);
            cur = n;
        }
        out.push(chain);
    }
    // Stacking and reading order follow the content stream.
    out.sort_by_key(|c| c.iter().map(|&i| lines[i].seq).min().unwrap_or(0));
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
}

/// A finished text box, ready to become an object.
#[derive(Debug, Clone)]
pub(crate) struct TextOut {
    pub html: String,
    pub frame: Rect,
    pub rotation: f32,
    pub family: String,
    pub size: f32,
    pub color: Color,
    pub line_height: f32,
    pub single_line: bool,
    pub seq: u32,
    pub invisible: bool,
    /// The first words, for naming the object.
    pub preview: String,
}

fn starts_bullet(text: &str) -> bool {
    let t = text.trim_start();
    let mut it = t.chars();
    match it.next() {
        Some('•' | '▪' | '■' | '◦' | '●' | '·' | '–' | '—' | '-' | '*' | '○' | '►' | '➢') => it.next().is_none_or(char::is_whitespace),
        Some(c) if c.is_ascii_digit() => {
            let rest: String = t.chars().skip_while(char::is_ascii_digit).take(2).collect();
            rest.starts_with(". ") || rest.starts_with(") ")
        }
        _ => false,
    }
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

fn preview(mut s: String) -> String {
    if let Some((i, _)) = s.char_indices().nth(32) {
        s.truncate(i);
        s.push('…');
    }
    s
}

fn css_len(v: f32) -> String {
    colophon_core::geom::fmt_num(v)
}

fn push_run(out: &mut String, r: &Run, base_family: &str, base_size: f32, base_color: Color, fonts: &[FontInfo]) {
    let family = fonts.get(r.font as usize).map_or("", |f| f.css.as_str());
    let mut style = String::new();
    if !family.is_empty() && family != base_family {
        style.push_str(&format!("font-family:{family};"));
    }
    if (r.size - base_size).abs() > 0.06 * base_size {
        style.push_str(&format!("font-size:{}px;", css_len(r.size)));
    }
    if r.color != base_color {
        style.push_str(&format!("color:{};", r.color.css()));
    }
    let mut text = escape_text(&r.text);
    if r.bold {
        text = format!("<b>{text}</b>");
    }
    if r.italic {
        text = format!("<i>{text}</i>");
    }
    if style.is_empty() {
        out.push_str(&text);
    } else {
        out.push_str(&format!("<span style=\"{}\">{text}</span>", style.replace('"', "'")));
    }
}

/// The dominant (most characters) family, size and color of some lines.
fn dominant(lines: &[&Line], fonts: &[FontInfo]) -> (String, f32, Color) {
    let mut tally: Vec<(String, f32, Color, usize)> = vec![];
    for l in lines {
        for r in &l.runs {
            let fam = fonts.get(r.font as usize).map_or(String::new(), |f| f.css.clone());
            let n = r.text.chars().count();
            match tally.iter_mut().find(|(f, s, c, _)| *f == fam && (s - r.size).abs() <= 0.06 * r.size && *c == r.color) {
                Some(e) => e.3 += n,
                None => tally.push((fam, r.size, r.color, n)),
            }
        }
    }
    tally.into_iter().max_by_key(|e| e.3).map_or((String::new(), 16.0, Color::BLACK), |(f, s, c, _)| (f, s, c))
}

/// Joins `a` and `b` (the text of two wrapped lines), dropping a soft hyphen.
fn join_wrapped(a: &mut Vec<Run>, b: &[Run]) {
    let mut b: Vec<Run> = b.to_vec();
    let a_last = a.last().and_then(|r| r.text.chars().rev().nth(1).zip(r.text.chars().last()));
    let b_first = b.first().and_then(|r| r.text.chars().next());
    if let (Some((before, '-')), Some(next)) = (a_last, b_first)
        && before.is_lowercase()
        && next.is_lowercase()
    {
        if let Some(last) = a.last_mut() {
            last.text.pop();
        }
        a.append(&mut b);
        return;
    }
    if let Some(last) = a.last_mut()
        && !last.text.ends_with(' ')
    {
        last.text.push(' ');
    }
    a.append(&mut b);
}

fn runs_html(runs: &[Run], family: &str, size: f32, color: Color, fonts: &[FontInfo]) -> String {
    let mut s = String::new();
    // Merge neighbors that ended up identical after joining.
    let mut merged: Vec<Run> = vec![];
    for r in runs {
        match merged.last_mut() {
            Some(l) if l.font == r.font && (l.size - r.size).abs() <= 0.04 * r.size && l.color == r.color && l.bold == r.bold && l.italic == r.italic => l.text.push_str(&r.text),
            _ => merged.push(r.clone()),
        }
    }
    for r in &merged {
        push_run(&mut s, r, family, size, color, fonts);
    }
    s
}

/// Renders a block of horizontal lines (top to bottom) as one text box.
pub(crate) fn render_block(lines: &[&Line], fonts: &[FontInfo]) -> TextOut {
    let first = lines[0];
    let (family, size, color) = dominant(lines, fonts);
    let x0 = lines.iter().map(|l| l.x).fold(f32::MAX, f32::min);
    let x1 = lines.iter().map(|l| l.x1()).fold(f32::MIN, f32::max);
    let width = (x1 - x0).max(1.0);

    // Left-aligned: every line starts where the first does, or where the second does (the first has an indent).
    let flush_left = lines.iter().skip(1).all(|l| (l.x - lines[0].x).abs() <= 0.9 * size) || (lines.len() > 2 && lines.iter().skip(2).all(|l| (l.x - lines[1].x).abs() <= 0.9 * size));
    let align = if lines.len() < 2 || flush_left {
        Align::Left
    } else if lines.iter().all(|l| ((l.x + l.x1()) - (first.x + first.x1())).abs() <= 1.2 * size) {
        Align::Center
    } else if lines.iter().all(|l| (l.x1() - first.x1()).abs() <= 0.9 * size) {
        Align::Right
    } else {
        Align::Left
    };

    let gaps: Vec<f32> = lines.windows(2).map(|w| w[1].y - w[0].y).collect();
    let pitch = median(gaps.clone()).unwrap_or(size * 1.2).clamp(size * 0.9, size * 2.6);
    let line_height = (pitch / size).clamp(0.9, 2.6);

    // Paragraph segmentation.
    let mut paragraphs: Vec<(Vec<Run>, f32)> = vec![]; // (runs, extra space before in px)
    let mut cur: Vec<Run> = vec![];
    let mut cur_gap = 0.0f32;
    let left = lines.iter().map(|l| l.x).fold(f32::MAX, f32::min);
    for (i, l) in lines.iter().enumerate() {
        if i == 0 {
            cur = l.runs.clone();
            continue;
        }
        let prev = lines[i - 1];
        let gap = l.y - prev.y;
        let extra = (gap - pitch).max(0.0);
        let prev_full = prev.x1() >= x1 - 2.5 * size;
        let new_para = align == Align::Left
            && (starts_bullet(&l.text())
                || extra > 0.35 * size
                || (l.x - left > 0.9 * size && prev_full && (l.x - prev.x) > 0.9 * size));
        if new_para {
            paragraphs.push((std::mem::take(&mut cur), cur_gap));
            cur = l.runs.clone();
            cur_gap = extra;
        } else if align == Align::Left && prev.x1() >= x1 - 4.0 * size {
            join_wrapped(&mut cur, &l.runs);
        } else {
            // A short line in a left-aligned block, or any line of a centered / right-aligned block, keeps its break.
            cur.push(Run { text: "\u{1}".into(), font: l.runs[0].font, size: l.runs[0].size, color: l.runs[0].color, bold: false, italic: false });
            cur.extend(l.runs.iter().cloned());
        }
    }
    paragraphs.push((cur, cur_gap));

    let text_align = match align {
        Align::Left => "",
        Align::Center => "text-align:center;",
        Align::Right => "text-align:right;",
    };
    let mut html = String::new();
    let mut extra_total = 0.0;
    for (runs, gap_before) in &paragraphs {
        // `\u{1}` marks a forced break between runs.
        let mut parts: Vec<&[Run]> = vec![];
        let mut start = 0;
        for (i, r) in runs.iter().enumerate() {
            if r.text == "\u{1}" {
                parts.push(&runs[start..i]);
                start = i + 1;
            }
        }
        parts.push(&runs[start..]);
        let body: Vec<String> = parts.iter().map(|p| runs_html(p, &family, size, color, fonts)).collect();
        extra_total += gap_before;
        let margin = if html.is_empty() { 0.0 } else { *gap_before };
        html.push_str(&format!("<p style=\"margin:{}px 0 0;{text_align}\">{}</p>", css_len(margin), body.join("<br>")));
    }

    // Geometry. The box is a little wider than the text so a substitute font does not re-wrap it.
    let slack = (0.05 * width).max(size * 0.5);
    let (fx, fw) = match align {
        Align::Left => (x0, width + slack),
        Align::Center => (x0 - slack / 2.0, width + slack),
        Align::Right => (x0 - slack, width + slack),
    };
    let top = first.y - baseline_offset(size, line_height);
    let n_lines = lines.len() as f32;
    let height = n_lines * pitch + extra_total + 0.3 * size;
    TextOut {
        html,
        frame: Rect::new(fx, top, fw, height),
        rotation: 0.0,
        family,
        size,
        color,
        line_height,
        single_line: lines.len() == 1,
        seq: lines.iter().map(|l| l.seq).min().unwrap_or(0),
        invisible: first.invisible,
        preview: preview(lines.iter().map(|l| l.text()).collect::<Vec<_>>().join(" ")),
    }
}

/// Renders one line (any angle) as its own box.
pub(crate) fn render_line(l: &Line, fonts: &[FontInfo]) -> TextOut {
    let (family, size, color) = dominant(&[l], fonts);
    let line_height = 1.2;
    let body = runs_html(&l.runs, &family, size, color, fonts);
    let slack = size * 0.5;
    let w = l.len + slack;
    let h = size * line_height;
    let off = baseline_offset(size, line_height);
    // The box is laid out in the line's own frame; rotating about its center gives the frame in page space.
    let (sin, cos) = l.angle.to_radians().sin_cos();
    let center_local = (w / 2.0, h / 2.0 - off);
    let cx = l.x + center_local.0 * cos - center_local.1 * sin;
    let cy = l.y + center_local.0 * sin + center_local.1 * cos;
    TextOut {
        html: format!("<p style=\"margin:0;\">{body}</p>"),
        frame: Rect::new(cx - w / 2.0, cy - h / 2.0, w, h),
        rotation: if l.is_horizontal() { 0.0 } else { l.angle },
        family,
        size,
        color,
        line_height,
        single_line: true,
        seq: l.seq,
        invisible: l.invisible,
        preview: preview(l.text()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> Vec<FontInfo> {
        vec![FontInfo { css: "'Test', sans-serif".into(), bold: false, italic: false }, FontInfo { css: "'Test', sans-serif".into(), bold: true, italic: false }]
    }

    /// Lays text out left to right with an average advance of `0.5 * size` per character.
    fn text_at(out: &mut Vec<GlyphRec>, s: &str, x: f32, y: f32, size: f32, font: u32, seq: &mut u32) {
        let mut cx = x;
        for ch in s.chars() {
            out.push(GlyphRec { ch: ch.to_string(), x: cx, y, angle: 0.0, size, adv: Some(size * 0.5), font, color: Color::BLACK, invisible: false, seq: *seq });
            *seq += 1;
            cx += size * 0.5;
        }
    }

    fn plain(l: &Line) -> String {
        l.text()
    }

    #[test]
    fn glyphs_on_one_baseline_make_one_line_with_spaces() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        text_at(&mut g, "Hello", 10.0, 100.0, 20.0, 0, &mut seq);
        // A gap wider than a fifth of an em is a word break even without a space glyph.
        text_at(&mut g, "World", 10.0 + 5.0 * 10.0 + 6.0, 100.0, 20.0, 0, &mut seq);
        let l = lines(&g, &f);
        assert_eq!(l.len(), 1);
        assert_eq!(plain(&l[0]), "Hello World");
        assert!((l[0].len - 106.0).abs() < 0.01, "{}", l[0].len);
        assert_eq!(l[0].size, 20.0);
    }

    #[test]
    fn explicit_space_glyphs_are_not_doubled() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        text_at(&mut g, "ab cd", 0.0, 50.0, 10.0, 0, &mut seq);
        let l = lines(&g, &f);
        assert_eq!(plain(&l[0]), "ab cd");
    }

    #[test]
    fn a_large_jump_starts_a_new_line_so_columns_stay_apart() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        text_at(&mut g, "left", 10.0, 100.0, 10.0, 0, &mut seq);
        text_at(&mut g, "right", 300.0, 100.0, 10.0, 0, &mut seq);
        let l = lines(&g, &f);
        assert_eq!(l.len(), 2);
        assert_eq!(plain(&l[0]), "left");
        assert_eq!(plain(&l[1]), "right");
    }

    #[test]
    fn style_changes_split_runs_and_bold_becomes_a_tag() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        text_at(&mut g, "plain ", 0.0, 50.0, 10.0, 0, &mut seq);
        text_at(&mut g, "bold", 30.0, 50.0, 10.0, 1, &mut seq);
        let l = lines(&g, &f);
        assert_eq!(l[0].runs.len(), 2);
        let out = render_line(&l[0], &f);
        assert!(out.html.contains("<b>bold</b>"), "{}", out.html);
    }

    #[test]
    fn wrapped_lines_become_one_paragraph_and_hyphens_are_joined() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        text_at(&mut g, "The quick brown fox jumps over the lazy dog and the brown-", 50.0, 100.0, 10.0, 0, &mut seq);
        text_at(&mut g, "ish cat naps.", 50.0, 112.0, 10.0, 0, &mut seq);
        let l = lines(&g, &f);
        assert_eq!(l.len(), 2);
        let b = blocks(&l);
        assert_eq!(b, vec![vec![0, 1]]);
        let refs: Vec<&Line> = b[0].iter().map(|&i| &l[i]).collect();
        let out = render_block(&refs, &f);
        assert!(out.html.contains("brownish cat naps."), "{}", out.html);
        assert!(!out.html.contains("<br>"), "{}", out.html);
        assert_eq!(out.html.matches("<p ").count(), 1);
        assert_eq!(out.size, 10.0);
        assert!(out.frame.w > 280.0 && out.frame.x == 50.0);
        assert!(!out.single_line);
    }

    #[test]
    fn a_gap_larger_than_the_line_pitch_starts_a_new_paragraph() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        for (i, y) in [100.0, 112.0, 124.0, 142.0, 154.0].iter().enumerate() {
            text_at(&mut g, &format!("line number {i} of the text goes right to the edge ok"), 50.0, *y, 10.0, 0, &mut seq);
        }
        let l = lines(&g, &f);
        let b = blocks(&l);
        assert_eq!(b.len(), 1);
        let refs: Vec<&Line> = b[0].iter().map(|&i| &l[i]).collect();
        let out = render_block(&refs, &f);
        assert_eq!(out.html.matches("<p ").count(), 2, "{}", out.html);
        assert!(out.html.contains("margin:6px 0 0"), "{}", out.html);
    }

    #[test]
    fn bullets_start_paragraphs() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        text_at(&mut g, "• first item", 50.0, 100.0, 10.0, 0, &mut seq);
        text_at(&mut g, "• second item here", 50.0, 112.0, 10.0, 0, &mut seq);
        let l = lines(&g, &f);
        let b = blocks(&l);
        assert_eq!(b.len(), 1);
        let refs: Vec<&Line> = b[0].iter().map(|&i| &l[i]).collect();
        let out = render_block(&refs, &f);
        assert_eq!(out.html.matches("<p ").count(), 2, "{}", out.html);
    }

    #[test]
    fn centered_lines_keep_their_breaks_and_stay_centered() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        // Two centered lines around x = 500.
        text_at(&mut g, "A Title", 500.0 - 17.5, 100.0, 10.0, 0, &mut seq);
        text_at(&mut g, "and a longer subtitle", 500.0 - 52.5, 114.0, 10.0, 0, &mut seq);
        let l = lines(&g, &f);
        let b = blocks(&l);
        assert_eq!(b.len(), 1);
        let refs: Vec<&Line> = b[0].iter().map(|&i| &l[i]).collect();
        let out = render_block(&refs, &f);
        assert!(out.html.contains("text-align:center"), "{}", out.html);
        assert!(out.html.contains("<br>"), "{}", out.html);
        assert!((out.frame.x + out.frame.w / 2.0 - 500.0).abs() < 0.01, "{:?}", out.frame);
    }

    #[test]
    fn different_sizes_and_far_apart_lines_do_not_merge() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        text_at(&mut g, "Heading", 50.0, 100.0, 24.0, 1, &mut seq);
        text_at(&mut g, "Body text under the heading", 50.0, 130.0, 10.0, 0, &mut seq);
        text_at(&mut g, "Far away", 50.0, 400.0, 10.0, 0, &mut seq);
        let l = lines(&g, &f);
        assert_eq!(blocks(&l).len(), 3);
    }

    #[test]
    fn two_columns_are_two_blocks() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        for y in [100.0, 112.0, 124.0] {
            text_at(&mut g, "column one text here", 50.0, y, 10.0, 0, &mut seq);
        }
        for y in [100.0, 112.0, 124.0] {
            text_at(&mut g, "column two text here", 400.0, y, 10.0, 0, &mut seq);
        }
        let l = lines(&g, &f);
        let b = blocks(&l);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].len(), 3);
        assert!(l[b[0][0]].x < 100.0 && l[b[1][0]].x > 300.0);
    }

    #[test]
    fn rotated_text_gets_a_rotated_box() {
        let f = fonts();
        let mut g = vec![];
        // Text running downwards (90 degrees clockwise): origin moves in +y.
        for (i, ch) in "side".chars().enumerate() {
            g.push(GlyphRec { ch: ch.to_string(), x: 40.0, y: 100.0 + 5.0 * i as f32, angle: 90.0, size: 10.0, adv: Some(5.0), font: 0, color: Color::BLACK, invisible: false, seq: i as u32 });
        }
        let l = lines(&g, &f);
        assert_eq!(l.len(), 1);
        assert!(!l[0].is_horizontal());
        assert!((l[0].len - 20.0).abs() < 0.01, "{}", l[0].len);
        let out = render_line(&l[0], &f);
        assert_eq!(out.rotation, 90.0);
        // The unrotated box is 25 x 12; turned clockwise its top edge faces right, so the box sits right of the baseline origin.
        let cx = out.frame.x + out.frame.w / 2.0;
        let cy = out.frame.y + out.frame.h / 2.0;
        assert!((cy - (100.0 + 12.5)).abs() < 0.01, "{cy}");
        assert!(cx > 40.0 && cx < 50.0, "{cx}");
    }

    #[test]
    fn invisible_text_is_kept_apart_from_visible_text() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        text_at(&mut g, "seen", 10.0, 50.0, 10.0, 0, &mut seq);
        let mut hidden = vec![];
        text_at(&mut hidden, "ocr", 40.0, 50.0, 10.0, 0, &mut seq);
        for h in &mut hidden {
            h.invisible = true;
        }
        g.extend(hidden);
        let l = lines(&g, &f);
        assert_eq!(l.len(), 2);
        assert!(!l[0].invisible && l[1].invisible);
    }

    #[test]
    fn control_characters_and_empty_glyphs_are_dropped() {
        let f = fonts();
        let g = vec![
            GlyphRec { ch: "\u{0}".into(), x: 0.0, y: 10.0, angle: 0.0, size: 10.0, adv: Some(5.0), font: 0, color: Color::BLACK, invisible: false, seq: 0 },
            GlyphRec { ch: "a\u{ad}".into(), x: 5.0, y: 10.0, angle: 0.0, size: 10.0, adv: Some(5.0), font: 0, color: Color::BLACK, invisible: false, seq: 1 },
        ];
        let l = lines(&g, &f);
        assert_eq!(plain(&l[0]), "a");
    }

    #[test]
    fn markup_in_text_is_escaped() {
        let f = fonts();
        let mut g = vec![];
        let mut seq = 0;
        text_at(&mut g, "a<b & c", 0.0, 10.0, 10.0, 0, &mut seq);
        let l = lines(&g, &f);
        let out = render_line(&l[0], &f);
        assert!(out.html.contains("a&lt;b &amp; c"), "{}", out.html);
    }

    #[test]
    fn baseline_offset_is_between_ascent_and_line_height() {
        let o = baseline_offset(10.0, 1.2);
        assert!(o > 8.0 && o < 12.0);
    }
}
