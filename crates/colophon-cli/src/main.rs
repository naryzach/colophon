use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use colophon_core::{Project, Severity, validate};
use colophon_epub::{ExportOptions, export_dir, export_epub};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "colophon", version, about = "Colophon: author interactive fixed-layout books and export them as EPUB 3")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create an empty project
    New {
        /// Project folder to create (e.g. my-book.colophon)
        dir: PathBuf,
        #[arg(long, default_value = "Untitled Book")]
        title: String,
    },
    /// Create the showcase project (every object type and action)
    Demo { dir: PathBuf },
    /// Bring a book in from another tool
    Import {
        #[command(subcommand)]
        from: ImportFrom,
    },
    /// Print a summary of a project
    Info { project: PathBuf },
    /// Validate a project: broken links, missing assets, quiz mistakes, accessibility
    Check { project: PathBuf },
    /// Run the browser editor (a local web server; the desktop app embeds the same editor)
    Serve {
        /// Project to open on start
        project: Option<PathBuf>,
        #[arg(long, default_value_t = 8792)]
        port: u16,
        /// Folder containing the built editor UI (ui/dist)
        #[arg(long)]
        ui: Option<PathBuf>,
        /// Allow the Vite dev server (localhost:5173) to call the API
        #[arg(long)]
        dev: bool,
    },
    /// Export a project (EPUB 3, PubCoder, standalone Web publication, or PDF)
    Build {
        project: PathBuf,
        /// Export format: epub (default), pubcoder, ibooks, web (or html), pdf
        #[arg(short, long, default_value = "epub")]
        format: String,
        /// Output file or directory (default: based on format and project name)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Write an unpacked package to this folder instead of an .epub
        #[arg(long)]
        unpacked: Option<PathBuf>,
        /// Export as standalone web player (shorthand for --format web)
        #[arg(long)]
        web: Option<PathBuf>,
        /// Export as PDF (shorthand for --format pdf)
        #[arg(long)]
        pdf: Option<PathBuf>,
        /// Export even if validation reports errors
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum ImportFrom {
    /// A PubCoder project (.pubcoder)
    Pubcoder {
        file: PathBuf,
        /// Project folder to create (e.g. my-book.colophon)
        dest: PathBuf,
    },
    /// An EPUB publication (.epub)
    Epub {
        file: PathBuf,
        /// Project folder to create (e.g. my-book.colophon)
        dest: PathBuf,
    },
    /// An iBooks Author book: the exported .ibooks file (an .iba authoring bundle is explained, not read)
    Ibooks {
        file: PathBuf,
        /// Project folder to create (e.g. my-book.colophon)
        dest: PathBuf,
    },
    /// An InDesign IDML file (.idml; in InDesign: File > Save As... or Export > InDesign Markup)
    Idml {
        file: PathBuf,
        /// Project folder to create (e.g. my-book.colophon)
        dest: PathBuf,
    },
    /// An InDesign document (.indd) or template (.indt)
    Indd {
        file: PathBuf,
        /// Project folder to create (e.g. my-book.colophon)
        dest: PathBuf,
    },
    /// A DesignCraft document (.designcraft)
    Designcraft {
        file: PathBuf,
        /// Project folder to create (e.g. my-book.colophon)
        dest: PathBuf,
    },
    /// A Keynote presentation (.key)
    Keynote {
        file: PathBuf,
        /// Project folder to create (e.g. my-deck.colophon)
        dest: PathBuf,
        /// Put the whole deck on one page: slide objects tagged dk-<key> / dk-<key>-sN, the first slide
        /// shown and the others hidden, slide links as hide/show actions (instead of one page per slide)
        #[arg(long)]
        deck: bool,
        /// Deck key for the tags (default: the file name)
        #[arg(long)]
        key: Option<String>,
    },
    /// A Pages document (.pages)
    Pages {
        file: PathBuf,
        /// Project folder to create (e.g. my-doc.colophon)
        dest: PathBuf,
    },
    /// A PowerPoint deck (.pptx): one page per slide, or the whole interactive deck on one page
    Pptx {
        file: PathBuf,
        /// Project folder to create (e.g. my-book.colophon)
        dest: PathBuf,
        /// Put the whole deck on one page: slide-jump links show and hide tagged objects
        #[arg(long)]
        deck: bool,
        /// Tag name for the deck (tags are dk-<key> and dk-<key>-sN); default: the file name
        #[arg(long)]
        key: Option<String>,
        /// Scale the page to this width in pixels (slides are 96 px per inch)
        #[arg(long)]
        width: Option<f32>,
    },
    /// A PDF document: every page becomes a page of the book
    Pdf {
        file: PathBuf,
        /// Project folder to create (e.g. my-book.colophon)
        dest: PathBuf,
        /// "image": a picture of each page with invisible text on top; "text": editable text boxes, images and shapes
        #[arg(long, default_value = "image", value_parser = ["image", "text"])]
        mode: String,
        /// Password of an encrypted PDF
        #[arg(long)]
        password: Option<String>,
        /// Image mode: pixels drawn per page pixel
        #[arg(long, default_value_t = 2.0)]
        scale: f32,
        /// Width of a book page in px (default: the PDF page width at 96 dpi)
        #[arg(long)]
        page_width: Option<f32>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Cmd::New { dir, title } => {
            let p = Project::create(&dir, &title)?;
            println!("Created {} ({} page)", p.root.display(), p.book.pages.len());
        }
        Cmd::Demo { dir } => {
            let p = colophon_core::demo::create(&dir)?;
            println!("Created showcase project {} ({} pages)", p.root.display(), p.book.pages.len());
        }
        Cmd::Import { from: ImportFrom::Pubcoder { file, dest } } => import_with("PubCoder", &file, &dest, colophon_import::import_pubcoder)?,
        Cmd::Import { from: ImportFrom::Epub { file, dest } } => import_with("EPUB", &file, &dest, colophon_import::import_epub)?,
        Cmd::Import { from: ImportFrom::Ibooks { file, dest } } => import_with("iBooks Author", &file, &dest, colophon_import::import_ibooks)?,
        Cmd::Import { from: ImportFrom::Idml { file, dest } } => import_with("InDesign IDML", &file, &dest, colophon_import::import_idml)?,
        Cmd::Import { from: ImportFrom::Indd { file, dest } } => import_with("InDesign", &file, &dest, colophon_import::import_indd)?,
        Cmd::Import { from: ImportFrom::Designcraft { file, dest } } => import_with("DesignCraft", &file, &dest, colophon_import::import_designcraft)?,
        Cmd::Import { from: ImportFrom::Keynote { file, dest, deck, key } } => import_keynote(&file, &dest, deck, key)?,
        Cmd::Import { from: ImportFrom::Pages { file, dest } } => import_pages(&file, &dest)?,
        Cmd::Import { from: ImportFrom::Pptx { file, dest, deck, key, width } } => import_pptx(&file, &dest, colophon_import::PptxOptions { deck, key, width })?,
        Cmd::Import { from: ImportFrom::Pdf { file, dest, mode, password, scale, page_width } } => import_pdf(&file, &dest, &mode, password, scale, page_width)?,
        Cmd::Info { project } => info(&project)?,
        Cmd::Check { project } => {
            let p = Project::open(&project)?;
            let errors = report_issues(&p);
            if errors > 0 {
                std::process::exit(1);
            }
        }
        Cmd::Build { project, format, out, unpacked, web, pdf, force } => build(&project, &format, out, unpacked, web, pdf, force)?,
        Cmd::Serve { project, port, ui, dev } => serve(project, port, ui, dev)?,
    }
    Ok(())
}

fn info(project: &Path) -> Result<()> {
    let p = Project::open(project)?;
    let b = &p.book;
    let mut objects = 0usize;
    for pg in &b.pages {
        colophon_core::walk_all(&pg.objects, &mut |_| objects += 1);
    }
    println!("{}", b.meta.title);
    println!("  authors   : {}", b.meta.authors.join(", "));
    println!("  page size : {} x {}", b.page_size.w, b.page_size.h);
    println!("  pages     : {}", b.pages.len());
    println!("  objects   : {objects}");
    println!("  masters   : {}", b.masters.len());
    Ok(())
}

/// Prints validation results and returns the number of errors.
fn report_issues(p: &Project) -> usize {
    let issues = validate(&p.book, Some(&p.assets_dir()));
    let mut errors = 0;
    for i in &issues {
        let tag = match i.severity {
            Severity::Error => {
                errors += 1;
                "error  "
            }
            Severity::Warning => "warning",
            Severity::Info => "info   ",
        };
        let place = match (&i.page, &i.object) {
            (Some(pg), Some(o)) => format!("{pg}/{o}"),
            (Some(pg), None) => pg.clone(),
            (None, Some(o)) => format!("master/{o}"),
            (None, None) => "book".into(),
        };
        println!("{tag} [{}] {place}: {}", i.code, i.message);
    }
    let warnings = issues.iter().filter(|i| i.severity == Severity::Warning).count();
    println!("{errors} error(s), {warnings} warning(s), {} note(s)", issues.len() - errors - warnings);
    errors
}

fn build(
    project: &Path,
    format: &str,
    out: Option<PathBuf>,
    unpacked: Option<PathBuf>,
    web: Option<PathBuf>,
    pdf: Option<PathBuf>,
    force: bool,
) -> Result<()> {
    let p = Project::open(project)?;
    let errors = report_issues(&p);
    if errors > 0 && !force {
        bail!("{errors} validation error(s); fix them or pass --force");
    }
    let stem = project
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "book".into());

    if let Some(dir) = unpacked {
        let opts = ExportOptions::default();
        let r = export_dir(&p.book, &p.assets_dir(), &dir, &opts).context("export failed")?;
        println!("Wrote unpacked package to {}", dir.display());
        println!("{} pages, {} assets ({:.1} MB of media)", r.pages, r.assets, r.asset_bytes as f64 / 1_048_576.0);
        for w in &r.warnings {
            println!("warning: {w}");
        }
        return Ok(());
    }

    let effective_format = if web.is_some() {
        "web"
    } else if pdf.is_some() {
        "pdf"
    } else {
        format
    };

    match effective_format.to_lowercase().as_str() {
        "epub" => {
            let out = out.unwrap_or_else(|| PathBuf::from(format!("{stem}.epub")));
            let opts = ExportOptions::default();
            let r = export_epub(&p.book, &p.assets_dir(), &out, &opts).context("export failed")?;
            let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
            println!("Wrote {} ({:.1} MB)", out.display(), size as f64 / 1_048_576.0);
            println!("{} pages, {} assets ({:.1} MB of media)", r.pages, r.assets, r.asset_bytes as f64 / 1_048_576.0);
            for w in &r.warnings {
                println!("warning: {w}");
            }
        }
        "pubcoder" => {
            let out = out.unwrap_or_else(|| PathBuf::from(format!("{stem}.pubcoder")));
            colophon_export::export_pubcoder(&p.book, &p.assets_dir(), &out).context("pubcoder export failed")?;
            let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
            println!("Wrote PubCoder package {} ({:.1} MB)", out.display(), size as f64 / 1_048_576.0);
            println!("{} pages, {} masters", p.book.pages.len(), p.book.masters.len());
        }
        "web" | "html" => {
            let out = web.or(out).unwrap_or_else(|| PathBuf::from(format!("{stem}-web")));
            let r = colophon_export::export_web(&p.book, &p.assets_dir(), &out).context("web export failed")?;
            println!("Wrote standalone web publication to {}", out.display());
            println!("Open {} in your web browser to read", out.join("index.html").display());
            println!("{} pages, {} assets ({:.1} MB of media)", r.pages, r.assets, r.asset_bytes as f64 / 1_048_576.0);
            for w in &r.warnings {
                println!("warning: {w}");
            }
        }
        "pdf" => {
            let out = pdf.or(out).unwrap_or_else(|| PathBuf::from(format!("{stem}.pdf")));
            colophon_export::export_pdf(&p.book, &p.assets_dir(), &out).context("pdf export failed")?;
            let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
            println!("Wrote PDF document {} ({:.1} MB)", out.display(), size as f64 / 1_048_576.0);
            println!("{} pages", p.book.pages.len());
        }
        "ibooks" | "ibook" | "iba" => {
            let default_ext = if effective_format.eq_ignore_ascii_case("iba") { "iba" } else { "ibooks" };
            let out = out.unwrap_or_else(|| PathBuf::from(format!("{stem}.{default_ext}")));
            let r = colophon_export::export_ibooks(&p.book, &p.assets_dir(), &out).context("ibooks export failed")?;
            let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
            println!("Wrote Apple iBooks publication {} ({:.1} MB)", out.display(), size as f64 / 1_048_576.0);
            println!("{} pages, {} assets ({:.1} MB of media)", r.pages, r.assets, r.asset_bytes as f64 / 1_048_576.0);
            for w in &r.warnings {
                println!("warning: {w}");
            }
        }
        other => {
            bail!("unknown export format {other:?}; supported formats are epub, pubcoder, ibooks, web, pdf");
        }
    }

    Ok(())
}

fn serve(project: Option<PathBuf>, port: u16, ui: Option<PathBuf>, dev: bool) -> Result<()> {
    use colophon_editor::{Editor, server};
    let editor = std::sync::Arc::new(Editor::with_dialogs(std::sync::Arc::new(colophon_editor::NativeDialogs)));
    if let Some(p) = project {
        editor.call("open_project", serde_json::json!({ "path": p })).map_err(|e| anyhow::anyhow!(e))?;
        println!("Opened {}", p.display());
    }
    let srv = server::bind(port).with_context(|| format!("could not listen on 127.0.0.1:{port}"))?;
    let port = server::port_of(&srv);
    let default_ui = ui.or_else(|| {
        let candidates = [
            PathBuf::from("ui/dist"),
            PathBuf::from("../ui/dist"),
            std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("ui"))).unwrap_or_default(),
        ];
        candidates.into_iter().find(|d| d.join("index.html").is_file())
    });
    let mut cfg = server::ServerConfig { ui_dir: default_ui, ..Default::default() };
    if dev {
        cfg.allow_origins = vec!["http://localhost:5173".into(), "http://127.0.0.1:5173".into()];
    }
    println!("Colophon editor API on http://127.0.0.1:{port}  (Ctrl+C to stop)");
    server::serve(srv, editor, cfg, 8);
    Ok(())
}

/// Runs an importer, prints its report, then validates the new project the way `check` does.
fn import_with<E: std::error::Error + Send + Sync + 'static>(
    what: &str,
    file: &Path,
    dest: &Path,
    run: impl FnOnce(&Path, &Path) -> std::result::Result<colophon_import::ImportReport, E>,
) -> Result<()> {
    println!("Importing {what} book {} ...", file.display());
    let r = run(file, dest).with_context(|| format!("could not import {}", file.display()))?;
    println!("\"{}\"", r.title);
    println!("  page size : {} x {}", r.page_size.0, r.page_size.1);
    println!("  pages     : {}", r.pages);
    println!("  objects   : {}", r.objects);
    println!("  assets    : {} ({:.1} MB copied)", r.assets, r.asset_bytes as f64 / 1_048_576.0);
    if !r.converted.is_empty() {
        println!("  converted:");
        for (k, n) in &r.converted {
            println!("    {k} x{n}");
        }
    }
    if !r.unsupported.is_empty() {
        println!("  not converted:");
        for (k, n) in &r.unsupported {
            println!("    {k} x{n}");
        }
    }
    for w in &r.warnings {
        println!("warning: {w}");
    }
    println!();
    let p = Project::open(dest)?;
    report_issues(&p);
    println!("Created {}", dest.display());
    Ok(())
}

fn import_keynote(file: &Path, dest: &Path, deck: bool, key: Option<String>) -> Result<()> {
    println!("Importing {} ...", file.display());
    let opts = colophon_import::KeynoteOptions { deck, key };
    let r = colophon_import::import_keynote_with(file, dest, &opts).with_context(|| format!("could not import {}", file.display()))?;
    finish_iwork_import(&r, dest)
}

fn import_pages(file: &Path, dest: &Path) -> Result<()> {
    println!("Importing {} ...", file.display());
    let r = colophon_import::import_pages(file, dest).with_context(|| format!("could not import {}", file.display()))?;
    finish_iwork_import(&r, dest)
}

fn finish_iwork_import(r: &colophon_import::ImportReport, dest: &Path) -> Result<()> {
    println!("\"{}\"", r.title);
    println!("  page size : {} x {}", r.page_size.0, r.page_size.1);
    println!("  pages     : {}", r.pages);
    println!("  objects   : {}", r.objects);
    println!("  assets    : {} ({:.1} MB written)", r.assets, r.asset_bytes as f64 / 1_048_576.0);
    if !r.unsupported.is_empty() {
        println!("  not converted:");
        for (k, n) in &r.unsupported {
            println!("    {k} x{n}");
        }
    }
    for w in &r.warnings {
        println!("warning: {w}");
    }
    println!();
    let p = Project::open(dest)?;
    report_issues(&p);
    println!("Created {}", dest.display());
    Ok(())
}

fn import_pptx(file: &Path, dest: &Path, opts: colophon_import::PptxOptions) -> Result<()> {
    println!("Importing {} ...", file.display());
    let r = colophon_import::import_pptx_with(file, dest, &opts).with_context(|| format!("could not import {}", file.display()))?;
    println!("\"{}\"", r.title);
    println!("  page size : {} x {}", r.page_size.0, r.page_size.1);
    println!("  pages     : {}", r.pages);
    println!("  objects   : {}", r.objects);
    println!("  assets    : {} ({:.1} MB copied)", r.assets, r.asset_bytes as f64 / 1_048_576.0);
    if !r.unsupported.is_empty() {
        println!("  not converted:");
        for (k, n) in &r.unsupported {
            println!("    {k} x{n}");
        }
    }
    for w in &r.warnings {
        println!("warning: {w}");
    }
    println!();
    let p = Project::open(dest)?;
    report_issues(&p);
    println!("Created {}", dest.display());
    Ok(())
}

fn import_pdf(file: &Path, dest: &Path, mode: &str, password: Option<String>, scale: f32, page_width: Option<f32>) -> Result<()> {
    let opts = colophon_import::PdfOptions { mode: mode.parse().map_err(|e: String| anyhow::anyhow!(e))?, password, scale, page_width, ..Default::default() };
    println!("Importing {} ({mode} mode) ...", file.display());
    let r = colophon_import::import_pdf_with(file, dest, &opts).with_context(|| format!("could not import {}", file.display()))?;
    println!("\"{}\"", r.title);
    println!("  page size : {} x {}", r.page_size.0, r.page_size.1);
    println!("  pages     : {}", r.pages);
    println!("  objects   : {}", r.objects);
    println!("  assets    : {} ({:.1} MB written)", r.assets, r.asset_bytes as f64 / 1_048_576.0);
    if !r.unsupported.is_empty() {
        println!("  not converted:");
        for (k, n) in &r.unsupported {
            println!("    {k} x{n}");
        }
    }
    for w in &r.warnings {
        println!("warning: {w}");
    }
    println!();
    let p = Project::open(dest)?;
    report_issues(&p);
    println!("Created {}", dest.display());
    Ok(())
}
