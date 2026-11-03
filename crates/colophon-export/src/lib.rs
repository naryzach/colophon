//! Colophon export formats: PubCoder (.pubcoder), Standalone Web Player (HTML/CSS/JS), and PDF.

pub mod iba;
pub mod ibooks;
pub mod pdf;
pub mod pubcoder;
pub mod web;

pub use iba::{export_iba, export_iba_with_existing};
pub use ibooks::{export_ibooks, export_ibooks_with_existing};
pub use pdf::export_pdf;
pub use pubcoder::export_pubcoder;
pub use web::export_web;

use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error at {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("I/O error: {0}")]
    IoRaw(#[from] io::Error),
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("sqlite error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("epub export error: {0}")]
    Epub(#[from] colophon_epub::Error),
    #[error("image error: {0}")]
    Image(#[from] image::ImageError),
    #[error("{0}")]
    Custom(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn io_err(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io { path: path.to_path_buf(), source }
}
