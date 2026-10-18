//! The iWork package: a zip (or an unpacked folder) of `.iwa` archive files plus `Data/` media.

use super::proto::{Msg, read_varint};
use super::snappy;
use super::{Error, Result, ty};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

/// Where the files of the package are read from.
pub enum Pkg {
    Zip(ZipArchive<BufReader<File>>),
    Dir(PathBuf),
}

impl Pkg {
    pub fn open(path: &Path) -> Result<Pkg> {
        let io = |source| Error::Io { path: path.to_path_buf(), source };
        if path.is_dir() {
            return Ok(Pkg::Dir(path.to_path_buf()));
        }
        let file = File::open(path).map_err(io)?;
        match ZipArchive::new(BufReader::new(file)) {
            Ok(z) => Ok(Pkg::Zip(z)),
            Err(e) => Err(Error::Msg(format!("{} is not an iWork file (it is not a zip archive: {e})", path.display()))),
        }
    }

    pub fn names(&self) -> Vec<String> {
        match self {
            Pkg::Zip(z) => z.file_names().map(String::from).collect(),
            Pkg::Dir(root) => {
                let mut out = vec![];
                walk(root, root, &mut out);
                out
            }
        }
    }

    #[allow(dead_code)]
    pub fn exists(&self, name: &str) -> bool {
        match self {
            Pkg::Zip(z) => z.index_for_name(name).is_some(),
            Pkg::Dir(root) => root.join(name).is_file(),
        }
    }

    pub fn read(&mut self, name: &str) -> Result<Vec<u8>> {
        match self {
            Pkg::Zip(z) => {
                let mut f = z.by_name(name).map_err(|e| Error::Msg(format!("{name}: {e}")))?;
                let mut v = Vec::with_capacity(f.size() as usize);
                f.read_to_end(&mut v).map_err(|e| Error::Msg(format!("{name}: {e}")))?;
                Ok(v)
            }
            Pkg::Dir(root) => std::fs::read(root.join(name)).map_err(|source| Error::Io { path: root.join(name), source }),
        }
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// One message of an archive record.
#[derive(Debug, Clone)]
pub struct Obj {
    pub ty: u32,
    pub data: Vec<u8>,
}

impl Obj {
    pub fn msg(&self) -> Option<Msg<'_>> {
        Msg::parse(&self.data)
    }
}

/// A media file referenced by a `TSP.DataReference`.
#[derive(Debug, Clone, Default)]
pub struct DataInfo {
    pub file_name: String,
    pub preferred_name: String,
}

/// Every archived object of a document, by object id.
pub struct Doc {
    objects: HashMap<u64, Vec<Obj>>,
    datas: HashMap<u64, DataInfo>,
    /// Names of the files in the package (to check that a data file exists).
    names: HashSet<String>,
}

impl Doc {
    /// Reads every archive of the document; the package is returned too, for reading media later.
    pub fn load(path: &Path) -> Result<(Doc, Pkg)> {
        let mut pkg = Pkg::open(path)?;
        let all_names = pkg.names();
        let mut names: Vec<String> = all_names.iter().filter(|n| n.starts_with("Index/") && n.ends_with(".iwa")).cloned().collect();
        if names.is_empty() {
            let old = all_names.iter().any(|n| n.ends_with("index.xml") || n.ends_with("index.apxl") || n.ends_with("index.xml.gz") || n.ends_with("index.apxl.gz"));
            return Err(Error::Msg(if old {
                "this is an iWork '09 (or older) file, which stores its content as XML; open it in a current Keynote/Pages and save it again, or export it to PowerPoint/Word/PDF and use that importer".into()
            } else if all_names.iter().any(|n| n == "Index.zip") {
                "this iWork package keeps its content in Index.zip (an old iCloud layout); open and re-save it in a current Keynote/Pages first".into()
            } else {
                format!("{} has no Index/*.iwa files; it does not look like a Keynote or Pages document", path.display())
            }));
        }
        names.sort();
        let mut objects: HashMap<u64, Vec<Obj>> = HashMap::new();
        for name in &names {
            let raw = pkg.read(name)?;
            let bytes = snappy::decompress_iwa(&raw).map_err(|e| Error::Msg(format!("{name}: {e}")))?;
            split_archives(&bytes, &mut objects).map_err(|e| Error::Msg(format!("{name}: {e}")))?;
        }
        let mut doc = Doc { objects, datas: HashMap::new(), names: all_names.into_iter().collect() };
        doc.read_data_table();
        Ok((doc, pkg))
    }

    /// Splits `data` (already decompressed archive stream) into the document; used by tests.
    #[cfg(test)]
    pub fn from_stream(bytes: &[u8]) -> Doc {
        let mut objects = HashMap::new();
        split_archives(bytes, &mut objects).unwrap();
        let mut doc = Doc { objects, datas: HashMap::new(), names: HashSet::new() };
        doc.read_data_table();
        doc
    }

    fn read_data_table(&mut self) {
        let mut datas = HashMap::new();
        for objs in self.objects.values() {
            for o in objs.iter().filter(|o| o.ty == ty::PACKAGE_METADATA) {
                let Some(m) = o.msg() else { continue };
                for d in m.msgs(4) {
                    if let Some(id) = d.u64(1) {
                        datas.insert(id, DataInfo { preferred_name: d.str(3).unwrap_or("").to_string(), file_name: d.str(4).unwrap_or("").to_string() });
                    }
                }
            }
        }
        self.datas = datas;
    }

    /// The first object with this id.
    pub fn first(&self, id: u64) -> Option<&Obj> {
        self.objects.get(&id)?.first()
    }

    /// The first message with this id and one of the given types.
    pub fn of(&self, id: u64, types: &[u32]) -> Option<&Obj> {
        self.objects.get(&id)?.iter().find(|o| types.contains(&o.ty))
    }

    /// Message of an object known to be of type `t`.
    pub fn msg_of(&self, id: u64, t: u32) -> Option<Msg<'_>> {
        self.of(id, &[t])?.msg()
    }

    /// Ids of all objects holding a message of type `t`, ascending.
    pub fn ids_of(&self, t: u32) -> Vec<u64> {
        let mut ids: Vec<u64> = self.objects.iter().filter(|(_, v)| v.iter().any(|o| o.ty == t)).map(|(k, _)| *k).collect();
        ids.sort_unstable();
        ids
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn data_info(&self, id: u64) -> Option<&DataInfo> {
        self.datas.get(&id)
    }

    /// Path inside the package of a data file (`Data/<name>`), if it exists there.
    pub fn data_path(&self, id: u64) -> Option<String> {
        let info = self.datas.get(&id)?;
        [&info.file_name, &info.preferred_name].into_iter().filter(|n| !n.is_empty()).map(|n| format!("Data/{n}")).find(|p| self.names.contains(p))
    }
}

fn split_archives(bytes: &[u8], out: &mut HashMap<u64, Vec<Obj>>) -> std::result::Result<(), String> {
    let mut i = 0;
    while i < bytes.len() {
        let len = read_varint(bytes, &mut i).ok_or("truncated archive header")? as usize;
        let head = bytes.get(i..i.checked_add(len).ok_or("bad archive length")?).ok_or("truncated archive header")?;
        i += len;
        let info = Msg::parse(head).ok_or("malformed ArchiveInfo")?;
        let id = info.u64(1).unwrap_or(0);
        for mi in info.msgs(2) {
            let t = mi.u32(1).unwrap_or(0);
            let l = mi.u64(3).unwrap_or(0) as usize;
            let payload = bytes.get(i..i.checked_add(l).ok_or("bad payload length")?).ok_or("truncated archive payload")?;
            i += l;
            out.entry(id).or_default().push(Obj { ty: t, data: payload.to_vec() });
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::super::proto::tests::*;
    use super::*;

    /// Builds a decompressed archive stream: `(id, [(type, payload)])`.
    pub fn stream(archives: &[(u64, Vec<(u32, Vec<u8>)>)]) -> Vec<u8> {
        let mut out = vec![];
        for (id, msgs) in archives {
            let mut info = field_varint(1, *id);
            for (t, p) in msgs {
                let mut mi = field_varint(1, u64::from(*t));
                mi.extend(field_varint(3, p.len() as u64));
                info.extend(field_bytes(2, &mi));
            }
            out.extend(varint(info.len() as u64));
            out.extend(info);
            for (_, p) in msgs {
                out.extend_from_slice(p);
            }
        }
        out
    }

    #[test]
    fn splits_archives_and_finds_objects() {
        let s = stream(&[(7, vec![(5, field_varint(1, 42))]), (9, vec![(10, vec![]), (11, field_varint(2, 3))])]);
        let doc = Doc::from_stream(&s);
        assert_eq!(doc.len(), 2);
        assert_eq!(doc.msg_of(7, 5).unwrap().u64(1), Some(42));
        assert!(doc.of(9, &[11]).is_some());
        assert!(doc.of(9, &[12]).is_none());
        assert_eq!(doc.ids_of(10), vec![9]);
    }

    #[test]
    fn truncated_stream_is_an_error() {
        let mut s = stream(&[(7, vec![(5, field_varint(1, 42))])]);
        s.pop();
        let mut m = HashMap::new();
        assert!(split_archives(&s, &mut m).is_err());
    }

    #[test]
    fn data_table_is_read_from_package_metadata() {
        let mut d = field_varint(1, 11329);
        d.extend(field_bytes(3, b"st-X.jpg"));
        d.extend(field_bytes(4, b"st-X-11329.jpg"));
        let meta = field_bytes(4, &d);
        let doc = Doc::from_stream(&stream(&[(2, vec![(ty::PACKAGE_METADATA, meta)])]));
        let info = doc.data_info(11329).unwrap();
        assert_eq!(info.file_name, "st-X-11329.jpg");
        assert_eq!(info.preferred_name, "st-X.jpg");
    }
}
