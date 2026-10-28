//! Colophon desktop app.
//!
//! A thin shell: it starts the same local editor server the CLI offers (on a random loopback
//! port), serves the bundled UI from it, and opens a native window on it. All editing logic
//! lives in `colophon-editor`; this file only provides the window, native file dialogs and the
//! hand-over of files from the operating system (double-click / "Open with" in the file
//! explorer, a path on the command line, Finder open events).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use colophon_editor::external;
use colophon_editor::server::{self, ServerConfig};
use colophon_editor::{Dialogs, Editor, Filter};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

/// Files that arrived before the editor existed (a second launch or a Finder event during
/// start-up). They are opened as soon as the app is ready.
static EARLY_OPENS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn early_opens() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    EARLY_OPENS.lock().unwrap_or_else(|e| e.into_inner())
}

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

fn focus_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// The editor session lives in the server, so a reload shows whatever book is open now.
fn reload_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval("window.location.reload()");
    }
}

fn error_dialog(app: &AppHandle, message: String) {
    app.dialog().message(message).title("Colophon").kind(MessageDialogKind::Error).blocking_show();
}

/// Locates a companion `.ibooks` file in the same directory as an `.iba` file.
fn find_companion_ibooks(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    let stem = path.file_stem()?.to_str()?;

    // 1. Direct match: <stem>.ibooks
    let direct = parent.join(format!("{stem}.ibooks"));
    if direct.is_file() {
        return Some(direct);
    }

    // 2. Fuzzy match in the same folder:
    if let Ok(entries) = std::fs::read_dir(parent) {
        let ibooks_files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ibooks")))
            .collect();

        let stem_lower = stem.to_ascii_lowercase();
        let stem_tokens: Vec<&str> = stem_lower.split(|c: char| !c.is_alphanumeric()).filter(|s| s.len() >= 4).collect();
        for ib in &ibooks_files {
            if let Some(ib_stem) = ib.file_stem().and_then(|s| s.to_str()) {
                let ib_lower = ib_stem.to_ascii_lowercase();
                if stem_tokens.iter().any(|&tok| ib_lower.contains(tok)) {
                    return Some(ib.clone());
                }
            }
        }
        if ibooks_files.len() == 1 {
            return Some(ibooks_files[0].clone());
        }
    }
    None
}

/// Opens a file handed over by the operating system in the running editor. It runs on its own
/// thread because it may wait for a dialog, and importing a large document takes seconds.
fn open_in_running_app(app: &AppHandle, paths: Vec<PathBuf>) {
    let Some(path) = paths.into_iter().next() else { return };
    let app = app.clone();
    std::thread::spawn(move || {
        let Some(editor) = app.try_state::<Arc<Editor>>().map(|s| s.inner().clone()) else {
            early_opens().push(path);
            return;
        };

        let mut target_path = path.clone();
        let mut import_as_colophon = false;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();

        if ext == "iba" {
            if let Some(companion) = find_companion_ibooks(&path) {
                focus_main(&app);
                let comp_name = companion.file_name().unwrap_or_default().to_string_lossy();
                let use_companion = app
                    .dialog()
                    .message(format!(
                        "Found companion Apple Books file \"{comp_name}\".\n\n\
                        Would you like to import full typography, styling, and interactive widgets from the companion book into a new editable Colophon document?\n\n\
                        • Import Companion (Recommended): Imports full CSS styles and widgets into an editable Colophon document (leaves original files untouched).\n\n\
                        • Open .IBA Only: Opens the .iba file directly using the native IBA engine."
                    ))
                    .title("Companion Book Found")
                    .kind(MessageDialogKind::Info)
                    .buttons(MessageDialogButtons::OkCancelCustom("Import Companion (Recommended)".into(), "Open .IBA Only".into()))
                    .blocking_show();

                if use_companion {
                    target_path = companion;
                    import_as_colophon = true;
                }
            }
        }

        let name = target_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if editor.has_unsaved_changes() {
            focus_main(&app);
            let proceed = app
                .dialog()
                .message(format!("The open book has unsaved changes.\n\nOpen \"{name}\" anyway and discard them?"))
                .title("Colophon")
                .kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancelCustom("Discard and open".into(), "Keep editing".into()))
                .blocking_show();
            if !proceed {
                return;
            }
        }
        focus_main(&app);
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.set_title(&format!("Colophon - Opening {name}..."));
            let js = format!("window.__colophon_set_opening && window.__colophon_set_opening({});", serde_json::to_string(&name).unwrap_or_default());
            let _ = w.eval(&js);
        }

        let res = if import_as_colophon {
            editor.set_opening(Some(name.clone()));
            struct ClearOnDrop<'a>(&'a Editor);
            impl<'a> Drop for ClearOnDrop<'a> {
                fn drop(&mut self) {
                    self.0.set_opening(None);
                }
            }
            let _guard = ClearOnDrop(&editor);
            editor.call("import_book", serde_json::json!({ "file": target_path, "dest_dir": null })).map(|_| name.clone())
        } else {
            editor.open_external(&target_path)
        };

        match res {
            Ok(_) => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.set_title("Colophon");
                }
                reload_main(&app);
                focus_main(&app);
            }
            Err(e) => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.set_title("Colophon");
                    let _ = w.eval("window.__colophon_set_opening && window.__colophon_set_opening(null);");
                }
                focus_main(&app);
                error_dialog(&app, format!("Could not open \"{name}\".\n\n{e}"));
            }
        }
    });
}

/// A second launch passes its arguments to the running app. Relative paths are relative to
/// where that launch ran, not to this process.
fn absolute_args(argv: Vec<String>, cwd: &str) -> Vec<String> {
    argv.into_iter()
        .enumerate()
        .map(|(i, a)| {
            if i > 0 && !a.starts_with('-') && !a.starts_with("file:") && Path::new(&a).is_relative() {
                Path::new(cwd).join(&a).to_string_lossy().into_owned()
            } else {
                a
            }
        })
        .collect()
}

fn main() {
    tauri::Builder::default()
        // Must be the first plugin: a second launch (a double-click on another book while the app
        // is open) hands its files to this instance and exits instead of opening a second editor.
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let paths = external::paths_from_args(absolute_args(argv, &cwd));
            if paths.is_empty() {
                focus_main(app);
            } else {
                open_in_running_app(app, paths);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let editor = Arc::new(Editor::with_dialogs(Arc::new(TauriDialogs(app.handle().clone()))));
            app.manage(editor.clone());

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

            // A book named on the command line (double-click in the file explorer, "Open with"), plus
            // anything that arrived while the app was starting. The window is already up; it reloads
            // when the book is open.
            let mut startup = external::paths_from_args(std::env::args_os().map(|a| a.to_string_lossy().into_owned()));
            startup.extend(std::mem::take(&mut *early_opens()));
            if !startup.is_empty() {
                open_in_running_app(app.handle(), startup);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Colophon")
        .run(|app, event| {
            // macOS delivers files opened from Finder as events, not as arguments.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = &event {
                let paths: Vec<PathBuf> = urls.iter().filter_map(|u| u.to_file_path().ok()).collect();
                if !paths.is_empty() {
                    open_in_running_app(app, paths);
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}
