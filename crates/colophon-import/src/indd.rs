//! InDesign (.indd / .indt) importer.
//!
//! Uses the `indd` crate to parse native Adobe InDesign binary files (.indd and .indt)
//! and convert them to an IDML package in memory, which is then imported with full
//! layout, typography, spread geometry, master spreads, vector graphics, styles,
//! swatches, tables, and linked media via [`crate::idml`].

use crate::idml;
use crate::report::ImportReport;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read InDesign document: {0}")]
    Indd(#[from] indd::Error),
    #[error(transparent)]
    Idml(#[from] idml::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Imports `src` (an `.indd` or `.indt` file) into a new project folder `dest`.
pub fn import(src: &Path, dest: &Path) -> Result<ImportReport> {
    let conversion = indd::convert_file(src)?;
    let base_dir = src.parent().map(Path::to_path_buf);
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Imported book".into());
    let previews: Vec<(Vec<String>, Vec<u8>)> = conversion
        .previews
        .into_iter()
        .map(|p| (p.graphics, p.data))
        .collect();

    let mut report = idml::import_bytes(conversion.idml, base_dir, &stem, previews, dest)?;
    for w in conversion.warnings {
        let msg = w.to_string();
        if !report.warnings.contains(&msg) && report.warnings.len() < 200 {
            report.warnings.push(msg);
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_indd_file_returns_clear_error() {
        let dir = tempfile::tempdir().unwrap();
        let junk = dir.path().join("broken.indd");
        std::fs::write(&junk, vec![0u8; 4096]).unwrap();
        let dest = dir.path().join("out.colophon");
        let err = import(&junk, &dest).unwrap_err();
        assert!(matches!(err, Error::Indd(indd::Error::NotIndd)));
        assert!(!dest.exists());
    }
}
