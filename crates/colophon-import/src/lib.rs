//! Importers: bring books from other tools into a Colophon project.

pub mod designcraft;
pub mod ibooks;
pub mod idml;
pub mod iwork;
pub mod pptx;
pub mod pubcoder;
pub mod report;

pub use designcraft::import as import_designcraft;
pub use ibooks::import as import_ibooks;
pub use idml::import as import_idml;
pub use iwork::{KeynoteOptions, import_keynote, import_keynote_with, import_pages};
pub use pptx::{Options as PptxOptions, import as import_pptx, import_with as import_pptx_with};
pub use pubcoder::import as import_pubcoder;
pub use report::ImportReport;
