//! CSEET: minimal VPK v1 writer (single file, data stored after the tree), used to pack Workshop addons.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use crate::VpkError;

/// Largest single-file VPK this writer makes (entry offsets are 32 bit).
pub const MAX_SINGLE_VPK: u64 = u32::MAX as u64;

/// Writes `files` (virtual path, bytes source on disk) into one VPK v1 file at `out`.
/// Paths are normalized to lower case with forward slashes. Returns the bytes written.
pub fn write_vpk(out: &Path, files: &[(String, std::path::PathBuf)]) -> Result<u64, VpkError> {
    // ext -> dir -> name -> source
    let mut tree: BTreeMap<String, BTreeMap<String, BTreeMap<String, &Path>>> = BTreeMap::new();
    for (vpath, src) in files {
        let p = vpath.replace('\\', "/").to_ascii_lowercase();
        let p = p.trim_start_matches('/');
        let (dir, file) = match p.rfind('/') {
            Some(i) => (&p[..i], &p[i + 1..]),
            None => ("", p),
        };
        let (name, ext) = match file.rfind('.') {
            Some(i) => (&file[..i], &file[i + 1..]),
            None => (file, ""),
        };
        let dir = if dir.is_empty() { " " } else { dir };
        let ext = if ext.is_empty() { " " } else { ext };
        tree.entry(ext.to_owned()).or_default().entry(dir.to_owned()).or_default().insert(name.to_owned(), src.as_path());
    }
    let mut data: Vec<(&Path, u32, u32)> = Vec::new();
    let mut offset: u64 = 0;
    let mut t = Vec::new();
    for (ext, dirs) in &tree {
        t.extend_from_slice(ext.as_bytes());
        t.push(0);
        for (dir, names) in dirs {
            t.extend_from_slice(dir.as_bytes());
            t.push(0);
            for (name, src) in names {
                let bytes = std::fs::read(src).map_err(|e| VpkError::io(src, e))?;
                let len = bytes.len() as u64;
                if offset + len > MAX_SINGLE_VPK {
                    return Err(VpkError::io(out, std::io::Error::other("the addon is larger than 4 GB: ship it as a folder")));
                }
                let crc = crc32fast::hash(&bytes);
                t.extend_from_slice(name.as_bytes());
                t.push(0);
                t.extend_from_slice(&crc.to_le_bytes());
                t.extend_from_slice(&0u16.to_le_bytes());
                t.extend_from_slice(&0x7fffu16.to_le_bytes());
                t.extend_from_slice(&(offset as u32).to_le_bytes());
                t.extend_from_slice(&(len as u32).to_le_bytes());
                t.extend_from_slice(&0xffffu16.to_le_bytes());
                data.push((src, offset as u32, len as u32));
                offset += len;
            }
            t.push(0);
        }
        t.push(0);
    }
    t.push(0);
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| VpkError::io(parent, e))?;
    }
    let f = std::fs::File::create(out).map_err(|e| VpkError::io(out, e))?;
    let mut w = std::io::BufWriter::new(f);
    let io = |e| VpkError::io(out, e);
    w.write_all(&0x55aa_1234u32.to_le_bytes()).map_err(io)?;
    w.write_all(&1u32.to_le_bytes()).map_err(io)?;
    w.write_all(&(t.len() as u32).to_le_bytes()).map_err(io)?;
    w.write_all(&t).map_err(io)?;
    for (src, _, _) in &data {
        let bytes = std::fs::read(src).map_err(|e| VpkError::io(src, e))?;
        w.write_all(&bytes).map_err(io)?;
    }
    w.flush().map_err(io)?;
    Ok(12 + t.len() as u64 + offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_vpk_reads_back() {
        let dir = std::env::temp_dir().join(format!("hp_vpk_writer_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.vmt"), b"\"LightmappedGeneric\" {}").unwrap();
        std::fs::write(dir.join("src/b.txt"), b"hello").unwrap();
        std::fs::write(dir.join("src/noext"), b"x").unwrap();
        let files = vec![
            ("materials/BS2_test/A.vmt".to_owned(), dir.join("src/a.vmt")),
            ("addoninfo.txt".to_owned(), dir.join("src/b.txt")),
            ("scripts/noext".to_owned(), dir.join("src/noext")),
        ];
        let out = dir.join("addon.vpk");
        write_vpk(&out, &files).unwrap();
        let vpk = crate::VpkArchive::open(&out).unwrap();
        assert_eq!(vpk.len(), 3);
        assert_eq!(vpk.read("materials/bs2_test/a.vmt").unwrap().unwrap(), b"\"LightmappedGeneric\" {}");
        assert_eq!(vpk.read("addoninfo.txt").unwrap().unwrap(), b"hello");
        let _ = std::fs::remove_dir_all(&dir);
    }
}