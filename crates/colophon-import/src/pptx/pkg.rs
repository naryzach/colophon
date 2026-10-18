//! The OPC package: a zip of parts plus `_rels` files that connect them.

use super::{Error, Result};
use roxmltree::Document;
use std::collections::HashMap;
use std::io::{self, Read, Seek, Write};
use zip::ZipArchive;

/// One relationship of a part.
#[derive(Debug, Clone)]
pub struct Rel {
    /// Last segment of the relationship type (`slide`, `image`, `hyperlink`, `slideLayout`, ...).
    pub kind: String,
    /// The target part name (resolved against the owner), or the URL for external targets.
    pub target: String,
    pub external: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Rels {
    by_id: HashMap<String, Rel>,
}

impl Rels {
    pub fn get(&self, id: &str) -> Option<&Rel> {
        self.by_id.get(id)
    }

    /// The first relationship of a kind (`slideLayout`, `slideMaster`, `theme`).
    pub fn first_of(&self, kind: &str) -> Option<&Rel> {
        let mut all: Vec<(&String, &Rel)> = self.by_id.iter().filter(|(_, r)| r.kind == kind).collect();
        all.sort_by(|a, b| a.0.cmp(b.0));
        all.first().map(|(_, r)| *r)
    }

    #[allow(dead_code)]
    pub fn has_kind(&self, kind: &str) -> bool {
        self.by_id.values().any(|r| r.kind == kind)
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn insert(&mut self, id: &str, rel: Rel) {
        self.by_id.insert(id.to_string(), rel);
    }
}

/// `ppt/slides/slide1.xml` + `../media/a.png` -> `ppt/media/a.png`.
pub fn resolve_target(owner: &str, target: &str) -> String {
    let mut parts: Vec<&str> = if let Some(abs) = target.strip_prefix('/') {
        abs.split('/').collect()
    } else {
        let mut base: Vec<&str> = owner.split('/').collect();
        base.pop();
        base.extend(target.split('/'));
        base
    };
    let mut out: Vec<&str> = vec![];
    for p in parts.drain(..) {
        match p {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out.join("/")
}

/// `ppt/slides/slide1.xml` -> `ppt/slides/_rels/slide1.xml.rels`.
pub fn rels_name(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

pub struct Package<R: Read + Seek> {
    zip: ZipArchive<R>,
    /// lower-cased part name -> real name (part names are case-insensitive).
    names: HashMap<String, String>,
}

impl<R: Read + Seek> Package<R> {
    pub fn open(reader: R) -> Result<Self> {
        let zip = ZipArchive::new(reader)?;
        let names = zip.file_names().map(|n| (n.to_ascii_lowercase(), n.to_string())).collect();
        Ok(Package { zip, names })
    }

    fn real(&self, name: &str) -> Option<String> {
        self.names.get(&name.trim_start_matches('/').to_ascii_lowercase()).cloned()
    }

    pub fn has(&self, name: &str) -> bool {
        self.real(name).is_some()
    }

    pub fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let real = self.real(name)?;
        let mut f = self.zip.by_name(&real).ok()?;
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf).ok()?;
        Some(buf)
    }

    pub fn text(&mut self, name: &str) -> Option<String> {
        let b = self.bytes(name)?;
        let s = String::from_utf8_lossy(&b).into_owned();
        // roxmltree rejects a byte-order mark followed by nothing it expects; strip it.
        Some(s.trim_start_matches('\u{feff}').to_string())
    }

    /// Streams a part into `out`; returns the number of bytes copied.
    pub fn copy_to(&mut self, name: &str, out: &mut impl Write) -> io::Result<u64> {
        let real = self.real(name).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{name} is missing from the file")))?;
        let mut f = self.zip.by_name(&real).map_err(io::Error::other)?;
        io::copy(&mut f, out)
    }

    pub fn rels(&mut self, part: &str) -> Rels {
        let Some(xml) = self.text(&rels_name(part)) else { return Rels::default() };
        let Ok(doc) = Document::parse(&xml) else { return Rels::default() };
        let mut by_id = HashMap::new();
        for r in doc.root_element().children().filter(|c| c.is_element()) {
            let (Some(id), Some(ty), Some(target)) = (r.attribute("Id"), r.attribute("Type"), r.attribute("Target")) else { continue };
            let external = r.attribute("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("External"));
            let kind = ty.rsplit('/').next().unwrap_or(ty).to_string();
            let target = if external { target.to_string() } else { resolve_target(part, target) };
            by_id.insert(id.to_string(), Rel { kind, target, external });
        }
        Rels { by_id }
    }

    pub fn require_text(&mut self, name: &str) -> Result<String> {
        self.text(name).ok_or_else(|| Error::Msg(format!("{name} is missing; this does not look like a PowerPoint file")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_resolve_against_their_owner() {
        assert_eq!(resolve_target("ppt/slides/slide1.xml", "../media/a.png"), "ppt/media/a.png");
        assert_eq!(resolve_target("ppt/slides/slide1.xml", "slide2.xml"), "ppt/slides/slide2.xml");
        assert_eq!(resolve_target("ppt/presentation.xml", "/ppt/theme/theme1.xml"), "ppt/theme/theme1.xml");
        assert_eq!(rels_name("ppt/slides/slide1.xml"), "ppt/slides/_rels/slide1.xml.rels");
        assert_eq!(rels_name("presentation.xml"), "_rels/presentation.xml.rels");
    }
}
