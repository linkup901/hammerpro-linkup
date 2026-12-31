//! The icons of the user's own Hammer, read at run time from the `hammer_dll.dll` on this PC. Nothing of Valve
//! is in CSEET: without a Hammer (or with one that has other pictures) the icons of CSEET are used.
//!
//! The pictures are strips in the bitmap resources of the DLL. The reader never trusts the file: every offset
//! is checked, and anything odd means "no icons".

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use hp_app::AppState;

const DLL: &str = "hammer_dll.dll";
const MAX_FILE: u64 = 64 * 1024 * 1024;
const RT_BITMAP: u32 = 2;
/// The grey that Hammer draws as the button face.
const KEY: [u8; 3] = [192, 192, 192];

/// The bitmap resources used: id, width and height of one picture, number of pictures.
const STRIPS: [(u32, usize, usize, usize); 4] =
    [(258, 40, 32, 11), (260, 16, 15, 31), (128, 16, 15, 9), (129, 16, 15, 6)];

/// Which picture belongs to a button: strip in `STRIPS` and place in it. The order is that of the toolbar
/// resources with the same ids in `hammer_dll.dll`, whose commands name each button.
fn picture(id: &str) -> Option<(usize, usize)> {
    Some(match id {
        "tool_select" => (0, 0),
        "tool_camera" => (0, 2),
        "tool_entity" => (0, 3),
        "tool_block" => (0, 4),
        "tool_texture" => (0, 5),
        "apply_current_texture" => (0, 6),
        "tool_decal" => (0, 7),
        "tool_overlay" => (0, 8),
        "tool_clip" => (0, 9),
        "tool_vertex" => (0, 10),
        "carve" => (1, 0),
        "group" => (1, 1),
        "ungroup" => (1, 2),
        "toggle_ignore_groups" => (1, 3),
        "hide_selected" => (1, 6),
        "hide_unselected" => (1, 7),
        "unhide_all" => (1, 8),
        "cut" => (1, 9),
        "copy" => (1, 10),
        "paste" => (1, 11),
        "toggle_cordon" => (1, 12),
        "tool_cordon" => (1, 13),
        "toggle_radius_culling" => (1, 14),
        "toggle_texture_lock" => (1, 17),
        "toggle_texture_scale_lock" => (1, 18),
        "toggle_disp_walkable" => (1, 22),
        "toggle_helpers" => (1, 25),
        "props_2d" => (1, 26),
        "toggle_collision_only" => (1, 28),
        "toggle_detail_preview" => (1, 29),
        "toggle_nodraw" => (1, 30),
        "new_map" => (2, 0),
        "open_map" => (2, 1),
        "save_map" => (2, 2),
        "toggle_grid" => (3, 0),
        "toggle_grid_3d" => (3, 1),
        _ => return None,
    })
}

/// A decoded bitmap, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Picture {
    width: usize,
    height: usize,
    rgb: Vec<[u8; 3]>,
}

fn bytes<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(bytes(b, at)?)))
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(bytes(b, at)?)).ok()
}

/// The sections of a PE file: address in memory, size in the file, offset in the file.
struct Pe<'a> {
    file: &'a [u8],
    sections: Vec<(usize, usize, usize)>,
    /// File offset of the resource directory.
    resources: usize,
}

impl<'a> Pe<'a> {
    fn open(file: &'a [u8]) -> Option<Self> {
        if file.get(..2)? != b"MZ" {
            return None;
        }
        let pe = u32_at(file, 0x3C)?;
        if &bytes::<4>(file, pe)? != b"PE\0\0" {
            return None;
        }
        let count = u16_at(file, pe.checked_add(6)?)?;
        let optional_size = u16_at(file, pe + 20)?;
        let optional = pe + 24;
        let directories = match u16_at(file, optional)? {
            0x10B => optional + 96,
            0x20B => optional + 112,
            _ => return None,
        };
        let table = optional + optional_size;
        let sections = (0..count)
            .map(|i| {
                let s = table + i * 40;
                Some((u32_at(file, s + 12)?, u32_at(file, s + 16)?, u32_at(file, s + 20)?))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut out = Self { file, sections, resources: 0 };
        // Entry 2 of the data directories: the resources.
        out.resources = out.offset(u32_at(file, directories + 16)?)?;
        Some(out)
    }

    fn offset(&self, address: usize) -> Option<usize> {
        self.sections.iter().find_map(|&(va, size, raw)| {
            let inside = address.checked_sub(va).filter(|d| *d < size)?;
            raw.checked_add(inside)
        })
    }

    /// The offset (with the "is a directory" bit) behind an id of a resource directory; the first one without id.
    fn entry(&self, directory: usize, id: Option<u32>) -> Option<usize> {
        let at = self.resources.checked_add(directory)?;
        let named = u16_at(self.file, at.checked_add(12)?)?;
        let ids = u16_at(self.file, at + 14)?;
        (0..named + ids).find_map(|i| {
            let e = at + 16 + i * 8;
            let found = u32_at(self.file, e)?;
            id.is_none_or(|id| usize::try_from(id).ok() == Some(found)).then(|| u32_at(self.file, e + 4)).flatten()
        })
    }

    fn resource(&self, kind: u32, id: u32) -> Option<&'a [u8]> {
        const DIRECTORY: usize = 0x8000_0000;
        let sub = |v: usize| (v & DIRECTORY != 0).then_some(v & !DIRECTORY);
        let names = sub(self.entry(0, Some(kind))?)?;
        let languages = sub(self.entry(names, Some(id))?)?;
        let leaf = self.entry(languages, None)?;
        if leaf & DIRECTORY != 0 {
            return None;
        }
        let at = self.resources.checked_add(leaf)?;
        let start = self.offset(u32_at(self.file, at)?)?;
        let size = u32_at(self.file, at.checked_add(4)?)?;
        self.file.get(start..start.checked_add(size)?)
    }
}

/// Reads an uncompressed bitmap (1, 4, 8, 24 or 32 bits) as it is stored in a resource.
fn decode(b: &[u8]) -> Option<Picture> {
    let header = u32_at(b, 0)?;
    let width = u32_at(b, 4)?;
    let height = u32_at(b, 8)?;
    let bits = u16_at(b, 14)?;
    if !(40..=124).contains(&header) || u32_at(b, 16)? != 0 {
        return None;
    }
    if !(1..=4096).contains(&width) || !(1..=1024).contains(&height) {
        return None;
    }
    let colors = match bits {
        1 | 4 | 8 => match u32_at(b, 32)? {
            0 => 1usize << bits,
            n => n.min(256),
        },
        24 | 32 => 0,
        _ => return None,
    };
    let color = |i: usize| -> Option<[u8; 3]> {
        let c: [u8; 4] = bytes(b, header + i * 4)?;
        (i < colors).then_some([c[2], c[1], c[0]])
    };
    let start = header + colors * 4;
    let stride = (width * bits).div_ceil(32) * 4;
    let mut rgb = Vec::with_capacity(width * height);
    for y in (0..height).rev() {
        let from = start + y * stride;
        let row = b.get(from..from + stride)?;
        for x in 0..width {
            rgb.push(match bits {
                24 | 32 => {
                    let p: [u8; 3] = bytes(row, x * (bits / 8))?;
                    [p[2], p[1], p[0]]
                }
                _ => {
                    let bit = x * bits;
                    let shift = 8 - bits - bit % 8;
                    color((usize::from(*row.get(bit / 8)?) >> shift) & ((1 << bits) - 1))?
                }
            });
        }
    }
    Some(Picture { width, height, rgb })
}

fn read_strips(file: &[u8]) -> Option<Vec<Picture>> {
    let pe = Pe::open(file)?;
    STRIPS
        .iter()
        .map(|&(id, w, h, count)| {
            let p = decode(pe.resource(RT_BITMAP, id)?)?;
            (p.width >= w * count && p.height == h).then_some(p)
        })
        .collect()
}

/// The picture without its grey. `lift` is for the thin black drawings on a dark theme: black becomes light.
fn image(p: &Picture, lift: bool) -> egui::ColorImage {
    let pixels = p
        .rgb
        .iter()
        .map(|&[r, g, b]| match [r, g, b] {
            KEY => egui::Color32::TRANSPARENT,
            [0, 0, 0] if lift => egui::Color32::from_rgb(0xD8, 0xDC, 0xE1),
            [0, 0, 128] if lift => egui::Color32::from_rgb(0x6C, 0x8C, 0xFF),
            _ => egui::Color32::from_rgb(r, g, b),
        })
        .collect();
    egui::ColorImage::new([p.width, p.height], pixels)
}

/// Where a Hammer of Valve can be: next to the game, or in the Source SDK Bases of the Steam libraries.
fn candidates(game_dirs: &[PathBuf], libraries: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |root: &Path| {
        let file = root.join("bin").join(DLL);
        if !out.contains(&file) {
            out.push(file);
        }
    };
    let sdks = ["Source SDK Base 2013 Singleplayer", "Source SDK Base 2013 Multiplayer"];
    for dir in game_dirs {
        for root in [Some(dir.as_path()), dir.parent()].into_iter().flatten() {
            push(root);
            if let Some(common) = root.parent() {
                sdks.iter().for_each(|s| push(&common.join(s)));
            }
        }
    }
    for lib in libraries {
        let common = lib.join("steamapps").join("common");
        for game in sdks.iter().chain(&["Half-Life 2", "GarrysMod"]) {
            push(&common.join(game));
        }
    }
    out
}

fn read_file(path: &Path) -> Option<Vec<Picture>> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_FILE {
        return None;
    }
    read_strips(&std::fs::read(path).ok()?)
}

type Found = Arc<OnceLock<Option<Vec<Picture>>>>;

#[derive(Clone)]
struct Textures {
    /// One per strip: for a light and for a dark theme.
    strips: Vec<[egui::TextureHandle; 2]>,
}

fn key(name: &str) -> egui::Id {
    egui::Id::unique(("hp_hammer_icons", name))
}

/// Reads the DLL once per session, on a thread of its own. `None` while it is being read.
fn pictures(ctx: &egui::Context, state: &AppState) -> Option<Found> {
    let known: Option<Found> = ctx.data(|d| d.get_temp(key("pictures")));
    let found = known.unwrap_or_else(|| {
        let cell = Found::default();
        ctx.data_mut(|d| d.insert_temp(key("pictures"), cell.clone()));
        if cfg!(test) {
            return cell;
        }
        let game = &state.settings.game;
        let mut dirs: Vec<PathBuf> = game.game_dirs.values().cloned().collect();
        dirs.extend(game.gmod_root.clone());
        dirs.extend(game.extra_game_dirs.iter().cloned());
        dirs.retain(|d| !d.as_os_str().is_empty());
        let (out, ctx) = (cell.clone(), ctx.clone());
        let work = move || {
            let files = candidates(&dirs, &hp_fs::detect_steam_libraries());
            let _ = out.set(files.iter().find_map(|f| read_file(f)));
            ctx.request_repaint();
        };
        if let Err(e) = std::thread::Builder::new().name("hammer-icons".into()).spawn(work) {
            log::warn!("the icons of Hammer were not read: {e}");
            let _ = cell.set(None);
        }
        cell
    });
    found.get().is_some().then_some(found)
}

fn textures(ctx: &egui::Context, state: &AppState) -> Option<Textures> {
    if let Some(t) = ctx.data(|d| d.get_temp::<Textures>(key("textures"))) {
        return Some(t);
    }
    let found = pictures(ctx, state)?;
    let strips = found.get()?.as_ref()?;
    let load = |i: usize, p: &Picture, dark: bool| {
        // The big tool pictures have a black shadow: only the small ones are drawn with thin black lines.
        let lift = dark && i > 0;
        ctx.load_texture(format!("hp_hammer_icons_{i}_{dark}"), image(p, lift), egui::TextureOptions::NEAREST)
    };
    let strips = strips.iter().enumerate().map(|(i, p)| [load(i, p, false), load(i, p, true)]).collect();
    let out = Textures { strips };
    ctx.data_mut(|d| d.insert_temp(key("textures"), out.clone()));
    Some(out)
}

/// One picture, ready to paint.
#[derive(Clone)]
pub struct HammerIcon {
    texture: egui::TextureId,
    uv: egui::Rect,
    /// In pixels.
    size: egui::Vec2,
}

impl HammerIcon {
    /// Whole screen pixels per pixel of the picture, so that it stays sharp.
    fn zoom(ppp: f32) -> f32 {
        (ppp + 0.25).floor().max(1.0)
    }

    /// Its height on the screen, in points.
    pub fn height(&self, ppp: f32) -> f32 {
        self.size.y * Self::zoom(ppp) / ppp
    }

    pub fn paint(&self, painter: &egui::Painter, center: egui::Pos2, enabled: bool) {
        self.paint_in(painter, center, egui::Vec2::INFINITY, enabled);
    }

    /// Like `paint`, made smaller where it does not fit in `room`.
    pub fn paint_in(&self, painter: &egui::Painter, center: egui::Pos2, room: egui::Vec2, enabled: bool) {
        use egui::emath::GuiRounding as _;
        let ppp = painter.pixels_per_point();
        let size = self.size * Self::zoom(ppp) / ppp;
        let size = size * (room.x / size.x).min(room.y / size.y).min(1.0);
        let min = (center - size * 0.5).round_to_pixels(ppp);
        let tint = if enabled { egui::Color32::WHITE } else { egui::Color32::from_white_alpha(70) };
        painter.image(self.texture, egui::Rect::from_min_size(min, size), self.uv, tint);
    }
}

/// The picture of a button, or `None` when it has none, when they are switched off or when no Hammer was found.
pub fn icon(ctx: &egui::Context, state: &AppState, id: &str) -> Option<HammerIcon> {
    if !state.settings.layout.use_original_icons() {
        return None;
    }
    let (strip, n) = picture(id)?;
    let t = textures(ctx, state)?;
    let handle = &t.strips.get(strip)?[usize::from(hp_app::theme::is_dark())];
    let (_, w, h, _) = STRIPS[strip];
    let whole = handle.size_vec2();
    let size = egui::vec2(w as f32, h as f32);
    let min = egui::pos2(n as f32 * size.x / whole.x, 0.0);
    let uv = egui::Rect::from_min_size(min, size / whole);
    Some(HammerIcon { texture: handle.id(), uv, size })
}

/// True once the search is over and no usable Hammer was found.
pub fn missing(ctx: &egui::Context, state: &AppState) -> bool {
    pictures(ctx, state).is_some_and(|f| matches!(f.get(), Some(None)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }

    /// A 4 bit bitmap whose picture n has colour n + 1 in its top left pixel, the rest is the grey key.
    fn bitmap(w: usize, h: usize, count: usize) -> Vec<u8> {
        let (width, stride) = (w * count, (w * count * 4).div_ceil(32) * 4);
        let mut b = vec![0u8; 40 + 16 * 4 + stride * h];
        for (at, v) in [(0, 40), (4, width as u32), (8, h as u32)] {
            put(&mut b, at, &v.to_le_bytes());
        }
        put(&mut b, 14, &4u16.to_le_bytes());
        put(&mut b, 40, &[192, 192, 192, 0]);
        for i in 1..16u8 {
            put(&mut b, 40 + usize::from(i) * 4, &[i, 0, 200, 0]);
        }
        let top = 40 + 64 + stride * (h - 1);
        for n in 0..count {
            let x = n * w;
            b[top + x / 2] |= ((n % 15) as u8 + 1) << if x.is_multiple_of(2) { 4 } else { 0 };
        }
        b
    }

    /// A small DLL with only a resource section.
    fn dll(bitmaps: &[(u32, Vec<u8>)]) -> Vec<u8> {
        const RSRC: usize = 0x200;
        const VA: usize = 0x1000;
        let n = bitmaps.len();
        let names = 24;
        let languages = names + 16 + n * 8;
        let leaves = languages + n * 24;
        let mut data = leaves + n * 16;
        let mut r = vec![0u8; data];
        let entry = |r: &mut [u8], dir: usize, i: usize, id: u32, to: usize, sub: bool| {
            put(r, dir + 16 + i * 8, &id.to_le_bytes());
            put(r, dir + 20 + i * 8, &(to as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
        };
        put(&mut r, 14, &1u16.to_le_bytes());
        entry(&mut r, 0, 0, RT_BITMAP, names, true);
        put(&mut r, names + 14, &(n as u16).to_le_bytes());
        for (i, (id, b)) in bitmaps.iter().enumerate() {
            entry(&mut r, names, i, *id, languages + i * 24, true);
            put(&mut r, languages + i * 24 + 14, &1u16.to_le_bytes());
            entry(&mut r, languages + i * 24, 0, 1033, leaves + i * 16, false);
            put(&mut r, leaves + i * 16, &((VA + data) as u32).to_le_bytes());
            put(&mut r, leaves + i * 16 + 4, &(b.len() as u32).to_le_bytes());
            r.extend_from_slice(b);
            data += b.len();
        }
        let mut f = vec![0u8; RSRC];
        put(&mut f, 0, b"MZ");
        put(&mut f, 0x3C, &0x40u32.to_le_bytes());
        put(&mut f, 0x40, b"PE\0\0");
        put(&mut f, 0x46, &1u16.to_le_bytes());
        put(&mut f, 0x54, &224u16.to_le_bytes());
        put(&mut f, 0x58, &0x10Bu16.to_le_bytes());
        put(&mut f, 0x58 + 96 + 16, &(VA as u32).to_le_bytes());
        let s = 0x58 + 224;
        for (at, v) in [(8, r.len()), (12, VA), (16, r.len()), (20, RSRC)] {
            put(&mut f, s + at, &(v as u32).to_le_bytes());
        }
        f.extend(r);
        f
    }

    fn sample() -> Vec<u8> {
        dll(&STRIPS.map(|(id, w, h, count)| (id, bitmap(w, h, count))))
    }

    #[test]
    fn reads_the_strips_of_a_dll() {
        let strips = read_strips(&sample()).expect("strips");
        assert_eq!(strips.len(), STRIPS.len());
        for (p, (_, w, h, count)) in strips.iter().zip(STRIPS) {
            assert_eq!((p.width, p.height), (w * count, h));
            for n in 0..count {
                assert_eq!(p.rgb[n * w], [200, 0, (n % 15) as u8 + 1], "the first pixel of picture {n}");
                assert_eq!(p.rgb[n * w + 1], KEY);
            }
        }
        let img = image(&strips[1], false);
        assert_eq!(img.pixels[1], egui::Color32::TRANSPARENT);
        assert_eq!(img.pixels[0], egui::Color32::from_rgb(200, 0, 1));
    }

    #[test]
    fn a_damaged_file_gives_no_icons_and_no_panic() {
        let good = sample();
        assert!(read_strips(&[]).is_none() && read_strips(b"MZ").is_none());
        for cut in (0..good.len()).step_by(7) {
            let _ = read_strips(&good[..cut]);
        }
        for at in 0..0x400.min(good.len()) {
            for v in [0u8, 0x7F, 0xFF] {
                let mut bad = good.clone();
                bad[at] = v;
                let _ = read_strips(&bad);
                bad[at..at + 4].fill(v);
                let _ = read_strips(&bad);
            }
        }
        assert!(read_strips(&dll(&[(258, bitmap(40, 32, 11))])).is_none(), "strips are missing");
        assert!(read_strips(&dll(&STRIPS.map(|(id, w, h, _)| (id, bitmap(w, h, 2))))).is_none(), "too short");
    }

    #[test]
    fn every_picture_exists_and_belongs_to_a_named_button() {
        let mut seen = std::collections::HashSet::new();
        for i in crate::icon_names::ICONS {
            if let Some((strip, n)) = picture(i.id) {
                assert!(n < STRIPS[strip].3, "{}", i.id);
                assert!(seen.insert((strip, n)), "{} shares a picture", i.id);
            }
        }
        assert_eq!(seen.len(), 36, "all pictures are used by a button with a name");
    }

    #[test]
    fn looks_next_to_the_game_and_in_the_steam_libraries() {
        let game = Path::new("lib").join("steamapps").join("common").join("Half-Life 2").join("hl2");
        let sdk =
            |lib: &str| Path::new(lib).join("steamapps/common/Source SDK Base 2013 Singleplayer").join("bin").join(DLL);
        let c = candidates(&[game], &[PathBuf::from("other")]);
        assert!(c.contains(&sdk("lib")) && c.contains(&sdk("other")), "{c:?}");
        assert!(read_file(Path::new("nothing/here.dll")).is_none());
    }

    #[test]
    fn sharp_at_every_scale() {
        assert_eq!([1.0, 1.25, 1.5, 1.75, 2.0].map(HammerIcon::zoom), [1.0, 1.0, 1.0, 2.0, 2.0]);
    }
}
