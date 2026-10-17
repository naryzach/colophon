//! Reading the `.ibooks` zip: files by path, hrefs resolved the way a reading system would.

use super::{Error, Result};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;
use zip::ZipArchive;

pub struct Pack {
    zip: ZipArchive<BufReader<File>>,
    names: HashSet<String>,
}

impl Pack {
    pub fn open(path: &Path) -> Result<Pack> {
        let file = File::open(path).map_err(|source| Error::Io { path: path.to_path_buf(), source })?;
        let zip = ZipArchive::new(BufReader::new(file))?;
        let names = zip.file_names().map(String::from).collect();
        Ok(Pack { zip, names })
    }

    pub fn has(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.names.iter()
    }

    pub fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let mut f = self.zip.by_name(name).ok()?;
        let mut v = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut v).ok()?;
        Some(v)
    }

    pub fn text(&mut self, name: &str) -> Option<String> {
        let b = self.bytes(name)?;
        let s = String::from_utf8_lossy(&b).into_owned();
        Some(s.strip_prefix('\u{feff}').map(String::from).unwrap_or(s))
    }

    /// Streams a file into `target`; returns the number of bytes written.
    pub fn copy_to(&mut self, name: &str, target: &Path) -> io::Result<u64> {
        let mut f = self.zip.by_name(name).map_err(|e| io::Error::new(io::ErrorKind::NotFound, e.to_string()))?;
        let mut out = File::create(target)?;
        io::copy(&mut f, &mut out)
    }
}

/// `%20` -> space (hrefs in the package are URL-encoded).
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolves `href` against the folder of `base` (a path inside the zip); drops `#fragment` and `?query`.
pub fn resolve(base_dir: &str, href: &str) -> String {
    let href = href.split(['#', '?']).next().unwrap_or("");
    let href = percent_decode(href);
    let mut parts: Vec<&str> = base_dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hrefs() {
        assert_eq!(percent_decode("brain%20dev.jpg"), "brain dev.jpg");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(resolve("OPS", "assets/images/a%20b.jpg#x"), "OPS/assets/images/a b.jpg");
        assert_eq!(resolve("OPS/assets/css", "../images/a.png"), "OPS/assets/images/a.png");
        assert_eq!(resolve("", "OPS/ibooks.opf"), "OPS/ibooks.opf");
    }
}
