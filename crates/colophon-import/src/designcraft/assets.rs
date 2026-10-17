//! Copies assets out of the `.designcraft` archive, once per distinct content.

use colophon_core::assets::{kind_of, sanitize_file_name};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

pub struct AssetStore {
    dir: PathBuf,
    /// (content hash, length) -> asset paths with that content.
    by_content: HashMap<(u64, usize), Vec<String>>,
    taken: HashSet<String>,
    pub copied: usize,
    pub bytes: u64,
}

fn content_hash(bytes: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// File extension for a MIME type (used when the asset's name has none).
pub fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/tiff" => "tif",
        "image/bmp" => "bmp",
        "image/vnd.adobe.photoshop" => "psd",
        "application/pdf" => "pdf",
        "application/postscript" => "eps",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        "audio/wav" => "wav",
        "audio/ogg" => "ogg",
        "audio/aac" => "aac",
        _ => "bin",
    }
}

/// Image formats every EPUB reading system displays.
pub fn is_web_image(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/svg+xml")
}

impl AssetStore {
    pub fn new(dir: PathBuf) -> Self {
        AssetStore { dir, by_content: HashMap::new(), taken: HashSet::new(), copied: 0, bytes: 0 }
    }

    /// Writes `bytes` as `<kind dir>/<name>` (or reuses an identical file) and returns the asset path.
    pub fn store(&mut self, name: &str, mime: &str, bytes: &[u8]) -> Result<String, String> {
        let key = (content_hash(bytes), bytes.len());
        if let Some(existing) = self.by_content.get(&key) {
            for path in existing {
                if fs::read(self.dir.join(path)).is_ok_and(|b| b == bytes) {
                    return Ok(path.clone());
                }
            }
        }
        let mut name = sanitize_file_name(name);
        if !name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && ext.len() <= 5) {
            name = format!("{name}.{}", extension_for(mime));
        }
        let dir = kind_of(&name).dir();
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (name.clone(), String::new()),
        };
        let mut rel = format!("{dir}/{name}");
        let mut n = 1;
        while self.taken.contains(&rel) {
            n += 1;
            rel = format!("{dir}/{stem}-{n}{ext}");
        }
        let target = self.dir.join(&rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        fs::write(&target, bytes).map_err(|e| format!("could not write {rel}: {e}"))?;
        self.taken.insert(rel.clone());
        self.by_content.entry(key).or_default().push(rel.clone());
        self.copied += 1;
        self.bytes += bytes.len() as u64;
        Ok(rel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_content_is_stored_once_and_names_do_not_collide() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = AssetStore::new(dir.path().to_path_buf());
        let a = s.store("Cover Photo.png", "image/png", b"one").unwrap();
        let b = s.store("copy.png", "image/png", b"one").unwrap();
        let c = s.store("Cover Photo.png", "image/png", b"two").unwrap();
        assert_eq!(a, "images/Cover-Photo.png");
        assert_eq!(a, b);
        assert_eq!(c, "images/Cover-Photo-2.png");
        assert_eq!((s.copied, s.bytes), (2, 6));
        assert_eq!(fs::read(dir.path().join(&c)).unwrap(), b"two");
    }

    #[test]
    fn a_missing_extension_comes_from_the_mime_type() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = AssetStore::new(dir.path().to_path_buf());
        assert_eq!(s.store("logo", "image/svg+xml", b"<svg/>").unwrap(), "images/logo.svg");
        assert_eq!(s.store("clip", "video/mp4", b"v").unwrap(), "media/clip.mp4");
        assert!(is_web_image("image/webp") && !is_web_image("image/tiff"));
    }
}
