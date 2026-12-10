//! Reading the IDML zip package, and finding the pictures a document links to.

use super::Error;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

pub struct Package {
    zip: ZipArchive<Box<dyn ReadSeek>>,
    /// Folder the package came from (where a `Links` folder may sit next to it).
    base_dir: Option<PathBuf>,
}

/// The first 16 bytes every binary InDesign document starts with.
const INDD_MAGIC: [u8; 16] = [0x06, 0x06, 0xED, 0xF5, 0xD8, 0x1D, 0x46, 0xE5, 0xBD, 0x31, 0xEF, 0xE7, 0xFE, 0x74, 0xB7, 0x1D];

pub fn is_indd(head: &[u8]) -> bool {
    head.starts_with(&INDD_MAGIC)
}

impl Package {
    pub fn open(path: &Path) -> Result<Package, Error> {
        let mut file = File::open(path).map_err(|source| Error::Io { path: path.to_path_buf(), source })?;
        let mut head = [0u8; 16];
        let n = file.read(&mut head).map_err(|source| Error::Io { path: path.to_path_buf(), source })?;
        file.rewind().map_err(|source| Error::Io { path: path.to_path_buf(), source })?;
        if is_indd(&head[..n]) {
            return Err(Error::Msg(
                "this is a binary InDesign document (.indd), not an IDML file. Use `colophon import indd`, or in InDesign choose File > Save As... (hold Shift: Save a Copy As...) and pick \"InDesign CS4 or later (IDML)\", or File > Export... > InDesign Markup (IDML), and import that file".into(),
            ));
        }
        let base_dir = path.parent().map(Path::to_path_buf);
        Package::from_reader(Box::new(BufReader::new(file)), base_dir)
    }

    pub fn from_bytes(bytes: Vec<u8>, base_dir: Option<PathBuf>) -> Result<Package, Error> {
        Package::from_reader(Box::new(Cursor::new(bytes)), base_dir)
    }

    fn from_reader(r: Box<dyn ReadSeek>, base_dir: Option<PathBuf>) -> Result<Package, Error> {
        let zip = ZipArchive::new(r).map_err(|e| match e {
            zip::result::ZipError::InvalidArchive(_) | zip::result::ZipError::UnsupportedArchive(_) => {
                Error::Msg("this is not an IDML package (an IDML file is a zip archive holding designmap.xml; .idms/.icml snippets and other formats cannot be imported)".into())
            }
            other => Error::Zip(other),
        })?;
        Ok(Package { zip, base_dir })
    }

    pub fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let mut f = self.zip.by_name(name).ok()?;
        let mut out = Vec::with_capacity(f.size().min(1 << 28) as usize);
        f.read_to_end(&mut out).ok()?;
        Some(out)
    }

    /// An XML part as text (BOM removed).
    pub fn text(&mut self, name: &str) -> Option<String> {
        let b = self.bytes(name)?;
        let s = String::from_utf8_lossy(&b).into_owned();
        Some(s.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(s))
    }

    /// Finds the file behind a `file:` link URI: inside the package (`Links/<name>`), next to
    /// it, or at the path the link was made from. Returns the file name and its bytes.
    pub fn link_bytes(&mut self, uri: &str) -> Option<(String, Vec<u8>)> {
        let path = uri_to_path(uri);
        let name = path.rsplit(['/', '\\']).next().filter(|n| !n.is_empty())?.to_string();
        let lower = name.to_ascii_lowercase();
        let entry = self.zip.file_names().find(|n| n.eq_ignore_ascii_case(&format!("Links/{name}"))).or_else(|| self.zip.file_names().find(|n| n.to_ascii_lowercase().ends_with(&format!("/{lower}")) && n.starts_with("Links/"))).map(str::to_string);
        if let Some(entry) = entry
            && let Some(b) = self.bytes(&entry)
        {
            return Some((name, b));
        }
        let mut candidates = vec![PathBuf::from(&path)];
        if let Some(base) = &self.base_dir {
            candidates.push(base.join(&name));
            candidates.push(base.join("Links").join(&name));
            if let Some(parent) = base.parent() {
                candidates.push(parent.join("Links").join(&name));
            }
        }
        candidates.into_iter().filter(|p| p.is_file()).find_map(|p| std::fs::read(&p).ok().map(|b| (name.clone(), b)))
    }
}

/// `file:///C:/Users/me/a%20b.jpg` -> `C:/Users/me/a b.jpg`; `file:/Users/me/x.png` -> `/Users/me/x.png`.
pub fn uri_to_path(uri: &str) -> String {
    let rest = uri.trim();
    let rest = rest.strip_prefix("file:").unwrap_or(rest);
    let mut rest = rest.trim_start_matches('/').to_string();
    if let Some(r) = rest.strip_prefix("localhost/") {
        rest = r.to_string();
    }
    let decoded = percent_decode(&rest);
    let b = decoded.as_bytes();
    // A drive letter ("C:/...") keeps no leading slash; anything else is absolute.
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() { decoded } else { format!("/{decoded}") }
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(v) = u8::from_str_radix(hex, 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Standard base64 (whitespace and padding tolerated).
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// File extension for the picture formats we recognize by their first bytes.
pub fn sniff_ext(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if b.starts_with(b"GIF8") {
        Some("gif")
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("webp")
    } else if b.starts_with(&[b'I', b'I', 0x2A, 0x00]) || b.starts_with(&[b'M', b'M', 0x00, 0x2A]) {
        Some("tif")
    } else if b.starts_with(b"%PDF") {
        Some("pdf")
    } else if b.starts_with(b"8BPS") {
        Some("psd")
    } else if b.starts_with(b"%!PS") || b.starts_with(&[0xC5, 0xD0, 0xD3, 0xC6]) {
        Some("eps")
    } else if b.starts_with(b"BM") {
        Some("bmp")
    } else if b.starts_with(b"<svg") || b.starts_with(b"<?xml") {
        Some("svg")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_uris_and_percent_escapes() {
        assert_eq!(uri_to_path("file:///C:/Users/me/My%20Pics/a.jpg"), "C:/Users/me/My Pics/a.jpg");
        assert_eq!(uri_to_path("file:/Users/me/x.png"), "/Users/me/x.png");
        assert_eq!(uri_to_path("file://localhost/Users/me/x.png"), "/Users/me/x.png");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("caf%C3%A9"), "café");
    }

    #[test]
    fn base64_roundtrip_and_sniffing() {
        // 1x1 PNG header bytes.
        let b = base64_decode("iVBORw0KGgo=").unwrap();
        assert_eq!(b, vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(sniff_ext(&b), Some("png"));
        assert_eq!(base64_decode("TWFu\nTWFu").unwrap(), b"ManMan");
        assert!(base64_decode("a*b").is_none());
        assert_eq!(sniff_ext(b"%PDF-1.7"), Some("pdf"));
        assert_eq!(sniff_ext(b"junk"), None);
    }

    #[test]
    fn recognizes_binary_indd() {
        let mut head = INDD_MAGIC.to_vec();
        head.extend_from_slice(b"DOCUMENT");
        assert!(is_indd(&head));
        assert!(!is_indd(b"PK\x03\x04"));
    }
}
