use std::process::Command;
use tempfile::tempdir;

fn colophon_bin() -> &'static str {
    env!("CARGO_BIN_EXE_colophon")
}

#[test]
fn test_cli_build_all_formats() {
    let temp = tempdir().unwrap();
    let demo_dir = temp.path().join("demo.colophon");

    // 1. Create demo project
    let status = Command::new(colophon_bin())
        .args(["demo", demo_dir.to_str().unwrap()])
        .status()
        .expect("failed to run colophon demo");
    assert!(status.success(), "colophon demo failed");

    // 2. Build EPUB
    let epub_out = temp.path().join("demo.epub");
    let status = Command::new(colophon_bin())
        .args(["build", demo_dir.to_str().unwrap(), "--out", epub_out.to_str().unwrap(), "--force"])
        .status()
        .expect("failed to run colophon build epub");
    assert!(status.success(), "colophon build epub failed");
    assert!(epub_out.is_file(), "demo.epub missing");

    // 3. Build PubCoder
    let pubcoder_out = temp.path().join("demo.pubcoder");
    let status = Command::new(colophon_bin())
        .args(["build", demo_dir.to_str().unwrap(), "--format", "pubcoder", "--out", pubcoder_out.to_str().unwrap(), "--force"])
        .status()
        .expect("failed to run colophon build pubcoder");
    assert!(status.success(), "colophon build pubcoder failed");
    assert!(pubcoder_out.is_file(), "demo.pubcoder missing");

    // 4. Build Standalone Web Publication
    let web_out = temp.path().join("demo-web");
    let status = Command::new(colophon_bin())
        .args(["build", demo_dir.to_str().unwrap(), "--web", web_out.to_str().unwrap(), "--force"])
        .status()
        .expect("failed to run colophon build web");
    assert!(status.success(), "colophon build web failed");
    assert!(web_out.join("index.html").is_file(), "index.html missing from web publication");

    // 5. Build PDF
    let pdf_out = temp.path().join("demo.pdf");
    let status = Command::new(colophon_bin())
        .args(["build", demo_dir.to_str().unwrap(), "--pdf", pdf_out.to_str().unwrap(), "--force"])
        .status()
        .expect("failed to run colophon build pdf");
    assert!(status.success(), "colophon build pdf failed");
    assert!(pdf_out.is_file(), "demo.pdf missing");
}
