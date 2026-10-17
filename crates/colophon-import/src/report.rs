//! What an importer tells the author about what it did.

use std::collections::BTreeMap;

#[derive(Debug, Default, Clone)]
pub struct ImportReport {
    pub title: String,
    pub pages: usize,
    pub objects: usize,
    pub assets: usize,
    pub asset_bytes: u64,
    pub page_size: (f32, f32),
    /// Widgets and objects that were turned into something Colophon has, by source kind
    /// (for example `gallery` or `pop-over -> hidden card`).
    pub converted: BTreeMap<String, usize>,
    /// Object kinds that could not be converted (count per source type).
    pub unsupported: BTreeMap<String, usize>,
    pub warnings: Vec<String>,
}

impl ImportReport {
    pub fn warn(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        if !self.warnings.contains(&m) && self.warnings.len() < 200 {
            self.warnings.push(m);
        }
    }

    pub fn converted(&mut self, what: impl Into<String>) {
        *self.converted.entry(what.into()).or_default() += 1;
    }

    pub fn converted_n(&mut self, what: impl Into<String>, n: usize) {
        *self.converted.entry(what.into()).or_default() += n;
    }

    pub fn unsupported(&mut self, what: impl Into<String>) {
        *self.unsupported.entry(what.into()).or_default() += 1;
    }
}
