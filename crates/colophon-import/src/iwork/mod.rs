//! Keynote (`.key`) and Pages (`.pages`) importers.
//!
//! Both are "modern iWork" files: a zip of Snappy-compressed protobuf archives (`Index/*.iwa`) plus
//! the media in `Data/`. [`snappy`] and [`proto`] read the containers, [`archive`] indexes every
//! archived object by id, and the converters walk those objects by their (reverse-engineered) field
//! numbers. See `docs/importers/iwork.md` for the formats and what is and is not converted.

mod archive;
mod draw;
mod images;
mod keynote;
mod pages;
mod proto;
mod shapes;
mod snappy;
mod style;
#[cfg(test)]
mod tests;
mod text;

use crate::ImportReport;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Msg(String),
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error(transparent)]
    Project(#[from] colophon_core::project::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Numeric message types of the archives this importer reads.
pub mod ty {
    pub const KN_DOCUMENT: u32 = 1;
    pub const KN_SHOW: u32 = 2;
    pub const KN_SLIDE_NODE: u32 = 4;
    pub const KN_SLIDE: u32 = 5;
    pub const KN_PLACEHOLDER: u32 = 7;
    pub const KN_PLACEHOLDER_B: u32 = 12;
    pub const KN_BUILD: u32 = 8;
    pub const KN_SLIDE_STYLE: u32 = 9;

    pub const TSWP_STORAGE: u32 = 2001;
    pub const TSWP_STORAGE_B: u32 = 2005;
    pub const TSWP_SHAPE_INFO: u32 = 2011;
    pub const TSWP_CHARACTER_STYLE: u32 = 2021;
    pub const TSWP_PARAGRAPH_STYLE: u32 = 2022;
    pub const TSWP_LIST_STYLE: u32 = 2023;
    pub const TSWP_SHAPE_STYLE: u32 = 2025;
    pub const TSWP_HYPERLINK_FIELD: u32 = 2032;

    pub const TSD_SHAPE: u32 = 3004;
    pub const TSD_IMAGE: u32 = 3005;
    pub const TSD_MASK: u32 = 3006;
    pub const TSD_MOVIE: u32 = 3007;
    pub const TSD_GROUP: u32 = 3008;
    pub const TSD_CONNECTION_LINE: u32 = 3009;
    pub const TSD_SHAPE_STYLE: u32 = 3015;
    pub const TSD_MEDIA_STYLE: u32 = 3016;

    pub const PACKAGE_METADATA: u32 = 11006;

    // Pages (TP.*)
    pub const TP_DOCUMENT: u32 = 10000;
    pub const TP_FLOATING_DRAWABLES: u32 = 10010;
    pub const TP_SECTION: u32 = 10011;
    pub const TP_Z_ORDER: u32 = 10015;
}

/// Adds a warning to the report once (the report keeps at most 200).
pub(crate) fn warn(report: &mut ImportReport, msg: impl Into<String>) {
    let m = msg.into();
    if !report.warnings.contains(&m) && report.warnings.len() < 200 {
        report.warnings.push(m);
    }
}

/// Counts something that was not converted.
pub(crate) fn unsupported(report: &mut ImportReport, what: impl Into<String>) {
    *report.unsupported.entry(what.into()).or_default() += 1;
}

/// How a Keynote deck is laid out in the new book.
#[derive(Debug, Clone, Default)]
pub struct KeynoteOptions {
    /// One page holding every slide (slide objects tagged `dk-<key>` and `dk-<key>-sN`, the first
    /// slide visible, the others starting hidden, slide links becoming hide/show actions) instead of
    /// one page per slide with go-to-page actions.
    pub deck: bool,
    /// The deck key used in the tags (`dk-<key>`); defaults to the file name.
    pub key: Option<String>,
}

/// Imports a Keynote presentation (`.key`) into a new project folder `dest`, one page per slide.
pub fn import_keynote(src: &Path, dest: &Path) -> Result<ImportReport> {
    keynote::import(src, dest, &KeynoteOptions::default())
}

/// Like [`import_keynote`] with options (`--deck` mode).
pub fn import_keynote_with(src: &Path, dest: &Path, opts: &KeynoteOptions) -> Result<ImportReport> {
    keynote::import(src, dest, opts)
}

/// Imports a Pages document (`.pages`) into a new project folder `dest`, one page per document page.
pub fn import_pages(src: &Path, dest: &Path) -> Result<ImportReport> {
    pages::import(src, dest)
}
