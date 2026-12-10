//! CSEET: baked lighting read from a compiled BSP (ported from the Map Audit Tool's lightmap top-down and
//! tonemap reports, made generic): per-face lightmap size, styles, bump pages and brightness, the luminance
//! spread of the map, and a top-down image of lightmap brightness or density. Read-only.

use crate::{Bsp, BspError, Result, lump};

const FACE_SIZE: usize = 56;
const TEXINFO_SIZE: usize = 72;
const PLANE_SIZE: usize = 20;
const LUMP_VERTEXES: usize = 3;
const LUMP_TEXINFO: usize = 6;
const LUMP_EDGES: usize = 12;
const LUMP_SURFEDGES: usize = 13;
/// texinfo flag: the face has bumped lightmaps (4 pages per style).
pub const SURF_BUMPLIGHT: i32 = 0x800;
/// texinfo flag: the face gets no lightmap.
pub const SURF_NOLIGHT: i32 = 0x400;
/// Bytes of one luxel (ColorRGBExp32).
pub const LUXEL_BYTES: u64 = 4;
/// Most luxel luminances kept for the percentiles (evenly sampled above this).
const MAX_SAMPLES: usize = 2_000_000;

/// One face of the compiled map that has a lightmap.
#[derive(Clone, Debug, PartialEq)]
pub struct LitFace {
    pub index: usize,
    /// Light styles of the face (255 = unused slot).
    pub styles: [u8; 4],
    pub light_offset: i32,
    /// Lightmap size in luxels (width, height).
    pub dims: [u32; 2],
    pub bumped: bool,
    pub displacement: bool,
    /// Outward normal.
    pub normal: [f32; 3],
    /// Polygon (base quad for displacements).
    pub points: Vec<[f32; 3]>,
    pub area: f32,
    /// Mean luminance of the first style's first page (linear, 1.0 = white), when the data is there.
    pub luminance: Option<f32>,
}

impl LitFace {
    pub fn style_count(&self) -> u64 {
        self.styles.iter().filter(|s| **s != 255).count().max(1) as u64
    }
    /// Luxels of one page of one style.
    pub fn luxels(&self) -> u64 {
        u64::from(self.dims[0]) * u64::from(self.dims[1])
    }
    /// Bytes the face takes in the lighting lump (every style and bump page).
    pub fn bytes(&self) -> u64 {
        self.luxels() * self.style_count() * if self.bumped { 4 } else { 1 } * LUXEL_BYTES
    }
    /// World units per luxel (the effective lightmap scale), from the area and the luxel count.
    pub fn effective_scale(&self) -> f32 {
        if self.luxels() == 0 { 0.0 } else { (self.area / self.luxels() as f32).max(0.0).sqrt() }
    }
    pub fn center_z(&self) -> f32 {
        if self.points.is_empty() { 0.0 } else { self.points.iter().map(|p| p[2]).sum::<f32>() / self.points.len() as f32 }
    }
}

/// The lighting facts of a compiled map.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightingFacts {
    /// True when the HDR lumps were read.
    pub hdr: bool,
    pub faces: Vec<LitFace>,
    /// Size of the LDR and HDR lighting lumps (bytes).
    pub ldr_bytes: u64,
    pub hdr_bytes: u64,
    /// Luminance of the first-style luxels (sampled when there are very many).
    pub samples: Vec<f32>,
}

fn rd_u16(b: &[u8], o: usize) -> u16 {
    b.get(o..o + 2).map_or(0, |s| u16::from_le_bytes([s[0], s[1]]))
}
fn rd_i16(b: &[u8], o: usize) -> i16 {
    rd_u16(b, o) as i16
}
fn rd_i32(b: &[u8], o: usize) -> i32 {
    b.get(o..o + 4).map_or(0, |s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn rd_f32(b: &[u8], o: usize) -> f32 {
    f32::from_bits(rd_i32(b, o) as u32)
}

/// Linear luminance of one ColorRGBExp32 luxel (1.0 = white).
pub fn luxel_luminance(px: &[u8]) -> f32 {
    if px.len() < 4 {
        return 0.0;
    }
    let e = (px[3] as i8) as i32;
    let l = 0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2]);
    l * 2f32.powi(e) / 255.0
}

impl LightingFacts {
    /// Reads the faces and lightmaps of `bsp`. `hdr` asks for the HDR lumps (the LDR ones are used when the
    /// map has no HDR lighting).
    pub fn read(bsp: &Bsp, hdr: bool) -> Result<Self> {
        let ldr_bytes = bsp.lump_info(lump::LIGHTING)?.len as u64;
        let hdr_bytes = bsp.lump_info(lump::LIGHTING_HDR)?.len as u64;
        let use_hdr = hdr && hdr_bytes > 0;
        let faces_raw = if use_hdr && bsp.lump_info(lump::FACES_HDR)?.len > 0 {
            bsp.lump(lump::FACES_HDR)?
        } else {
            bsp.lump(lump::FACES)?
        };
        let light = bsp.lump(if use_hdr { lump::LIGHTING_HDR } else { lump::LIGHTING })?;
        let planes = bsp.lump(lump::PLANES)?;
        let verts = bsp.lump(LUMP_VERTEXES)?;
        let texinfo = bsp.lump(LUMP_TEXINFO)?;
        let edges = bsp.lump(LUMP_EDGES)?;
        let surfedges = bsp.lump(LUMP_SURFEDGES)?;
        if faces_raw.len() % FACE_SIZE != 0 {
            return Err(BspError::Corrupt("faces lump size is not a multiple of 56".into()));
        }
        let nverts = verts.len() / 12;
        let vert = |i: usize| -> Option<[f32; 3]> {
            (i < nverts).then(|| [rd_f32(&verts, i * 12), rd_f32(&verts, i * 12 + 4), rd_f32(&verts, i * 12 + 8)])
        };
        let total_luxels: u64 = faces_raw
            .chunks_exact(FACE_SIZE)
            .filter(|f| rd_i32(f, 20) >= 0)
            .map(|f| u64::from(rd_i32(f, 36).max(0) as u32 + 1) * u64::from(rd_i32(f, 40).max(0) as u32 + 1))
            .sum();
        let stride = (total_luxels as usize).div_ceil(MAX_SAMPLES).max(1);
        let mut samples = Vec::new();
        let mut out = Vec::new();
        for (index, f) in faces_raw.chunks_exact(FACE_SIZE).enumerate() {
            let light_offset = rd_i32(f, 20);
            let ti = rd_i16(f, 10);
            if light_offset < 0 || ti < 0 {
                continue;
            }
            let flags = rd_i32(&texinfo, ti as usize * TEXINFO_SIZE + 64);
            if flags & SURF_NOLIGHT != 0 {
                continue;
            }
            let dims = [rd_i32(f, 36).max(0) as u32 + 1, rd_i32(f, 40).max(0) as u32 + 1];
            let pn = rd_u16(f, 0) as usize * PLANE_SIZE;
            let sign = if f[2] != 0 { -1.0 } else { 1.0 };
            let normal = [rd_f32(&planes, pn) * sign, rd_f32(&planes, pn + 4) * sign, rd_f32(&planes, pn + 8) * sign];
            let first = rd_i32(f, 4).max(0) as usize;
            let n = rd_i16(f, 8).max(0) as usize;
            let mut points = Vec::with_capacity(n);
            for k in first..first + n {
                let se = rd_i32(&surfedges, k * 4);
                let e = se.unsigned_abs() as usize * 4;
                let v = if se >= 0 { rd_u16(&edges, e) } else { rd_u16(&edges, e + 2) };
                if let Some(p) = vert(v as usize) {
                    points.push(p);
                }
            }
            let mut styles = [255u8; 4];
            styles.copy_from_slice(&f[16..20]);
            let face = LitFace {
                index,
                styles,
                light_offset,
                dims,
                bumped: flags & SURF_BUMPLIGHT != 0,
                displacement: rd_i16(f, 12) >= 0,
                normal,
                points,
                area: rd_f32(f, 24),
                luminance: None,
            };
            let start = light_offset as usize;
            let count = face.luxels() as usize;
            let page = light.get(start..start + count * 4);
            let face = match page {
                Some(px) if count > 0 => {
                    let mut sum = 0.0f64;
                    for (i, p) in px.chunks_exact(4).enumerate() {
                        let l = luxel_luminance(p);
                        sum += f64::from(l);
                        if i % stride == 0 {
                            samples.push(l);
                        }
                    }
                    LitFace { luminance: Some((sum / count as f64) as f32), ..face }
                }
                _ => face,
            };
            out.push(face);
        }
        Ok(Self { hdr: use_hdr, faces: out, ldr_bytes, hdr_bytes, samples })
    }

    /// Bytes of the lighting lump that was read.
    pub fn lighting_bytes(&self) -> u64 {
        if self.hdr { self.hdr_bytes } else { self.ldr_bytes }
    }
    /// Sum of the faces' lightmap bytes (every style and bump page).
    pub fn face_bytes(&self) -> u64 {
        self.faces.iter().map(LitFace::bytes).sum()
    }
    pub fn luxels(&self) -> u64 {
        self.faces.iter().map(LitFace::luxels).sum()
    }
    /// The given percentiles (0..=100) of the luxel luminance.
    pub fn percentiles(&self, qs: &[f32]) -> Vec<f32> {
        let mut v: Vec<f32> = self.samples.iter().copied().filter(|x| x.is_finite()).collect();
        if v.is_empty() {
            return vec![0.0; qs.len()];
        }
        v.sort_by(f32::total_cmp);
        qs.iter()
            .map(|q| {
                let i = ((q.clamp(0.0, 100.0) / 100.0) * (v.len() - 1) as f32).round() as usize;
                v[i.min(v.len() - 1)]
            })
            .collect()
    }
}

/// What the top-down image shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TopdownMode {
    /// Mean baked brightness of each upward face (log tonemapped, warm palette).
    #[default]
    Brightness,
    /// Lightmap density: units per luxel (red = fine, blue = coarse).
    Density,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TopdownOptions {
    pub mode: TopdownMode,
    /// Longest side of the image (pixels).
    pub size: u32,
    /// Faces whose centre is below/above these heights are left out (3D skybox, ceilings...).
    pub z_min: Option<f32>,
    pub z_max: Option<f32>,
    /// Least upward normal z of a drawn face.
    pub min_normal_z: f32,
}

impl Default for TopdownOptions {
    fn default() -> Self {
        Self { mode: TopdownMode::Brightness, size: 1024, z_min: None, z_max: None, min_normal_z: 0.6 }
    }
}

/// A top-down picture: RGB8 rows, top row = largest y.
#[derive(Clone, Debug, PartialEq)]
pub struct Topdown {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
    pub faces: usize,
    /// World bounds drawn: [min x, min y], [max x, max y].
    pub bounds: [[f32; 2]; 2],
}

const BACKGROUND: [u8; 3] = [12, 12, 16];

fn warm(t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [(255.0 * (t * 1.4).min(1.0)) as u8, (255.0 * t.powf(1.3)) as u8, (255.0 * t.powi(3)) as u8]
}

/// Density colour for an effective scale (units per luxel): 2 or finer red, 4 orange, 8 yellow, 16 green,
/// 32 cyan, 64 blue, 128 or coarser violet.
pub fn density_color(scale: f32) -> [u8; 3] {
    const STOPS: [[u8; 3]; 7] =
        [[230, 40, 40], [245, 140, 30], [240, 220, 40], [70, 200, 80], [50, 200, 220], [50, 90, 230], [140, 70, 200]];
    let t = (scale.max(1e-3).log2() - 1.0).clamp(0.0, 6.0);
    let i = (t.floor() as usize).min(5);
    let f = t - i as f32;
    let (a, b) = (STOPS[i], STOPS[i + 1]);
    [0, 1, 2].map(|k| (f32::from(a[k]) + (f32::from(b[k]) - f32::from(a[k])) * f).round() as u8)
}

/// Draws the upward faces of `facts` from above, highest face on top.
pub fn topdown(facts: &LightingFacts, opts: &TopdownOptions) -> Option<Topdown> {
    let mut faces: Vec<&LitFace> = facts
        .faces
        .iter()
        .filter(|f| f.points.len() >= 3 && f.normal[2] >= opts.min_normal_z)
        .filter(|f| opts.z_min.is_none_or(|z| f.center_z() >= z) && opts.z_max.is_none_or(|z| f.center_z() <= z))
        .collect();
    if faces.is_empty() {
        return None;
    }
    faces.sort_by(|a, b| a.center_z().total_cmp(&b.center_z()));
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in faces.iter().flat_map(|f| f.points.iter()) {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.0);
    let size = opts.size.clamp(16, 8192) as f32;
    let s = (size - 1.0) / span;
    let width = (((hi[0] - lo[0]) * s) as u32 + 1).max(1);
    let height = (((hi[1] - lo[1]) * s) as u32 + 1).max(1);
    let reference = {
        let mut v: Vec<f32> = faces.iter().filter_map(|f| f.luminance).filter(|l| *l > 0.0).collect();
        v.sort_by(f32::total_cmp);
        v.get(((v.len() as f32 * 0.95) as usize).min(v.len().saturating_sub(1))).copied().unwrap_or(1.0).max(1e-4)
    };
    let mut rgb = vec![0u8; (width * height * 3) as usize];
    for px in rgb.chunks_exact_mut(3) {
        px.copy_from_slice(&BACKGROUND);
    }
    for f in &faces {
        let color = match opts.mode {
            TopdownMode::Brightness => {
                let v = f.luminance.unwrap_or(0.0).max(0.0);
                warm(v.ln_1p() / reference.ln_1p())
            }
            TopdownMode::Density => density_color(f.effective_scale()),
        };
        let poly: Vec<(f32, f32)> = f.points.iter().map(|p| ((p[0] - lo[0]) * s, (hi[1] - p[1]) * s)).collect();
        fill_polygon(&poly, width, height, |x, y| {
            let i = ((y * width + x) * 3) as usize;
            rgb[i..i + 3].copy_from_slice(&color);
        });
    }
    Some(Topdown { width, height, rgb, faces: faces.len(), bounds: [lo, hi] })
}

/// Even-odd scanline fill at pixel centres; always paints at least the pixel of the first vertex so tiny
/// faces stay visible.
fn fill_polygon(poly: &[(f32, f32)], w: u32, h: u32, mut put: impl FnMut(u32, u32)) {
    let (ymin, ymax) = poly.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), p| (a.min(p.1), b.max(p.1)));
    let y0 = ymin.floor().max(0.0) as u32;
    let y1 = (ymax.ceil() as u32).min(h.saturating_sub(1));
    let mut painted = false;
    let mut xs: Vec<f32> = Vec::new();
    for y in y0..=y1 {
        let cy = y as f32 + 0.5;
        xs.clear();
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            if (a.1 <= cy) != (b.1 <= cy) {
                xs.push(a.0 + (cy - a.1) / (b.1 - a.1) * (b.0 - a.0));
            }
        }
        xs.sort_by(f32::total_cmp);
        for pair in xs.chunks_exact(2) {
            let xa = (pair[0] - 0.5).ceil().max(0.0) as u32;
            let xb = (pair[1] - 0.5).floor();
            if xb < 0.0 {
                continue;
            }
            for x in xa..=(xb as u32).min(w.saturating_sub(1)) {
                put(x, y);
                painted = true;
            }
        }
    }
    if !painted && let Some(p) = poly.first() {
        let (x, y) = (p.0.max(0.0) as u32, p.1.max(0.0) as u32);
        if x < w && y < h {
            put(x, y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map with one 128x128 floor (lightmap 9x9, one style, flat) at z=0 and one bumped wall.
    pub(crate) fn sample() -> Vec<u8> {
        let mut verts = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [128.0, 0.0, 0.0], [128.0, 128.0, 0.0], [0.0, 128.0, 0.0]] {
            for c in p {
                verts.extend_from_slice(&c.to_le_bytes());
            }
        }
        let mut edges = Vec::new();
        for (a, b) in [(0u16, 0u16), (0, 1), (1, 2), (2, 3), (3, 0)] {
            edges.extend_from_slice(&a.to_le_bytes());
            edges.extend_from_slice(&b.to_le_bytes());
        }
        let mut surf = Vec::new();
        for e in [1i32, 2, 3, 4] {
            surf.extend_from_slice(&e.to_le_bytes());
        }
        let mut planes = Vec::new();
        for (n, d) in [([0.0f32, 0.0, 1.0], 0.0f32), ([1.0, 0.0, 0.0], 0.0)] {
            for c in n {
                planes.extend_from_slice(&c.to_le_bytes());
            }
            planes.extend_from_slice(&d.to_le_bytes());
            planes.extend_from_slice(&0i32.to_le_bytes());
        }
        let mut texinfo = vec![0u8; 72 * 2];
        texinfo[72 + 64..72 + 68].copy_from_slice(&SURF_BUMPLIGHT.to_le_bytes());
        let face = |plane: u16, ti: i16, ofs: i32, w: i32, h: i32, area: f32| {
            let mut f = vec![0u8; 56];
            f[0..2].copy_from_slice(&plane.to_le_bytes());
            f[4..8].copy_from_slice(&0i32.to_le_bytes());
            f[8..10].copy_from_slice(&4i16.to_le_bytes());
            f[10..12].copy_from_slice(&ti.to_le_bytes());
            f[12..14].copy_from_slice(&(-1i16).to_le_bytes());
            f[16..20].copy_from_slice(&[0, 255, 255, 255]);
            f[20..24].copy_from_slice(&ofs.to_le_bytes());
            f[24..28].copy_from_slice(&area.to_le_bytes());
            f[36..40].copy_from_slice(&(w - 1).to_le_bytes());
            f[40..44].copy_from_slice(&(h - 1).to_le_bytes());
            f
        };
        let mut faces = face(0, 0, 0, 9, 9, 128.0 * 128.0);
        faces.extend(face(1, 1, 81 * 4, 2, 2, 256.0));
        let mut light = Vec::new();
        for _ in 0..81 {
            light.extend_from_slice(&[255, 255, 255, 0]);
        }
        for _ in 0..16 {
            light.extend_from_slice(&[128, 128, 128, 0xFF]);
        }
        crate::synthetic_bsp(
            20,
            &[
                (lump::PLANES, planes),
                (LUMP_VERTEXES, verts),
                (LUMP_TEXINFO, texinfo),
                (lump::FACES, faces),
                (lump::LIGHTING, light),
                (LUMP_EDGES, edges),
                (LUMP_SURFEDGES, surf),
            ],
        )
    }

    #[test]
    fn reads_faces_bytes_and_brightness() {
        let bsp = Bsp::from_vec(sample()).expect("bsp");
        let f = LightingFacts::read(&bsp, true).expect("facts");
        assert!(!f.hdr, "no HDR lump: LDR used");
        assert_eq!(f.faces.len(), 2);
        let floor = &f.faces[0];
        assert_eq!((floor.dims, floor.bumped, floor.style_count()), ([9, 9], false, 1));
        assert_eq!(floor.bytes(), 81 * 4);
        assert!((floor.luminance.unwrap() - 1.0).abs() < 1e-3);
        assert!((floor.effective_scale() - 128.0 / 9.0).abs() < 0.01);
        let wall = &f.faces[1];
        assert!(wall.bumped);
        assert_eq!(wall.bytes(), 4 * 4 * 4);
        assert_eq!(f.face_bytes(), f.ldr_bytes);
        let p = f.percentiles(&[0.0, 50.0, 100.0]);
        assert!(p[0] < 0.3 && (p[2] - 1.0).abs() < 1e-3, "{p:?}");
        assert!((luxel_luminance(&[255, 255, 255, 1]) - 2.0).abs() < 1e-3);
    }

    #[test]
    fn topdown_draws_the_floor_only() {
        let bsp = Bsp::from_vec(sample()).expect("bsp");
        let f = LightingFacts::read(&bsp, false).expect("facts");
        let t = topdown(&f, &TopdownOptions { size: 64, ..TopdownOptions::default() }).expect("image");
        assert_eq!((t.width, t.height, t.faces), (64, 64, 1));
        let mid = ((32 * t.width + 32) * 3) as usize;
        assert_eq!(&t.rgb[mid..mid + 3], &warm(1.0));
        let d = topdown(&f, &TopdownOptions { size: 64, mode: TopdownMode::Density, ..TopdownOptions::default() })
            .expect("density");
        assert_eq!(&d.rgb[mid..mid + 3], &density_color(128.0 / 9.0));
        assert!(topdown(&f, &TopdownOptions { z_min: Some(10.0), ..TopdownOptions::default() }).is_none());
        assert_eq!(density_color(16.0), [70, 200, 80]);
    }
}
