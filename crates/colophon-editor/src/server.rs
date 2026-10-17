//! A small local HTTP server around [`Editor`]: the browser editor's backend, and the way the
//! UI is developed and tested without the desktop shell.
//!
//! * `POST /api/<command>`      JSON arguments in, `{"ok":true,"data":…}` / `{"ok":false,"error":…}` out
//! * `POST /upload?name=<file>` raw bytes become a project asset
//! * `GET  /assets/<path>`      project assets (with Range support for video)
//! * `GET  /preview/<path>`     the unpacked export built by `preview_build`
//! * `GET  /…`                  the built UI (when a `ui_dir` is given)
//!
//! It listens on loopback only and rejects requests whose `Host` or `Origin` is not an allowed
//! local one, which blocks other web pages from driving the editor (CSRF / DNS rebinding).

use crate::Editor;
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

#[derive(Debug, Clone, Default)]
pub struct ServerConfig {
    /// Built UI to serve at `/` (omit when a dev server such as Vite serves the UI).
    pub ui_dir: Option<PathBuf>,
    /// Extra origins allowed to call the API (e.g. `http://localhost:5173` for Vite).
    pub allow_origins: Vec<String>,
}

const MAX_JSON: usize = 64 * 1024 * 1024;
const MAX_UPLOAD: usize = 1024 * 1024 * 1024;

/// Binds to loopback. Use port 0 to let the OS choose.
pub fn bind(port: u16) -> std::io::Result<Arc<Server>> {
    Server::http(("127.0.0.1", port)).map(Arc::new).map_err(|e| std::io::Error::other(e.to_string()))
}

pub fn port_of(server: &Server) -> u16 {
    server.server_addr().to_ip().map_or(0, |a| a.port())
}

/// Serves requests on `threads` worker threads until the process ends.
pub fn serve(server: Arc<Server>, editor: Arc<Editor>, cfg: ServerConfig, threads: usize) {
    let cfg = Arc::new(cfg);
    let handles: Vec<_> = (0..threads.max(1))
        .map(|_| {
            let (server, editor, cfg) = (server.clone(), editor.clone(), cfg.clone());
            std::thread::spawn(move || {
                while let Ok(rq) = server.recv() {
                    handle(&editor, &cfg, &server, rq);
                }
            })
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes().to_vec(), value.as_bytes().to_vec()).expect("valid header")
}

fn respond_bytes(rq: Request, status: u16, mime: &str, body: Vec<u8>) {
    let r = Response::from_data(body)
        .with_status_code(StatusCode(status))
        .with_header(header("Content-Type", mime))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"));
    let _ = rq.respond(r);
}

fn respond_json(rq: Request, status: u16, v: Value) {
    respond_bytes(rq, status, "application/json", v.to_string().into_bytes());
}

fn header_value(rq: &Request, name: &str) -> Option<String> {
    rq.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string())
}

/// Only loopback hosts, and only our own origin(s), may talk to the editor.
fn allowed(rq: &Request, port: u16, cfg: &ServerConfig) -> bool {
    let host_ok = header_value(rq, "Host").is_some_and(|h| h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}"));
    let own = [format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}")];
    let origin_ok = match header_value(rq, "Origin") {
        None => true,
        Some(o) => own.contains(&o) || cfg.allow_origins.contains(&o),
    };
    host_ok && origin_ok
}

fn handle(editor: &Editor, cfg: &ServerConfig, server: &Server, mut rq: Request) {
    let port = port_of(server);
    if !allowed(&rq, port, cfg) {
        return respond_json(rq, 403, json!({"ok": false, "error": "forbidden"}));
    }
    let url = rq.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
    let path = percent_decode_str(path).decode_utf8_lossy().to_string();
    let method = rq.method().clone();

    match (&method, path.as_str()) {
        (Method::Post, p) if p.starts_with("/api/") => {
            let cmd = &p["/api/".len()..];
            let mut body = Vec::new();
            if rq.as_reader().take(MAX_JSON as u64 + 1).read_to_end(&mut body).is_err() || body.len() > MAX_JSON {
                return respond_json(rq, 400, json!({"ok": false, "error": "bad request body"}));
            }
            let args: Value = if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).unwrap_or(Value::Null) };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| editor.call(cmd, args)));
            let v = match result {
                Ok(Ok(data)) => json!({"ok": true, "data": data}),
                Ok(Err(e)) => json!({"ok": false, "error": e}),
                Err(_) => json!({"ok": false, "error": "internal error"}),
            };
            respond_json(rq, 200, v);
        }
        (Method::Post, "/upload") => {
            let name = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("name="))
                .map(|n| percent_decode_str(n).decode_utf8_lossy().to_string())
                .unwrap_or_else(|| "upload".into());
            let mut body = Vec::new();
            if rq.as_reader().take(MAX_UPLOAD as u64 + 1).read_to_end(&mut body).is_err() || body.len() > MAX_UPLOAD {
                return respond_json(rq, 400, json!({"ok": false, "error": "upload too large"}));
            }
            match editor.upload(&name, &body) {
                Ok(rel) => respond_json(rq, 200, json!({"ok": true, "data": rel})),
                Err(e) => respond_json(rq, 200, json!({"ok": false, "error": e})),
            }
        }
        (Method::Get | Method::Head, p) if p.starts_with("/assets/") => match editor.assets_dir() {
            Some(dir) => serve_file(rq, &dir, &p["/assets/".len()..]),
            None => respond_bytes(rq, 404, "text/plain", b"no project".to_vec()),
        },
        (Method::Get | Method::Head, p) if p.starts_with("/preview/") => match editor.preview_dir() {
            Some(dir) => serve_file(rq, &dir, &p["/preview/".len()..]),
            None => respond_bytes(rq, 404, "text/plain", b"no preview built".to_vec()),
        },
        (Method::Get | Method::Head, p) => match &cfg.ui_dir {
            Some(dir) => {
                let rel = p.trim_start_matches('/');
                let rel = if rel.is_empty() { "index.html" } else { rel };
                if dir.join(rel).is_file() { serve_file(rq, dir, rel) } else { serve_file(rq, dir, "index.html") }
            }
            None => respond_bytes(rq, 404, "text/plain", b"the UI is served by the dev server".to_vec()),
        },
        _ => respond_bytes(rq, 405, "text/plain", b"method not allowed".to_vec()),
    }
}

fn mime_of(rel: &str) -> String {
    let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" => "text/html; charset=utf-8".into(),
        "xhtml" => "application/xhtml+xml; charset=utf-8".into(),
        "css" => "text/css; charset=utf-8".into(),
        "js" | "mjs" => "text/javascript; charset=utf-8".into(),
        "json" => "application/json".into(),
        "svg" => "image/svg+xml".into(),
        "ico" => "image/x-icon".into(),
        "opf" | "xml" => "application/xml".into(),
        _ => colophon_core::assets::media_type(rel).to_string(),
    }
}

/// Maps a URL-relative path to a file inside `base`, refusing anything that could escape it.
fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    if rel.contains('\\') || rel.contains(':') || rel.contains('\0') {
        return None;
    }
    let mut p = base.to_path_buf();
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        p.push(seg);
    }
    Some(p)
}

fn serve_file(rq: Request, base: &Path, rel: &str) {
    let Some(path) = safe_join(base, rel) else {
        return respond_bytes(rq, 400, "text/plain", b"bad path".to_vec());
    };
    let Ok(mut f) = File::open(&path) else {
        return respond_bytes(rq, 404, "text/plain", b"not found".to_vec());
    };
    let Ok(meta) = f.metadata() else {
        return respond_bytes(rq, 404, "text/plain", b"not found".to_vec());
    };
    if !meta.is_file() {
        return respond_bytes(rq, 404, "text/plain", b"not found".to_vec());
    }
    let len = meta.len();
    let mime = mime_of(rel);
    let head_only = *rq.method() == Method::Head;

    // Range support: video seeking needs it.
    if let Some((start, end)) = header_value(&rq, "Range").and_then(|r| parse_range(&r, len)) {
        if f.seek(SeekFrom::Start(start)).is_ok() {
            let n = end - start + 1;
            let body: Box<dyn Read + Send> = if head_only { Box::new(std::io::empty()) } else { Box::new(f.take(n)) };
            let r = Response::new(
                StatusCode(206),
                vec![
                    header("Content-Type", &mime),
                    header("Content-Range", &format!("bytes {start}-{end}/{len}")),
                    header("Accept-Ranges", "bytes"),
                    header("Cache-Control", "no-store"),
                ],
                body,
                Some(if head_only { 0 } else { n as usize }),
                None,
            );
            let _ = rq.respond(r);
            return;
        }
    }
    let body: Box<dyn Read + Send> = if head_only { Box::new(std::io::empty()) } else { Box::new(f) };
    let r = Response::new(
        StatusCode(200),
        vec![
            header("Content-Type", &mime),
            header("Accept-Ranges", "bytes"),
            header("Cache-Control", "no-store"),
            header("X-Content-Type-Options", "nosniff"),
        ],
        body,
        Some(if head_only { 0 } else { len as usize }),
        None,
    );
    let _ = rq.respond(r);
}

fn parse_range(v: &str, len: u64) -> Option<(u64, u64)> {
    let spec = v.strip_prefix("bytes=")?;
    let (a, b) = spec.split_once('-')?;
    if len == 0 {
        return None;
    }
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len - 1)
    } else {
        let s: u64 = a.parse().ok()?;
        let e = if b.is_empty() { len - 1 } else { b.parse::<u64>().ok()?.min(len - 1) };
        (s, e)
    };
    (start <= end && start < len).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpStream;

    fn start() -> (tempfile::TempDir, u16, Arc<Editor>) {
        let dir = tempfile::tempdir().unwrap();
        let editor = Arc::new(Editor::new());
        editor.call("new_demo", json!({"path": dir.path().join("d.colophon")})).unwrap();
        let server = bind(0).unwrap();
        let port = port_of(&server);
        let ed = editor.clone();
        std::thread::spawn(move || serve(server, ed, ServerConfig::default(), 2));
        (dir, port, editor)
    }

    /// Minimal HTTP/1.1 client: returns (status, headers, body).
    fn request(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut req = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
            req.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
        }
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        s.write_all(req.as_bytes()).unwrap();
        s.write_all(body).unwrap();
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).unwrap();
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&raw[..split]).to_string();
        let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
        (status, head, raw[split + 4..].to_vec())
    }

    #[test]
    fn api_roundtrip_and_assets() {
        let (_d, port, _e) = start();
        let (st, _, body) = request(port, "POST", "/api/status", &[], b"");
        assert_eq!(st, 200);
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["data"]["title"], "Colophon Showcase");

        let (st, head, body) = request(port, "GET", "/assets/images/slice-1.svg", &[], b"");
        assert_eq!(st, 200);
        assert!(head.to_ascii_lowercase().contains("image/svg+xml"));
        assert!(String::from_utf8_lossy(&body).contains("<svg"));

        let (st, head, body) = request(port, "GET", "/assets/images/slice-1.svg", &[("Range", "bytes=0-9")], b"");
        assert_eq!(st, 206, "{head}");
        assert_eq!(body.len(), 10);
    }

    #[test]
    fn upload_creates_an_asset() {
        let (_d, port, e) = start();
        let (st, _, body) = request(port, "POST", "/upload?name=my%20photo.png", &[], b"png-bytes");
        assert_eq!(st, 200);
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["data"], "images/my-photo.png");
        assert!(e.assets_dir().unwrap().join("images/my-photo.png").is_file());
    }

    #[test]
    fn foreign_origins_and_hosts_are_rejected() {
        let (_d, port, _e) = start();
        let (st, _, _) = request(port, "POST", "/api/status", &[("Origin", "https://evil.example")], b"");
        assert_eq!(st, 403, "cross-site pages must not drive the editor");
        let (st, _, _) = request(port, "POST", "/api/status", &[("Host", "evil.example")], b"");
        assert_eq!(st, 403, "DNS rebinding must not work");
        let (st, _, _) = request(port, "POST", "/api/status", &[("Origin", &format!("http://127.0.0.1:{port}"))], b"");
        assert_eq!(st, 200);
    }

    #[test]
    fn path_traversal_is_refused() {
        let (_d, port, _e) = start();
        let (st, _, _) = request(port, "GET", "/assets/..%2f..%2fbook.json", &[], b"");
        assert!(st == 400 || st == 404, "got {st}");
        let (st, _, _) = request(port, "GET", "/assets/images/../../book.json", &[], b"");
        assert!(st == 400 || st == 404, "got {st}");
    }

    #[test]
    fn serves_the_ui_next_to_project_assets() {
        // The UI bundle lives under /app/; project files stay under /assets/ (a clash once blanked the editor).
        let dir = tempfile::tempdir().unwrap();
        let ui = dir.path().join("ui");
        std::fs::create_dir_all(ui.join("app")).unwrap();
        std::fs::write(ui.join("index.html"), "<div id=\"app\"></div>").unwrap();
        std::fs::write(ui.join("app/main.js"), "console.log(1)").unwrap();
        let editor = Arc::new(Editor::new());
        editor.call("new_demo", json!({"path": dir.path().join("d.colophon")})).unwrap();
        let server = bind(0).unwrap();
        let port = port_of(&server);
        let ed = editor.clone();
        let cfg = ServerConfig { ui_dir: Some(ui), allow_origins: vec![] };
        std::thread::spawn(move || serve(server, ed, cfg, 2));

        let (st, head, body) = request(port, "GET", "/", &[], b"");
        assert_eq!(st, 200);
        assert!(head.to_ascii_lowercase().contains("text/html"));
        assert!(String::from_utf8_lossy(&body).contains("id=\"app\""));
        let (st, head, _) = request(port, "GET", "/app/main.js", &[], b"");
        assert_eq!(st, 200);
        assert!(head.to_ascii_lowercase().contains("javascript"));
        let (st, _, body) = request(port, "GET", "/assets/images/slice-2.svg", &[], b"");
        assert_eq!(st, 200);
        assert!(String::from_utf8_lossy(&body).contains("<svg"));
        // Unknown paths fall back to the app shell (client-side routing).
        let (st, _, body) = request(port, "GET", "/whatever", &[], b"");
        assert_eq!(st, 200);
        assert!(String::from_utf8_lossy(&body).contains("id=\"app\""));
    }

    #[test]
    fn range_parsing() {
        assert_eq!(parse_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(parse_range("bytes=90-", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=50-500", 100), Some((50, 99)));
        assert_eq!(parse_range("bytes=200-300", 100), None);
    }

    #[test]
    fn safe_join_rules() {
        let b = Path::new("/base");
        assert!(safe_join(b, "images/a.png").is_some());
        assert!(safe_join(b, "../x").is_none());
        assert!(safe_join(b, "a/../b").is_none());
        assert!(safe_join(b, "C:/x").is_none());
        assert!(safe_join(b, "a\\b").is_none());
    }
}
