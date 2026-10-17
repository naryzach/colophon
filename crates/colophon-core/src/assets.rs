//! Asset classification and media types.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    Image,
    Video,
    Audio,
    Font,
    Other,
}

impl AssetKind {
    /// The project sub-folder new assets of this kind are copied into.
    pub fn dir(self) -> &'static str {
        match self {
            AssetKind::Image => "images",
            AssetKind::Video | AssetKind::Audio => "media",
            AssetKind::Font => "fonts",
            AssetKind::Other => "files",
        }
    }
}

fn ext_of(path: &str) -> String {
    Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn kind_of(path: &str) -> AssetKind {
    match ext_of(path).as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" => AssetKind::Image,
        "mp4" | "m4v" | "webm" | "mov" => AssetKind::Video,
        "mp3" | "m4a" | "aac" | "wav" | "ogg" => AssetKind::Audio,
        "ttf" | "otf" | "woff" | "woff2" => AssetKind::Font,
        _ => AssetKind::Other,
    }
}

/// IANA media type for an asset path (EPUB requires one per manifest item).
pub fn media_type(path: &str) -> &'static str {
    match ext_of(path).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "css" => "text/css",
        "js" => "text/javascript",
        "json" => "application/json",
        "xhtml" | "html" => "application/xhtml+xml",
        _ => "application/octet-stream",
    }
}

/// Pixel size of a raster/SVG image file, if it can be read cheaply.
pub fn image_size(path: &Path) -> Option<(u32, u32)> {
    if ext_of(&path.to_string_lossy()) == "svg" {
        use std::io::Read;
        let mut head = vec![0u8; 8192];
        let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
        return svg_size(&String::from_utf8_lossy(&head[..n]));
    }
    imagesize::size(path).ok().map(|s| (s.width as u32, s.height as u32))
}

/// Intrinsic size of an SVG from its root element (`width`/`height`, else `viewBox`).
pub fn svg_size(svg: &str) -> Option<(u32, u32)> {
    let start = svg.find("<svg")?;
    let tag = &svg[start..start + svg[start..].find('>')?];
    let attr = |name: &str| -> Option<String> {
        let mut from = 0;
        while let Some(i) = tag[from..].find(name) {
            let at = from + i;
            let before_ok = at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace();
            let rest = tag[at + name.len()..].trim_start();
            if before_ok && rest.starts_with('=') {
                let rest = rest[1..].trim_start();
                let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
                let body = &rest[1..];
                return Some(body[..body.find(quote)?].to_string());
            }
            from = at + name.len();
        }
        None
    };
    let px = |v: &str| -> Option<f32> {
        let v = v.trim();
        if v.ends_with('%') {
            return None;
        }
        v.trim_end_matches("px").trim().parse::<f32>().ok().filter(|n| *n > 0.0)
    };
    if let (Some(w), Some(h)) = (attr("width").and_then(|v| px(&v)), attr("height").and_then(|v| px(&v))) {
        return Some((w.round() as u32, h.round() as u32));
    }
    let vb = attr("viewBox")?;
    let n: Vec<f32> = vb.split([' ', ',']).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
    (n.len() == 4 && n[2] > 0.0 && n[3] > 0.0).then(|| (n[2].round() as u32, n[3].round() as u32))
}

/// Turns an arbitrary file name into a safe asset file name.
pub fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' })
        .collect();
    let cleaned = cleaned.trim_matches(|c| c == '-' || c == '.').to_string();
    if cleaned.is_empty() { "file".into() } else { cleaned }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies() {
        assert_eq!(kind_of("images/a.PNG"), AssetKind::Image);
        assert_eq!(kind_of("x.m4v"), AssetKind::Video);
        assert_eq!(kind_of("x.ttf"), AssetKind::Font);
        assert_eq!(media_type("a/b.jpeg"), "image/jpeg");
    }

    #[test]
    fn svg_sizes() {
        assert_eq!(svg_size("<?xml version='1.0'?><svg xmlns='x' width='200' height=\"100px\"/>"), Some((200, 100)));
        assert_eq!(svg_size("<svg viewBox=\"0 0 800 600\" xmlns=\"x\">"), Some((800, 600)));
        assert_eq!(svg_size("<svg width=\"100%\" height=\"50%\" viewBox=\"0,0,10,5\">"), Some((10, 5)));
        assert_eq!(svg_size("<svg data-width=\"9\">"), None);
        assert_eq!(svg_size("not svg"), None);
    }

    #[test]
    fn sanitizes() {
        assert_eq!(sanitize_file_name("My Brain (final).png"), "My-Brain--final-.png");
        assert_eq!(sanitize_file_name("..."), "file");
    }
}
