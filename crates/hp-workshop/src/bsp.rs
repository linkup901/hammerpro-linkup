//! Reads only what the audit needs from a BSP: version, entities, material names, static prop version and
//! model names, and the names of files packed in the pakfile lump. Large maps are read with seeks.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub type Entity = Vec<(String, String)>;

#[derive(Clone, Debug, Default)]
pub struct BspInfo {
    pub version: i32,
    pub size: u64,
    pub entities: Vec<Entity>,
    pub materials: Vec<String>,
    pub sprp_version: Option<u16>,
    pub static_models: Vec<String>,
    /// (lower-case path, uncompressed size)
    pub packed: Vec<(String, u64)>,
    pub compressed_lumps: bool,
}

impl BspInfo {
    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.entities.iter().filter_map(|e| value(e, "classname"))
    }
}

pub fn value<'a>(e: &'a Entity, key: &str) -> Option<&'a str> {
    e.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
}

const MAX_LUMP: u64 = 512 << 20;

fn read_at(f: &mut File, ofs: u64, len: u64) -> std::io::Result<Vec<u8>> {
    if len > MAX_LUMP {
        return Err(std::io::Error::other("lump too large"));
    }
    f.seek(SeekFrom::Start(ofs))?;
    let mut buf = vec![0u8; len as usize];
    f.read_exact(&mut buf)?;
    Ok(buf)
}

fn i32_at(b: &[u8], o: usize) -> i32 {
    b.get(o..o + 4).map_or(0, |s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    i32_at(b, o) as u32
}
fn u16_at(b: &[u8], o: usize) -> u16 {
    b.get(o..o + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}

pub fn read_bsp(path: &Path) -> std::io::Result<BspInfo> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut head = vec![0u8; 8 + 64 * 16];
    f.read_exact(&mut head)?;
    if &head[0..4] != b"VBSP" {
        return Err(std::io::Error::other("not a VBSP file"));
    }
    let version = i32_at(&head, 4);
    let lump = |i: usize| -> (u64, u64, u32) {
        let o = 8 + i * 16;
        let (ofs, len) = if version == 21 && i32_at(&head, o) < 64 && i32_at(&head, o + 4) >= 8 + 64 * 16 {
            (u32_at(&head, o + 4), u32_at(&head, o + 8))
        } else {
            (u32_at(&head, o), u32_at(&head, o + 4))
        };
        (u64::from(ofs), u64::from(len), u32_at(&head, o + 12))
    };
    let mut info = BspInfo { version, size, ..Default::default() };
    let (eo, el, ec) = lump(0);
    if ec != 0 {
        info.compressed_lumps = true;
    } else if el > 0 && eo + el <= size {
        let raw = read_at(&mut f, eo, el)?;
        info.entities = parse_entities(&String::from_utf8_lossy(&raw));
    }
    let (so, sl, sc) = lump(43);
    if sc == 0 && sl > 0 && so + sl <= size {
        let raw = read_at(&mut f, so, sl)?;
        let mut names: Vec<String> = raw
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).replace('\\', "/").to_ascii_lowercase())
            .collect();
        names.sort();
        names.dedup();
        info.materials = names;
    }
    let (go, gl, _) = lump(35);
    if gl >= 4 && go + gl <= size {
        let raw = read_at(&mut f, go, gl)?;
        let count = i32_at(&raw, 0).max(0) as usize;
        for i in 0..count.min(64) {
            let o = 4 + i * 16;
            if u32_at(&raw, o) == u32::from_be_bytes(*b"sprp") {
                let ver = u16_at(&raw, o + 6);
                let ofs = u64::from(u32_at(&raw, o + 8));
                let len = u64::from(u32_at(&raw, o + 12));
                info.sprp_version = Some(ver);
                let flags = u16_at(&raw, o + 4);
                if flags & 1 == 0 && len >= 4 && ofs + len <= size {
                    let sp = read_at(&mut f, ofs, len.min(4 + 128 * 65536))?;
                    let n = i32_at(&sp, 0).max(0) as usize;
                    for k in 0..n {
                        let s = 4 + k * 128;
                        let Some(name) = sp.get(s..s + 128) else { break };
                        let end = name.iter().position(|b| *b == 0).unwrap_or(128);
                        info.static_models.push(String::from_utf8_lossy(&name[..end]).replace('\\', "/").to_ascii_lowercase());
                    }
                }
            }
        }
    }
    let (po, pl, _) = lump(40);
    if pl > 22 && po + pl <= size {
        info.packed = zip_names(&mut f, po, pl)?;
    }
    Ok(info)
}

/// Lists a ZIP's central directory without reading the file data.
fn zip_names(f: &mut File, ofs: u64, len: u64) -> std::io::Result<Vec<(String, u64)>> {
    let tail_len = len.min(65_557);
    let tail = read_at(f, ofs + len - tail_len, tail_len)?;
    let Some(e) = (0..tail.len().saturating_sub(21)).rev().find(|&i| u32_at(&tail, i) == 0x0605_4b50) else {
        return Ok(Vec::new());
    };
    let cd_size = u64::from(u32_at(&tail, e + 12));
    let cd_ofs = u64::from(u32_at(&tail, e + 16));
    if cd_ofs + cd_size > len {
        return Ok(Vec::new());
    }
    let cd = read_at(f, ofs + cd_ofs, cd_size)?;
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 46 <= cd.len() && u32_at(&cd, i) == 0x0201_4b50 {
        let usize_ = u64::from(u32_at(&cd, i + 24));
        let n = usize::from(u16_at(&cd, i + 28));
        let x = usize::from(u16_at(&cd, i + 30));
        let c = usize::from(u16_at(&cd, i + 32));
        if let Some(name) = cd.get(i + 46..i + 46 + n) {
            out.push((String::from_utf8_lossy(name).replace('\\', "/").to_ascii_lowercase(), usize_));
        }
        i += 46 + n + x + c;
    }
    Ok(out)
}

/// Parses an entity lump (or any `{ "key" "value" }` list).
pub fn parse_entities(text: &str) -> Vec<Entity> {
    let mut out = Vec::new();
    let mut cur: Option<Entity> = None;
    let mut strings: Vec<String> = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                cur = Some(Vec::new());
                strings.clear();
            }
            '}' => {
                if let Some(e) = cur.take() {
                    out.push(e);
                }
                strings.clear();
            }
            '"' => {
                let s: String = chars.by_ref().take_while(|c| *c != '"').collect();
                strings.push(s);
                if strings.len() == 2 {
                    let v = strings.pop().unwrap_or_default();
                    let k = strings.pop().unwrap_or_default();
                    if let Some(e) = cur.as_mut() {
                        e.push((k, v));
                    }
                }
            }
            _ => {}
        }
    }
    out
}