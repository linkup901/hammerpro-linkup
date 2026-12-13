//! Places a Combine cable prop and prepares its model compile through the Combine props path
//! (hp_ui_mapping::propper::combine::build, the same studiomdl run, material packing and export).

use std::path::PathBuf;

use glam::DVec3;
use hp_app::runtime::{CombineRequest, CombineTarget, PropCreationRequest};
use hp_app::state::AppState;
use hp_editor::prop_export::{PropDirectives, PropGeometry, PropOptions, PropTri};
use hp_editor::{Document, Id, ObjRef};

use super::build::CablePlan;
use super::combine_cable::{self as cc, CableVertex};
use super::model::SplineMeta;
use super::store::{Applied, StoreError};

/// A placed cable whose model is to be compiled.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CableBuild {
    pub anchor: Id,
    pub prop: Id,
    /// Model path under models/, without the extension.
    pub model: String,
    pub origin: DVec3,
    pub tris: Vec<PropTri>,
}

impl CableBuild {
    pub fn model_path(&self) -> String {
        format!("models/{}.mdl", self.model)
    }
}

fn map_stem(doc: &Document) -> String {
    let stem = doc.path().and_then(|p| p.file_stem()).map_or_else(|| "map".to_owned(), |s| s.to_string_lossy().into_owned());
    let s: String = stem
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(40)
        .collect();
    if s.is_empty() { "map".to_owned() } else { s }
}

/// The model path (under models/, no extension) of the cable of spline `uid`.
pub fn model_name(doc: &Document, meta: &SplineMeta, uid: &str) -> String {
    if !meta.cable_model.is_empty() {
        return meta.cable_model.clone();
    }
    let uid: String = uid.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    format!("{}/{}_cable_{uid}", cc::MODEL_FOLDER, map_stem(doc))
}

/// Mesh triangles as Propper triangles (the SMD writer flips v, so v is stored flipped).
pub fn prop_tris(mesh: &[[CableVertex; 3]], material: &str) -> Vec<PropTri> {
    mesh.iter()
        .map(|t| PropTri {
            material: material.to_owned(),
            pos: t.map(|v| v.pos),
            normal: t.map(|v| v.normal),
            uv: t.map(|v| [v.uv[0], 1.0 - v.uv[1]]),
            disp: None,
        })
        .collect()
}

/// Gives the cable prop made by the spline its model and puts it in the "Combine cables" visgroup.
/// Runs inside the spline's undo step.
pub fn place(state: &mut AppState, applied: &Applied, meta: &SplineMeta, cable: &CablePlan) -> Result<CableBuild, StoreError> {
    let doc = &mut state.doc;
    let prop = applied
        .outputs
        .iter()
        .find_map(|o| match *o {
            ObjRef::Entity(id)
                if doc.scene().entity(id).is_some_and(|n| n.entity.classname.eq_ignore_ascii_case("prop_static")) =>
            {
                Some(id)
            }
            _ => None,
        })
        .ok_or(StoreError::NotSpline)?;
    let model = model_name(doc, meta, &applied.uid);
    let path = format!("models/{model}.mdl");
    doc.edit_entity(prop, |e| e.set("model", path))?;
    let refs = [ObjRef::Entity(prop)];
    match doc.scene().visgroups().iter().find(|g| g.name == cc::VISGROUP).map(|g| g.id) {
        Some(g) => {
            doc.add_to_visgroup(g, &refs)?;
        }
        None => {
            doc.create_visgroup(cc::VISGROUP, None, &refs)?;
        }
    }
    Ok(CableBuild {
        anchor: applied.anchor,
        prop,
        model,
        origin: cable.origin,
        tris: prop_tris(&cable.mesh, &cable.material),
    })
}

/// Where compiled cables go: the Combine props export folder if one was chosen, else the game folder.
pub fn destination(state: &AppState) -> PathBuf {
    let saved = PathBuf::from(state.settings.lab.combine_export_dir.trim());
    if saved.is_absolute() {
        return saved;
    }
    state
        .assets
        .fs()
        .and_then(|fs| fs.game_dir())
        .map(PathBuf::from)
        .unwrap_or_else(|| hp_app::settings::Settings::cache_dir().join("prop_exports"))
}

/// The Combine props request that compiles one cable (no props to merge: the geometry is the cable).
pub fn request(state: &AppState, build: &CableBuild) -> CombineRequest {
    let surface = state
        .assets
        .fs()
        .filter(|fs| fs.surface_properties().iter().any(|s| s.eq_ignore_ascii_case("rubber")))
        .map_or("default", |_| "rubber");
    let folder = build.model.rsplit_once('/').map_or("", |(f, _)| f);
    let generated = build
        .tris
        .first()
        .filter(|t| t.material.eq_ignore_ascii_case(cc::DEFAULT_MATERIAL))
        .map(|t| cc::rubber_files(&t.material))
        .unwrap_or_default();
    let creation = PropCreationRequest {
        source_serial: 0,
        solid_ids: Vec::new(),
        geometry: PropGeometry { tris: build.tris.clone(), disps: Vec::new(), pieces: Vec::new(), origin: build.origin },
        options: PropOptions { physics: false, static_prop: true, collision: false, ..PropOptions::default() },
        directives: PropDirectives { cdmaterials: format!("models/{folder}"), ..PropDirectives::default() },
        model: build.model.clone(),
        source_dir: hp_app::settings::Settings::cache_dir().join("propsrc"),
        destination: destination(state),
        surface_prop: surface.to_owned(),
        reuse_materials: false,
        lod: hp_app::settings::ModelLodSettings { enabled: false, ..state.settings.lab.model_lod },
        generated,
    };
    CombineRequest {
        props: Vec::new(),
        creation,
        keys: Vec::new(),
        keep_originals: true,
        draw_calls: (1, 1),
        warnings: Vec::new(),
        target: Some(CombineTarget {
            model: build.model.clone(),
            visgroup: cc::VISGROUP.to_owned(),
            owner: Some(build.anchor),
        }),
    }
}

/// Queues the compile of a cable; the editor runs the queue one model at a time.
pub fn queue(state: &mut AppState, build: &CableBuild) {
    let r = Box::new(request(state, build));
    let lab = &mut state.runtime.lab;
    lab.cable_queue.retain(|q| q.creation.model != r.creation.model);
    lab.cable_queue.push(r);
}

/// True for a Combine props request that compiles a generated cable (nothing to merge).
pub fn is_cable_request(r: &CombineRequest) -> bool {
    r.props.is_empty() && r.target.as_ref().is_some_and(|t| t.visgroup == cc::VISGROUP)
}

/// One route of a cable routes file.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedRoute {
    pub name: String,
    pub meta: SplineMeta,
}

/// Reads a cable routes file: a JSON list of {name, surface ("floor", else air), guides [[x,y,z]...],
/// radius, floor_z, floor_wave, sag} (the format of the Python Combine cable generator). Each route
/// becomes a Combine cable spline whose model is `<folder>/<name>`.
pub fn import_routes(text: &str, folder: &str) -> Result<Vec<ImportedRoute>, String> {
    use super::model::{CableStyle, CableSurface, Mode, SplinePoint, clean_model};
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("not a JSON routes file: {e}"))?;
    let list = v.as_array().ok_or("the routes file must be a JSON list of routes")?;
    if list.len() > 4096 {
        return Err("more than 4096 routes".to_owned());
    }
    let folder = clean_model(folder);
    let folder = if folder.is_empty() { cc::MODEL_FOLDER.to_owned() } else { folder };
    let mut out = Vec::with_capacity(list.len());
    for (i, r) in list.iter().enumerate() {
        let name = r["name"].as_str().map_or_else(|| format!("cable_{}", i + 1), str::to_owned);
        let clean: String = name
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
            .take(64)
            .collect();
        let bad = |what: &str| format!("route {} ({name}): {what}", i + 1);
        let guides = r["guides"].as_array().ok_or_else(|| bad("guides missing"))?;
        let mut points = Vec::with_capacity(guides.len());
        for g in guides {
            let a = g.as_array().filter(|a| a.len() == 3).ok_or_else(|| bad("a guide is not [x, y, z]"))?;
            let c: Vec<f64> = a.iter().filter_map(serde_json::Value::as_f64).collect();
            if c.len() != 3 {
                return Err(bad("a guide is not [x, y, z]"));
            }
            points.push(SplinePoint::new(DVec3::new(c[0], c[1], c[2])));
        }
        if points.len() < 2 || points.len() > super::model::MAX_POINTS {
            return Err(bad("needs 2 to 512 guides"));
        }
        let mut meta = SplineMeta {
            points,
            mode: Mode::Cable,
            cable: CableStyle::Combine,
            sides: 8,
            ..SplineMeta::default()
        };
        meta.cable_surface =
            if r["surface"].as_str() == Some("floor") { CableSurface::Floor } else { CableSurface::Air };
        if let Some(x) = r["radius"].as_f64() {
            meta.radius = x;
        } else {
            meta.radius = 4.0;
        }
        meta.floor_z = r["floor_z"].as_f64();
        if let Some(x) = r["floor_wave"].as_f64() {
            meta.floor_wave = x;
        }
        if let Some(x) = r["sag"].as_f64() {
            meta.sag = x;
        }
        meta.cable_model = clean_model(&format!("{folder}/{clean}"));
        out.push(ImportedRoute { name, meta: meta.clamped() });
    }
    Ok(out)
}
