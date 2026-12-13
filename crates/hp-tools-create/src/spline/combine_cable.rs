//! Combine cable: a thick cable mesh compiled into one prop_static per cable.
//!
//! The maths are a port of a Python cable generator (floor routing with a rounded floor wave, lift over
//! earlier floor cables, air routing with filleted corners and sag, and an 8-sided tube with end caps).
//! The unit tests compare this port with golden data written by the Python reference.

use glam::DVec3;

/// Visgroup that receives every compiled Combine cable.
pub const VISGROUP: &str = "Combine cables";
/// Folder (under models/) of the compiled cable models.
pub const MODEL_FOLDER: &str = "hammerpro/cables";
/// The generated dark rubber material (packed with each model).
pub const DEFAULT_MATERIAL: &str = "hammerpro/cables/rubber";
/// Most points a routed cable may have.
pub const MAX_PATH_POINTS: usize = 20_000;
/// Rubber colour of the generated texture (sRGB).
pub const RUBBER_RGB: [u8; 3] = [34, 38, 44];

/// Where the cable runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Surface {
    /// On the floor: a socket drop at each end, a gentle lateral wave in between.
    #[default]
    Floor,
    /// In the air: straight runs with filleted corners and sag on level runs.
    Air,
}

impl Surface {
    pub const ALL: &'static [Surface] = &[Surface::Floor, Surface::Air];

    pub fn name(self) -> &'static str {
        match self {
            Surface::Floor => "floor",
            Surface::Air => "air",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "floor" | "ground" => Some(Surface::Floor),
            "air" | "ceiling" | "wall" | "hanging" => Some(Surface::Air),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CableError(pub String);

impl std::fmt::Display for CableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn err<T>(s: impl Into<String>) -> Result<T, CableError> {
    Err(CableError(s.into()))
}

fn linspace(a: f64, b: f64, n: usize) -> Vec<f64> {
    match n {
        0 => Vec::new(),
        1 => vec![a],
        _ => {
            let step = (b - a) / (n - 1) as f64;
            (0..n).map(|i| if i == n - 1 { b } else { a + step * i as f64 }).collect()
        }
    }
}

fn cubic(a: DVec3, b: DVec3, c: DVec3, d: DVec3) -> Vec<DVec3> {
    linspace(0.0, 1.0, 25)
        .into_iter()
        .map(|t| {
            let u = 1.0 - t;
            u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
        })
        .collect()
}

/// The result of floor routing: the path and the wave amplitude that was used.
#[derive(Clone, Debug, PartialEq)]
pub struct FloorRoute {
    pub points: Vec<DVec3>,
    pub wave: f64,
}

/// Floor route through guides given relative to the floor (z = height above the floor).
///
/// Guides: socket, socket exit, two or more floor points, socket exit, socket. The floor points get a
/// bounded lateral wave and are smoothed; each end drops from its socket along a cubic with a horizontal
/// tangent into the floor. A wave that would put the cable under the floor falls back to 7, then 0.
pub fn rounded_floor(guides: &[DVec3], radius: f64, wave: f64) -> Result<FloorRoute, CableError> {
    if guides.len() < 6 {
        return err("a floor cable needs at least 6 points: socket, exit, two floor points, exit, socket");
    }
    let floor = &guides[2..guides.len() - 2];
    for amplitude in [wave, 7.0, 0.0] {
        let mut curve = vec![floor[0]];
        for w in floor.windows(2) {
            let (a, b) = (w[0], w[1]);
            let dir = b - a;
            let length = dir.length();
            if length < 1e-9 {
                return err("two floor points of the cable are at the same place");
            }
            let normal = DVec3::new(-dir.y, dir.x, 0.0) / length;
            let count = ((length / 8.0).ceil() as usize).max(4);
            if curve.len() + count > MAX_PATH_POINTS {
                return err("the cable is too long");
            }
            for i in 1..=count {
                let t = i as f64 / count as f64;
                let s = (std::f64::consts::PI * t).sin();
                curve.push(a * (1.0 - t) + b * t + normal * amplitude * s * s);
            }
        }
        for _ in 0..18 {
            let old = curve.clone();
            for i in 1..curve.len() - 1 {
                curve[i] = old[i] * 0.5 + (old[i - 1] + old[i + 1]) * 0.25;
            }
        }
        let n = curve.len();
        let (first, last) = (curve[0], curve[n - 1]);
        let start = cubic(guides[0], guides[1], first - (curve[1] - first) * 5.0, first);
        let gl = guides.len();
        let end = cubic(last, last + (last - curve[n - 2]) * 5.0, guides[gl - 2], guides[gl - 1]);
        let mut p = Vec::with_capacity(start.len() + n + end.len());
        p.extend_from_slice(&start[..start.len() - 1]);
        p.extend_from_slice(&curve);
        p.extend_from_slice(&end[1..]);
        if p.iter().map(|q| q.z).fold(f64::INFINITY, f64::min) < radius - 1e-5 {
            continue;
        }
        return Ok(FloorRoute { points: p, wave: amplitude });
    }
    err("the floor cable dips under the floor: raise the floor points to the cable radius above the floor")
}

/// Resamples a polyline at even spacing along its length (numpy interp of each axis).
pub fn dense(p: &[DVec3], spacing: f64) -> Vec<DVec3> {
    if p.len() < 2 {
        return p.to_vec();
    }
    let mut s = Vec::with_capacity(p.len());
    s.push(0.0);
    for w in p.windows(2) {
        s.push(s.last().unwrap() + w[0].distance(w[1]));
    }
    let total = *s.last().unwrap();
    let n = (((total / spacing).ceil() as usize) + 1).max(2).min(MAX_PATH_POINTS * 8);
    linspace(0.0, total, n)
        .into_iter()
        .map(|x| {
            if x <= 0.0 {
                return p[0];
            }
            if x >= total {
                return p[p.len() - 1];
            }
            // numpy.interp: the last j with s[j] <= x.
            let j = s.partition_point(|v| *v <= x).saturating_sub(1).min(p.len() - 2);
            let span = s[j + 1] - s[j];
            if span <= 0.0 {
                return p[j + 1];
            }
            let t = (x - s[j]) / span;
            p[j] + (p[j + 1] - p[j]) * t
        })
        .collect()
}

fn reflect(i: isize, n: usize) -> usize {
    let n = n as isize;
    let period = 2 * n;
    let mut k = i.rem_euclid(period);
    if k >= n {
        k = period - 1 - k;
    }
    k as usize
}

fn maximum_filter(x: &[f64], size: usize) -> Vec<f64> {
    let n = x.len();
    let half = (size / 2) as isize;
    (0..n as isize)
        .map(|i| {
            (i - half..=i - half + size as isize - 1)
                .map(|k| x[reflect(k, n)])
                .fold(f64::NEG_INFINITY, f64::max)
        })
        .collect()
}

fn gaussian_filter(x: &[f64], sigma: f64) -> Vec<f64> {
    let n = x.len();
    let radius = (4.0 * sigma + 0.5) as isize;
    let mut w: Vec<f64> = (-radius..=radius).map(|k| (-0.5 * (k * k) as f64 / (sigma * sigma)).exp()).collect();
    let sum: f64 = w.iter().sum();
    for v in &mut w {
        *v /= sum;
    }
    (0..n as isize)
        .map(|i| (-radius..=radius).map(|k| w[(k + radius) as usize] * x[reflect(i + k, n)]).sum())
        .collect()
}

/// Lifts a floor cable over earlier cables of the same floor with small eased humps.
///
/// `points` and `previous` are in the same frame (relative to the floor). Each earlier cable is
/// `(path, radius)`. The result is resampled every 4 units; the two end points stay where they were.
pub fn lift_crossings(points: &[DVec3], radius: f64, previous: &[(Vec<DVec3>, f64)]) -> Vec<DVec3> {
    let mut p = dense(points, 4.0);
    if p.len() < 2 {
        return p;
    }
    let fixed = (p[0], p[p.len() - 1]);
    let mut s = vec![0.0];
    for w in p.windows(2) {
        s.push(s.last().unwrap() + w[0].distance(w[1]));
    }
    let total = *s.last().unwrap();
    for (old, other_radius) in previous {
        let q = dense(old, 0.8);
        if q.is_empty() {
            continue;
        }
        let clearance = radius + other_radius + 1.5;
        let (mut lo, mut hi) = (glam::DVec2::splat(f64::INFINITY), glam::DVec2::splat(f64::NEG_INFINITY));
        for v in &q {
            lo = lo.min(v.truncate());
            hi = hi.max(v.truncate());
        }
        let mut wanted: Vec<f64> = p.iter().map(|v| v.z).collect();
        for (i, v) in p.iter().enumerate() {
            if s[i] < 24.0 || total - s[i] < 24.0 {
                continue;
            }
            let xy = v.truncate();
            if (xy - hi).max_element() > clearance || (lo - xy).max_element() > clearance {
                continue;
            }
            for o in &q {
                let d = o.truncate().distance(xy);
                if d < clearance {
                    wanted[i] = wanted[i].max(o.z + (clearance * clearance - d * d).sqrt());
                }
            }
        }
        let excess: Vec<f64> = wanted.iter().zip(&p).map(|(w, v)| (w - v.z).max(0.0)).collect();
        if excess.iter().all(|e| *e == 0.0) {
            continue;
        }
        let cushion = gaussian_filter(&maximum_filter(&excess, 13), 2.0);
        for (i, v) in p.iter_mut().enumerate() {
            v.z += excess[i].max(cushion[i]);
        }
    }
    let n = p.len();
    p[0] = fixed.0;
    p[n - 1] = fixed.1;
    p
}

/// Air route: straight runs between the guides, corners rounded with a quadratic fillet (trimmed up to
/// 32 units or a quarter of the shorter run) and level runs sagging by `sag` in the middle.
pub fn fillet(guides: &[DVec3], sag: f64) -> Result<Vec<DVec3>, CableError> {
    if guides.len() < 2 {
        return err("a cable needs at least two points");
    }
    let mut points = vec![guides[0]];
    let line = |points: &mut Vec<DVec3>, a: DVec3, b: DVec3| -> Result<(), CableError> {
        let count = ((b - a).length() / 6.0).ceil().max(1.0) as usize;
        if points.len() + count > MAX_PATH_POINTS {
            return err("the cable is too long");
        }
        for t in linspace(0.0, 1.0, count + 1).into_iter().skip(1) {
            let mut p = a * (1.0 - t) + b * t;
            if (a.z - b.z).abs() < 0.01 {
                let s = (std::f64::consts::PI * t).sin();
                p.z -= sag * s * s;
            }
            points.push(p);
        }
        Ok(())
    };
    for i in 1..guides.len() - 1 {
        let incoming = guides[i] - guides[i - 1];
        let outgoing = guides[i + 1] - guides[i];
        let (la, lb) = (incoming.length(), outgoing.length());
        if la < 1e-9 || lb < 1e-9 {
            return err("two points of the cable are at the same place");
        }
        let trim = 32f64.min(la * 0.24).min(lb * 0.24);
        let entry = guides[i] - incoming / la * trim;
        let exit = guides[i] + outgoing / lb * trim;
        let from = *points.last().unwrap();
        line(&mut points, from, entry)?;
        let steps = ((trim / 2.0).ceil() as usize).max(4);
        for t in linspace(0.0, 1.0, steps).into_iter().skip(1) {
            let u = 1.0 - t;
            points.push(u * u * entry + 2.0 * u * t * guides[i] + t * t * exit);
        }
    }
    let from = *points.last().unwrap();
    line(&mut points, from, guides[guides.len() - 1])?;
    Ok(points)
}

/// What routes a cable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteParams {
    pub surface: Surface,
    pub radius: f64,
    /// Floor height (world z) of a floor cable.
    pub floor_z: f64,
    pub floor_wave: f64,
    pub sag: f64,
    pub lift: bool,
}

/// Routes a cable through world-space guides. `previous` holds the earlier cables of the same floor,
/// relative to the floor, as returned in [`Routed::floor_relative`].
pub fn route(guides: &[DVec3], params: &RouteParams, previous: &[(Vec<DVec3>, f64)]) -> Result<Routed, CableError> {
    match params.surface {
        Surface::Floor => {
            let rel: Vec<DVec3> = guides.iter().map(|g| *g - DVec3::Z * params.floor_z).collect();
            let r = rounded_floor(&rel, params.radius, params.floor_wave)?;
            let p = if params.lift { lift_crossings(&r.points, params.radius, previous) } else { r.points };
            let world = p.iter().map(|v| *v + DVec3::Z * params.floor_z).collect();
            Ok(Routed { points: world, floor_relative: Some(p), wave: Some(r.wave) })
        }
        Surface::Air => Ok(Routed { points: fillet(guides, params.sag)?, floor_relative: None, wave: None }),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Routed {
    pub points: Vec<DVec3>,
    pub floor_relative: Option<Vec<DVec3>>,
    pub wave: Option<f64>,
}

/// One vertex of the cable mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CableVertex {
    pub pos: DVec3,
    pub normal: DVec3,
    pub uv: [f64; 2],
}

/// Tube of `sides` sides around the path (given relative to the model origin), with end caps.
/// The ring frame is carried along the path (parallel transport), the texture runs 32 units per repeat.
pub fn mesh(p: &[DVec3], radius: f64, sides: u32) -> Vec<[CableVertex; 3]> {
    let n = p.len();
    if n < 2 {
        return Vec::new();
    }
    let sides = sides.max(3) as usize;
    let mut distance = vec![0.0];
    for w in p.windows(2) {
        distance.push(distance.last().unwrap() + w[0].distance(w[1]));
    }
    let mut ring: Vec<Vec<DVec3>> = Vec::with_capacity(n);
    let mut norm: Vec<Vec<DVec3>> = Vec::with_capacity(n);
    let mut prev: Option<DVec3> = None;
    for i in 0..n {
        let t = (p[(i + 1).min(n - 1)] - p[i.saturating_sub(1)]).normalize_or(DVec3::X);
        let reference = if t.z.abs() < 0.9 { DVec3::Z } else { DVec3::Y };
        let mut u = match prev {
            None => t.cross(reference),
            Some(pu) => pu - t * pu.dot(t),
        };
        if u.length() < 1e-6 {
            u = t.cross(reference);
        }
        let u = u.normalize();
        let v = t.cross(u);
        prev = Some(u);
        let ns: Vec<DVec3> = (0..sides)
            .map(|j| {
                let a = j as f64 * std::f64::consts::TAU / sides as f64;
                u * a.cos() + v * a.sin()
            })
            .collect();
        ring.push(ns.iter().map(|d| p[i] + *d * radius).collect());
        norm.push(ns);
    }
    let mut out = Vec::with_capacity((n - 1) * sides * 2 + sides * 2);
    let vx = |pos, normal, u: f64, v: f64| CableVertex { pos, normal, uv: [u, v] };
    for i in 0..n - 1 {
        for j in 0..sides {
            let k = (j + 1) % sides;
            let (u0, u1) = (j as f64 / sides as f64, (j + 1) as f64 / sides as f64);
            let (v0, v1) = (distance[i] / 32.0, distance[i + 1] / 32.0);
            let a = vx(ring[i][j], norm[i][j], u0, v0);
            let b = vx(ring[i][k], norm[i][k], u1, v0);
            let c = vx(ring[i + 1][k], norm[i + 1][k], u1, v1);
            let d = vx(ring[i + 1][j], norm[i + 1][j], u0, v1);
            out.push([a, b, c]);
            out.push([a, c, d]);
        }
    }
    for (i, sign) in [(0usize, -1.0), (n - 1, 1.0)] {
        let dir = if i == 0 { p[1] - p[0] } else { p[n - 1] - p[n - 2] };
        let normal = dir.normalize_or(DVec3::X) * sign;
        for j in 0..sides {
            let tri = [
                vx(p[i], normal, 0.5, 0.5),
                vx(ring[i][j], normal, 0.0, 0.0),
                vx(ring[i][(j + 1) % sides], normal, 1.0, 0.0),
            ];
            out.push(if sign > 0.0 { tri } else { [tri[2], tri[1], tri[0]] });
        }
    }
    out
}

/// Mean of the guide points: the model origin of a cable.
pub fn origin_of(guides: &[DVec3]) -> DVec3 {
    if guides.is_empty() {
        return DVec3::ZERO;
    }
    guides.iter().copied().sum::<DVec3>() / guides.len() as f64
}

/// Wireframe of the tube for the live preview: a ring at every few points and the long edges.
pub fn preview_wires(p: &[DVec3], radius: f64, sides: u32) -> Vec<Vec<DVec3>> {
    let tris = mesh(p, radius, sides);
    let sides = sides.max(3) as usize;
    let n = p.len();
    if n < 2 {
        return Vec::new();
    }
    let ring_at = |i: usize| -> Vec<DVec3> {
        // Side quads of segment i start at (i * sides) * 2; the first vertex of each is ring[i][j].
        let mut r: Vec<DVec3> = (0..sides).map(|j| tris[(i.min(n - 2) * sides + j) * 2][0].pos).collect();
        if i == n - 1 {
            r = (0..sides).map(|j| tris[((n - 2) * sides + j) * 2 + 1][2].pos).collect();
        }
        r.push(r[0]);
        r
    };
    let step = (n / 48).max(1);
    let mut out: Vec<Vec<DVec3>> = (0..n).step_by(step).map(ring_at).collect();
    out.push(ring_at(n - 1));
    for j in 0..sides {
        let mut line: Vec<DVec3> = (0..n - 1).map(|i| tris[(i * sides + j) * 2][0].pos).collect();
        line.push(tris[((n - 2) * sides + j) * 2 + 1][2].pos);
        out.push(line);
    }
    out
}

/// The generated material: a VertexLitGeneric VMT with phong, and its VTF (32 x 32 RGB888, mipmapped).
/// Paths are under materials/, named after `material` (for example hammerpro/cables/rubber).
pub fn rubber_files(material: &str) -> Vec<(String, Vec<u8>)> {
    let name = material.trim_matches('/');
    let vmt = format!(
        "\"VertexLitGeneric\"\n{{\n \"$basetexture\" \"{name}\"\n \"$phong\" \"1\"\n \"$phongboost\" \"0.6\"\n \
         \"$phongexponent\" \"18\"\n \"$phongfresnelranges\" \"[0.4 0.8 1]\"\n}}\n"
    );
    vec![(format!("materials/{name}.vmt"), vmt.into_bytes()), (format!("materials/{name}.vtf"), solid_vtf(RUBBER_RGB))]
}

/// A 32 x 32 VTF 7.2 of one colour (BGR888, mipmapped).
pub fn solid_vtf(rgb: [u8; 3]) -> Vec<u8> {
    let img = hp_vtf::RgbaImage { width: 32, height: 32, pixels: [rgb[0], rgb[1], rgb[2], 255].repeat(32 * 32) };
    let opts = hp_vtf::EncodeOptions {
        format: hp_vtf::EncodeFormat::Bgr888,
        mipmaps: true,
        version_minor: 2,
        ..hp_vtf::EncodeOptions::default()
    };
    hp_vtf::encode(&img, &opts).unwrap_or_default()
}

#[cfg(test)]
#[path = "combine_cable_tests.rs"]
mod tests;
