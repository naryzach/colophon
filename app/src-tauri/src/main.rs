//! Colophon desktop app.
//!
//! A thin shell: it starts the same local editor server the CLI offers (on a random loopback
//! port), serves the bundled UI from it, and opens a native window on it. All editing logic
//! lives in `colophon-editor`; this file only provides the window and native file dialogs.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use colophon_editor::server::{self, ServerConfig};
use colophon_editor::{Dialogs, Editor, Filter};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;

/// Native dialogs through Tauri's dialog plugin (safe to call from the server's threads,
/// including on macOS where dialogs must run on the main thread).
struct TauriDialogs(tauri::AppHandle);

impl Dialogs for TauriDialogs {
    fn pick_folder(&self, title: &str) -> Option<PathBuf> {
        self.0.dialog().file().set_title(title).blocking_pick_folder().and_then(|p| p.into_path().ok())
    }

    fn pick_files(&self, title: &str, filter: &Filter, multiple: bool) -> Vec<PathBuf> {
        let mut d = self.0.dialog().file().set_title(title);
        if !filter.extensions().is_empty() {
            d = d.add_filter(filter.label(), filter.extensions());
        }
        let picked = if multiple { d.blocking_pick_files().unwrap_or_default() } else { d.blocking_pick_file().into_iter().collect() };
        picked.into_iter().filter_map(|p| p.into_path().ok()).collect()
    }

    fn save_file(&self, title: &str, name: &str, ext: &str) -> Option<PathBuf> {
        self.0.dialog().file().set_title(title).set_file_name(name).add_filter(ext, &[ext]).blocking_save_file().and_then(|p| p.into_path().ok())
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let editor = Arc::new(Editor::with_dialogs(Arc::new(TauriDialogs(app.handle().clone()))));

            // An installed app serves the UI bundled in its resources. A development build must serve
            // the freshly built ui/dist instead: Tauri caches a copy of the UI in target/ at build time,
            // and that copy goes stale (a stale copy once produced a blank window).
            let workspace_ui = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/dist"));
            let bundled_ui = app.path().resource_dir().ok().map(|d| d.join("ui"));
            let candidates = if cfg!(debug_assertions) { [Some(workspace_ui), bundled_ui] } else { [bundled_ui, Some(workspace_ui)] };
            let ui_dir = candidates.into_iter().flatten().find(|d| d.join("index.html").is_file());

            let srv = server::bind(0)?;
            let port = server::port_of(&srv);
            std::thread::spawn(move || server::serve(srv, editor, ServerConfig { ui_dir, allow_origins: vec![] }, 8));

            let url = format!("http://127.0.0.1:{port}/").parse()?;
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("Colophon")
                .inner_size(1440.0, 900.0)
                .min_inner_size(960.0, 600.0)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Colophon");
}
