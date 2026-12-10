//! CSEET: "Smart ground", the rule for seating props on sloped ground.
//!
//! A tall prop (tree, post, pole) or a wide-based prop (big rock, stump) dropped flat on a slope shows its base
//! hanging in the air on the downhill side. Smart ground sinks it so the whole base meets the ground and, in
//! the Lean mode, tilts it a little toward downhill like a real tree on a bank:
//!
//! - `R` is the model's base radius: the footprint radius, around the origin, of the mesh vertices within
//!   [`SmartParams::base_band`] units of the model's lowest point ([`model_base`]).
//! - The slope is the drop of the ground across a ring of radius `R` around the origin (16 samples).
//! - Lean (rule C): on slopes above [`SmartParams::min_slope_deg`] the prop leans downhill by
//!   [`SmartParams::lean_fraction`] of the slope angle, at most [`SmartParams::max_lean_deg`]; its origin goes
//!   to `ground - R*tan(slope - lean) - margin`.
//! - Upright (rule B): no lean; the origin goes to `ground - drop - margin`.
//! - Flat: the plain Drop to ground (the caller does it).
//!
//! Props more than [`SmartParams::max_off_surface`] units off the surface, props that already lean (pitch or
//! roll set) and props in the 3D skybox are left alone. Small props (neither tall nor wide-based) take the
//! flat drop. Running it twice gives the same result. Nothing here depends on a game: the caller samples the
//! ground (brushes, displacements or models) and reads the model meshes.

use glam::{DVec2, DVec3};

/// How Drop to ground seats a prop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SmartMode {
    /// Straight down onto the surface (the plain Drop to ground).
    Flat,
    /// Sunk by the drop of the ground across its base, kept upright (rule B).
    Upright,
    /// Sunk less and leaned downhill by a third of the slope, at most 6 degrees (rule C).
    #[default]
    Lean,
}

impl SmartMode {
    pub const ALL: [SmartMode; 3] = [SmartMode::Flat, SmartMode::Upright, SmartMode::Lean];

    pub fn name(self) -> &'static str {
        match self {
            SmartMode::Flat => "flat",
            SmartMode::Upright => "upright",
            SmartMode::Lean => "lean",
        }
    }

    pub fn parse(s: &str) -> Option<SmartMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "flat" | "a" => Some(SmartMode::Flat),
            "upright" | "b" => Some(SmartMode::Upright),
            "lean" | "c" | "smart" => Some(SmartMode::Lean),
            _ => None,
        }
    }
}

/// The numbers of the rule. The defaults are the ones the rule was chosen with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmartParams {
    /// Slopes at or below this angle (degrees) get no lean.
    pub min_slope_deg: f64,
    /// Lean as a share of the slope angle.
    pub lean_fraction: f64,
    /// Largest lean (degrees).
    pub max_lean_deg: f64,
    /// Extra sink below the computed height (units), so no seam shows at the base.
    pub margin: f64,
    /// Props farther than this (units) above or below the surface are left alone.
    pub max_off_surface: f64,
    /// Largest sink from the slope (units, before the margin).
    pub max_sink: f64,
    /// Vertices within this height (units) of the model's lowest point make its base.
    pub base_band: f64,
    /// A prop is tall when its height is at least this many times its base diameter.
    pub tall_ratio: f64,
    /// A prop is wide-based when its base radius is at least this (units).
    pub wide_radius: f64,
    /// Bases narrower than this radius (units) are small whatever their height.
    pub min_radius: f64,
}

impl Default for SmartParams {
    fn default() -> Self {
        SmartParams {
            min_slope_deg: 8.0,
            lean_fraction: 1.0 / 3.0,
            max_lean_deg: 6.0,
            margin: 6.0,
            max_off_surface: 60.0,
            max_sink: 90.0,
            base_band: 4.0,
            tall_ratio: 2.0,
            wide_radius: 32.0,
            min_radius: 4.0,
        }
    }
}

/// Ground samples on the ring around the origin.
pub const RING_SAMPLES: usize = 16;

/// The base of a model, measured on its mesh in model space (scale applied by the caller).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelBase {
    /// Footprint radius around the origin of the vertices near the lowest point.
    pub radius: f64,
    /// Height of the mesh.
    pub height: f64,
    /// Lowest z of the mesh (model space).
    pub bottom: f64,
}

impl ModelBase {
    pub fn scaled(self, s: f64) -> ModelBase {
        ModelBase { radius: self.radius * s, height: self.height * s, bottom: self.bottom * s }
    }
}

/// Which treatment a prop gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BaseKind {
    /// Trees, posts, poles: height at least `tall_ratio` base diameters.
    Tall,
    /// A wide base (rocks, stumps, big crates).
    Wide,
    /// Everything else: the flat drop.
    Small,
}

impl BaseKind {
    pub fn name(self) -> &'static str {
        match self {
            BaseKind::Tall => "tall",
            BaseKind::Wide => "wide",
            BaseKind::Small => "small",
        }
    }
}

/// Measures the base of a mesh given by its vertices (model space, origin at 0).
pub fn model_base(verts: &[DVec3], band: f64) -> Option<ModelBase> {
    let lo = verts.iter().map(|v| v.z).fold(f64::INFINITY, f64::min);
    let hi = verts.iter().map(|v| v.z).fold(f64::NEG_INFINITY, f64::max);
    if !lo.is_finite() || !hi.is_finite() {
        return None;
    }
    let band = if band.is_finite() { band.max(0.0) } else { 4.0 };
    let radius = verts
        .iter()
        .filter(|v| v.z <= lo + band)
        .map(|v| DVec2::new(v.x, v.y).length())
        .fold(0.0, f64::max);
    Some(ModelBase { radius, height: hi - lo, bottom: lo })
}

pub fn base_kind(b: &ModelBase, p: &SmartParams) -> BaseKind {
    if b.radius.is_nan() || b.radius < p.min_radius {
        BaseKind::Small
    } else if b.height >= p.tall_ratio * 2.0 * b.radius {
        BaseKind::Tall
    } else if b.radius >= p.wide_radius {
        BaseKind::Wide
    } else {
        BaseKind::Small
    }
}

/// Why a prop was left alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Skip {
    /// No ground under the origin.
    NoGround,
    /// More than `max_off_surface` units above or below the surface.
    OffSurface,
    /// It already has a pitch or a roll.
    Leaning,
}

impl Skip {
    pub fn name(self) -> &'static str {
        match self {
            Skip::NoGround => "no_ground",
            Skip::OffSurface => "off_surface",
            Skip::Leaning => "already_leaning",
        }
    }
}

/// Where a prop goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmartPlan {
    pub origin: DVec3,
    /// Pitch, yaw, roll (degrees, Source order).
    pub angles: DVec3,
    /// Ground height under the origin.
    pub ground: f64,
    /// Drop of the ground across the ring.
    pub drop: f64,
    pub slope_deg: f64,
    pub lean_deg: f64,
    /// Horizontal direction toward the lowest ring sample.
    pub downhill: DVec2,
}

/// The ring samples: (direction, ground height) for each of [`RING_SAMPLES`] directions that has ground.
pub fn ring(center: DVec2, radius: f64, ground: &mut impl FnMut(DVec2) -> Option<f64>) -> Vec<(DVec2, f64)> {
    (0..RING_SAMPLES)
        .filter_map(|k| {
            let a = k as f64 * std::f64::consts::TAU / RING_SAMPLES as f64;
            let d = DVec2::new(a.cos(), a.sin());
            ground(center + d * radius).map(|z| (d, z))
        })
        .collect()
}

/// Pitch, yaw, roll that tilt a prop of this yaw by `lean` radians toward the horizontal direction `d`.
pub fn lean_angles(yaw_deg: f64, d: DVec2, lean: f64) -> DVec3 {
    let u = d.normalize_or_zero() * lean.sin();
    let psi = yaw_deg.to_radians();
    let r = (u.x * psi.sin() - u.y * psi.cos()).clamp(-1.0, 1.0).asin();
    let p = ((u.x * psi.cos() + u.y * psi.sin()) / r.cos()).clamp(-1.0, 1.0).asin();
    DVec3::new(round2(p.to_degrees()), yaw_deg, round2(r.to_degrees()))
}

fn round2(v: f64) -> f64 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

/// True when the prop already has a pitch or a roll.
pub fn leaning(angles: DVec3) -> bool {
    angles.x.abs() >= 0.01 || angles.z.abs() >= 0.01
}

/// Plans the Upright or Lean seat of a prop with base radius `radius` (units, scaled) at `origin` with
/// `angles`. `ground(xy)` gives the height of the surface at a point (None where there is none). Flat mode
/// gives `Ok(None)` (the caller drops those props flat).
pub fn plan(
    origin: DVec3,
    angles: DVec3,
    radius: f64,
    mode: SmartMode,
    p: &SmartParams,
    mut ground: impl FnMut(DVec2) -> Option<f64>,
) -> Result<Option<SmartPlan>, Skip> {
    if mode == SmartMode::Flat {
        return Ok(None);
    }
    if leaning(angles) {
        return Err(Skip::Leaning);
    }
    let xy = origin.truncate();
    let g0 = ground(xy).ok_or(Skip::NoGround)?;
    if (origin.z - g0).abs() > p.max_off_surface {
        return Err(Skip::OffSurface);
    }
    let r = radius.max(1e-3);
    let samples = ring(xy, r, &mut ground);
    let (downhill, zmin) =
        samples.iter().copied().fold((DVec2::X, g0), |best, (d, z)| if z < best.1 { (d, z) } else { best });
    let drop = (g0 - zmin).max(0.0);
    let slope = (drop / r).atan();
    let (sink, lean) = match mode {
        SmartMode::Upright => (drop.min(p.max_sink), 0.0),
        _ => {
            let lean = if slope > p.min_slope_deg.to_radians() {
                (slope * p.lean_fraction).min(p.max_lean_deg.to_radians()).max(0.0)
            } else {
                0.0
            };
            ((r * (slope - lean).tan()).min(p.max_sink), lean)
        }
    };
    let new_angles = if lean > 0.0 { lean_angles(angles.y, downhill, lean) } else { angles };
    let z = ((g0 - sink - p.margin) * 10.0).round() / 10.0;
    Ok(Some(SmartPlan {
        origin: DVec3::new(origin.x, origin.y, z),
        angles: new_angles,
        ground: g0,
        drop,
        slope_deg: slope.to_degrees(),
        lean_deg: lean.to_degrees(),
        downhill,
    }))
}

/// How far (units) the base ring of a prop placed at `origin` with `angles` hangs above the ground at its
/// worst point: the ring of radius `radius` at the model's lowest z `bottom`, turned with the prop. Zero or
/// negative when the whole base touches or is buried. `None` when no ring point has ground under it.
pub fn base_overhang(
    origin: DVec3,
    angles: DVec3,
    radius: f64,
    bottom: f64,
    mut ground: impl FnMut(DVec2) -> Option<f64>,
) -> Option<f64> {
    let rot = glam::DMat3::from_quat(hp_geom::angles_to_quat(angles));
    let mut worst: Option<f64> = None;
    for k in 0..RING_SAMPLES {
        let a = k as f64 * std::f64::consts::TAU / RING_SAMPLES as f64;
        let local = DVec3::new(radius * a.cos(), radius * a.sin(), bottom);
        let w = origin + rot * local;
        if let Some(g) = ground(w.truncate()) {
            let gap = w.z - g;
            worst = Some(worst.map_or(gap, |b: f64| b.max(gap)));
        }
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plane through the origin sloping down toward +x by `deg` degrees.
    fn slope(deg: f64) -> impl FnMut(DVec2) -> Option<f64> {
        let t = deg.to_radians().tan();
        move |p: DVec2| Some(-p.x * t)
    }

    #[test]
    fn modes_parse_and_name() {
        for m in SmartMode::ALL {
            assert_eq!(SmartMode::parse(m.name()), Some(m));
        }
        assert_eq!(SmartMode::parse(" C "), Some(SmartMode::Lean));
        assert_eq!(SmartMode::parse("b"), Some(SmartMode::Upright));
        assert_eq!(SmartMode::parse("sideways"), None);
        assert_eq!(SmartMode::default(), SmartMode::Lean);
    }

    #[test]
    fn the_base_radius_comes_from_the_lowest_vertices() {
        // A trunk of radius 10 up to 400 and a crown of radius 150, on a root flare of radius 50 at the bottom.
        let mut v = Vec::new();
        for k in 0..12 {
            let a = k as f64 * std::f64::consts::TAU / 12.0;
            v.push(DVec3::new(50.0 * a.cos(), 50.0 * a.sin(), -2.0));
            v.push(DVec3::new(10.0 * a.cos(), 10.0 * a.sin(), 400.0));
            v.push(DVec3::new(150.0 * a.cos(), 150.0 * a.sin(), 200.0));
        }
        let b = model_base(&v, 4.0).expect("base");
        assert!((b.radius - 50.0).abs() < 1e-9 && (b.height - 402.0).abs() < 1e-9 && b.bottom == -2.0);
        let p = SmartParams::default();
        assert_eq!(base_kind(&b, &p), BaseKind::Tall);
        assert_eq!(base_kind(&b.scaled(0.5), &p), BaseKind::Tall);
        let rock = ModelBase { radius: 60.0, height: 70.0, bottom: 0.0 };
        assert_eq!(base_kind(&rock, &p), BaseKind::Wide);
        let crate_ = ModelBase { radius: 22.0, height: 32.0, bottom: 0.0 };
        assert_eq!(base_kind(&crate_, &p), BaseKind::Small);
        let post = ModelBase { radius: 4.0, height: 96.0, bottom: 0.0 };
        assert_eq!(base_kind(&post, &p), BaseKind::Tall);
        let wire = ModelBase { radius: 1.0, height: 96.0, bottom: 0.0 };
        assert_eq!(base_kind(&wire, &p), BaseKind::Small);
        assert!(model_base(&[], 4.0).is_none());
    }

    #[test]
    fn lean_follows_rule_c_on_15_30_and_45_degree_slopes() {
        let p = SmartParams::default();
        let r = 50.0;
        for (deg, lean) in [(15.0, 5.0), (30.0, 6.0), (45.0, 6.0)] {
            let o = DVec3::new(0.0, 0.0, 3.0);
            let s = plan(o, DVec3::new(0.0, 90.0, 0.0), r, SmartMode::Lean, &p, slope(deg)).unwrap().unwrap();
            // The ring drop of a plane is R*tan(slope): the measured slope is the plane's.
            assert!((s.slope_deg - deg).abs() < 1e-6, "{deg}: {s:?}");
            assert!((s.lean_deg - lean).abs() < 1e-6, "{deg}: {s:?}");
            let want = -(r * (deg - lean).to_radians().tan()) - 6.0;
            assert!((s.origin.z - want).abs() <= 0.05 + 1e-9, "{deg}: {} vs {want}", s.origin.z);
            assert!((s.downhill - DVec2::X).length() < 1e-9);
            assert_eq!(s.angles.y, 90.0);
            let up = glam::DMat3::from_quat(hp_geom::angles_to_quat(s.angles)) * DVec3::Z;
            assert!((up.z.acos().to_degrees() - lean).abs() < 0.02, "{deg}: {up:?}");
            assert!(up.x > 0.0, "{deg}: leans downhill: {up:?}");
            let hang = base_overhang(s.origin, s.angles, r, 0.0, slope(deg)).unwrap();
            assert!(hang <= 0.0, "{deg}: {hang}");
            let again = plan(s.origin, s.angles, r, SmartMode::Lean, &p, slope(deg));
            assert_eq!(again, Err(Skip::Leaning), "a leaned prop is left alone the second time");
        }
    }

    #[test]
    fn upright_sinks_by_the_drop_and_keeps_the_angles() {
        let p = SmartParams::default();
        for deg in [15.0, 30.0, 45.0] {
            let s = plan(DVec3::ZERO, DVec3::new(0.0, 30.0, 0.0), 40.0, SmartMode::Upright, &p, slope(deg))
                .unwrap()
                .unwrap();
            let drop = 40.0 * deg.to_radians().tan();
            assert!((s.origin.z - (-drop.min(90.0) - 6.0)).abs() <= 0.05 + 1e-9, "{deg}: {s:?}");
            assert_eq!(s.angles, DVec3::new(0.0, 30.0, 0.0));
            assert_eq!(s.lean_deg, 0.0);
            assert!(base_overhang(s.origin, s.angles, 40.0, 0.0, slope(deg)).unwrap() <= 0.0);
            let t = plan(s.origin, s.angles, 40.0, SmartMode::Upright, &p, slope(deg)).unwrap().unwrap();
            assert_eq!(t.origin, s.origin, "the same place the second time");
        }
    }

    #[test]
    fn gentle_slopes_get_no_lean_and_flat_ground_only_the_margin() {
        let p = SmartParams::default();
        let s = plan(DVec3::new(0.0, 0.0, 1.0), DVec3::ZERO, 50.0, SmartMode::Lean, &p, slope(5.0)).unwrap().unwrap();
        assert_eq!(s.lean_deg, 0.0);
        assert_eq!(s.angles, DVec3::ZERO);
        let s = plan(DVec3::ZERO, DVec3::ZERO, 50.0, SmartMode::Lean, &p, |_| Some(0.0)).unwrap().unwrap();
        assert_eq!(s.origin.z, -6.0);
        assert_eq!(plan(DVec3::ZERO, DVec3::ZERO, 50.0, SmartMode::Flat, &p, slope(30.0)), Ok(None));
    }

    #[test]
    fn far_leaning_and_unsupported_props_are_left_alone() {
        let p = SmartParams::default();
        let far = plan(DVec3::new(0.0, 0.0, 200.0), DVec3::ZERO, 50.0, SmartMode::Lean, &p, slope(30.0));
        assert_eq!(far, Err(Skip::OffSurface));
        let leaning = plan(DVec3::ZERO, DVec3::new(3.0, 0.0, 0.0), 50.0, SmartMode::Lean, &p, slope(30.0));
        assert_eq!(leaning, Err(Skip::Leaning));
        assert_eq!(plan(DVec3::ZERO, DVec3::ZERO, 50.0, SmartMode::Lean, &p, |_| None), Err(Skip::NoGround));
    }

    #[test]
    fn a_prop_dropped_flat_on_a_slope_overhangs() {
        let hang = base_overhang(DVec3::ZERO, DVec3::ZERO, 50.0, 0.0, slope(30.0)).unwrap();
        assert!((hang - 50.0 * 30f64.to_radians().tan()).abs() < 1e-6, "{hang}");
        assert!(base_overhang(DVec3::ZERO, DVec3::ZERO, 50.0, 0.0, |_| None).is_none());
    }
}
