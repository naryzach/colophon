//! Spreads and master spreads: which pages a spread holds, which items land on which page,
//! and how masters (with their per-page overrides) become Colophon masters.

use super::affine::{Affine, Bounds};
use super::items::{Ctx, Placed};
use super::{Shared, State};
use colophon_core::*;
use roxmltree::Node;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub(crate) struct PageGeom {
    pub self_id: String,
    /// The page label (`1`, `iv`, ...).
    pub name: String,
    /// Page rectangle in spread space, px.
    pub rect: Bounds,
    /// Self of the master spread applied (without any `MasterSpread/` prefix), when one is.
    pub master: Option<String>,
    /// Master items this page has overridden (their Selfs).
    pub overrides: Vec<String>,
    pub right_side: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct SpreadGeom {
    pub pages: Vec<PageGeom>,
    pub show_master: bool,
}

/// Normalizes an object reference: `MasterSpread/ub1` and `ub1` both become `ub1`.
pub(crate) fn norm_ref(s: &str) -> Option<String> {
    let s = s.trim().rsplit('/').next().unwrap_or("").trim();
    (!s.is_empty() && s != "n").then(|| s.to_string())
}

/// `node` is the `Spread` (or `MasterSpread`) element.
pub(crate) fn geometry(sh: &Shared, node: Node) -> SpreadGeom {
    let mut pages = vec![];
    for p in node.children().filter(|c| c.is_element() && c.tag_name().name() == "Page") {
        let nums: Vec<f64> = p.attribute("GeometricBounds").unwrap_or("").split_whitespace().filter_map(|v| v.parse().ok()).collect();
        let [t, l, b, r] = nums.as_slice() else { continue };
        let m = Affine::parse(p.attribute("ItemTransform")).then(&Affine::scale(sh.k));
        let rect = Bounds { l: *l, t: *t, r: *r, b: *b }.transformed(&m);
        pages.push(PageGeom {
            self_id: p.attribute("Self").unwrap_or("").to_string(),
            name: p.attribute("Name").unwrap_or("").to_string(),
            rect,
            master: p.attribute("AppliedMaster").and_then(norm_ref),
            overrides: p.attribute("OverrideList").unwrap_or("").split_whitespace().filter_map(norm_ref).collect(),
            right_side: false,
        });
    }
    let n = pages.len();
    for (i, p) in pages.iter_mut().enumerate() {
        p.right_side = if n >= 2 { i >= n / 2 } else { p.rect.center().0 >= -1.0 };
    }
    SpreadGeom { pages, show_master: node.attribute("ShowMasterItems") != Some("false") }
}

impl SpreadGeom {
    /// Index of the page a frame centered in `b` belongs to.
    pub fn page_for(&self, b: &Bounds) -> Option<usize> {
        let (cx, cy) = b.center();
        let hit = self.pages.iter().position(|p| cx >= p.rect.l && cx <= p.rect.r && cy >= p.rect.t && cy <= p.rect.b);
        hit.or_else(|| {
            self.pages.iter().enumerate().map(|(i, p)| (i, b.overlap_area(&p.rect))).filter(|(_, a)| *a > 0.0).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
        })
    }
}

/// Collects every item of a spread (in z-order) as placed objects.
pub(crate) fn collect(sh: &Shared, st: &mut State, node: Node) -> Vec<Placed> {
    let mut out = vec![];
    super::items::walk_items(sh, st, node, &Ctx::root(), &mut |st, n, ctx| super::items::leaf(sh, st, n, ctx, &mut out));
    out
}

/// Distributes placed objects over the pages of a spread; objects are moved to page coordinates.
/// Returns, per page, `(Self of the IDML item, object)`.
pub(crate) fn assign(st: &mut State, placed: Vec<Placed>, geom: &SpreadGeom) -> Vec<Vec<(String, Object)>> {
    let mut out: Vec<Vec<(String, Object)>> = vec![vec![]; geom.pages.len()];
    for pl in placed {
        let grown = Bounds { l: pl.b.l - 1.0, t: pl.b.t - 1.0, r: pl.b.r + 1.0, b: pl.b.b + 1.0 };
        let overlap = |p: &PageGeom| {
            let w = grown.r.min(p.rect.r) - grown.l.max(p.rect.l);
            let h = grown.b.min(p.rect.b) - grown.t.max(p.rect.t);
            (w, h)
        };
        let mut targets: Vec<usize> = geom.pages.iter().enumerate().filter(|(_, p)| {
            let (w, h) = overlap(p);
            w >= 2.0 && h >= 2.0
        }).map(|(i, _)| i).collect();
        if targets.is_empty() {
            st.off_page += 1;
            continue;
        }
        if pl.is_text && targets.len() > 1 {
            targets = geom.page_for(&pl.b).into_iter().collect();
        }
        for (n, pi) in targets.into_iter().enumerate() {
            let mut obj = if n == 0 {
                pl.obj.clone()
            } else {
                // A picture or shape that crosses the spine shows on both pages.
                let mut c = pl.obj.clone();
                c.id = st.id();
                c
            };
            let o = &geom.pages[pi].rect;
            obj.frame.x -= o.l as f32;
            obj.frame.y -= o.t as f32;
            out[pi].push((pl.src.clone(), obj));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Masters
// ---------------------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
pub(crate) struct MasterPage {
    pub parent: Option<String>,
    pub items: Vec<(String, Object)>,
}

#[derive(Default)]
pub(crate) struct Masters {
    /// Master spread Self -> its pages (left to right).
    defs: HashMap<String, Vec<MasterPage>>,
    names: HashMap<String, String>,
    variants: HashMap<(String, usize, Vec<String>), String>,
    first_use: HashSet<(String, usize)>,
    pub out: Vec<Master>,
}

impl Masters {
    pub fn add(&mut self, self_id: &str, name: &str, pages: Vec<MasterPage>) {
        self.names.insert(self_id.to_string(), name.to_string());
        self.defs.insert(self_id.to_string(), pages);
    }

    fn page_index(&self, master: &str, right: bool) -> usize {
        let n = self.defs.get(master).map_or(0, Vec::len);
        if n >= 2 && right { n - 1 } else { 0 }
    }

    fn items(&self, master: &str, idx: usize, excluded: &HashSet<&str>, depth: u8, out: &mut Vec<Object>) {
        if depth > 6 {
            return;
        }
        let Some(pages) = self.defs.get(master) else { return };
        let Some(mp) = pages.get(idx.min(pages.len().saturating_sub(1))) else { return };
        if let Some(parent) = &mp.parent {
            let pidx = if self.defs.get(parent).is_some_and(|p| p.len() >= 2) && idx > 0 { 1 } else { 0 };
            self.items(parent, pidx, excluded, depth + 1, out);
        }
        out.extend(mp.items.iter().filter(|(src, _)| !excluded.contains(src.as_str())).map(|(_, o)| o.clone()));
    }

    /// The Colophon master for a page showing `master` on `right`/left, minus overridden items.
    pub fn resolve(&mut self, st: &mut State, master: &str, right: bool, overrides: &[String]) -> Option<String> {
        if !self.defs.contains_key(master) {
            return None;
        }
        let idx = self.page_index(master, right);
        let mut key_over: Vec<String> = overrides.to_vec();
        key_over.sort();
        let key = (master.to_string(), idx, key_over);
        if let Some(id) = self.variants.get(&key) {
            return Some(id.clone());
        }
        let excluded: HashSet<&str> = overrides.iter().map(String::as_str).collect();
        let mut objs = vec![];
        self.items(master, idx, &excluded, 0, &mut objs);
        let first = self.first_use.insert((master.to_string(), idx));
        if !first {
            // A second variant of the same master page needs its own object ids.
            for o in &mut objs {
                o.id = st.id();
            }
        }
        let id = st.master_id();
        let base = self.names.get(master).cloned().unwrap_or_else(|| "Master".into());
        let two = self.defs.get(master).is_some_and(|p| p.len() >= 2);
        let mut name = if two { format!("{base} ({})", if idx == 0 { "left" } else { "right" }) } else { base };
        if !key.2.is_empty() {
            name.push_str(" (overrides)");
        }
        self.out.push(Master { id: id.clone(), name, background: None, below: objs, above: vec![] });
        self.variants.insert(key, id.clone());
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_are_normalized() {
        assert_eq!(norm_ref("MasterSpread/ub1").as_deref(), Some("ub1"));
        assert_eq!(norm_ref("ub1").as_deref(), Some("ub1"));
        assert_eq!(norm_ref("n"), None);
        assert_eq!(norm_ref(""), None);
    }
}
