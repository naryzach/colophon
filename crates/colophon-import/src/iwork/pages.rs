//! Pages document -> Colophon book (see `keynote.rs` for the shared drawable conversion).

use super::{Error, Result};
use crate::ImportReport;
use std::path::Path;

pub fn import(_src: &Path, _dest: &Path) -> Result<ImportReport> {
    Err(Error::Msg("Pages import is not implemented yet".into()))
}
