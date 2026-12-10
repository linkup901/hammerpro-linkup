//! CSEET: model inventory (ported from the Map Audit Tool's model manifest, made generic). Lists the models
//! the map uses with their counts, whether the mounted content has them (loose files, VPKs and the other
//! mounted sources, or "not checked" when no game content is mounted), and the static prop facts the
//! compiler cares about: a model placed as `prop_static` must be compiled with `$staticprop`, and every
//! `prop_static` counts towards the map's static prop limit.

use std::collections::HashMap;

use hp_editor::Document;
use hp_editor::review::{ModelUse, model_key};
use hp_fs::GameFs;

/// Whether the mounted content has a model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ModelStatus {
    /// Found in a mounted source (loose folder, VPK, GMA...).
    Found,
    /// Content is mounted, and no source has the file.
    Missing,
    /// No game content is mounted: the model could not be looked up.
    #[default]
    NotChecked,
}

impl ModelStatus {
    pub fn id(self) -> &'static str {
        match self {
            ModelStatus::Found => "found",
            ModelStatus::Missing => "missing",
            ModelStatus::NotChecked => "not_checked",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InventoryRow {
    pub model: ModelUse,
    pub status: ModelStatus,
    /// Kind of the source that has it ("folder", "vpk", ...), when found.
    pub source: Option<String>,
    /// The model header's `$staticprop` flag: `None` when the model could not be read.
    pub static_flag: Option<bool>,
}

impl InventoryRow {
    /// `prop_static` entities whose model lacks `$staticprop`: the compiler leaves them out of the map.
    pub fn static_rejected(&self) -> usize {
        if self.static_flag == Some(false) { self.model.static_count } else { 0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inventory {
    pub rows: Vec<InventoryRow>,
    /// The static prop limit used (from the limit profile).
    pub static_limit: u64,
    /// True when game content was mounted, so Found/Missing are meaningful.
    pub checked: bool,
}

impl Inventory {
    pub fn instances(&self) -> usize {
        self.rows.iter().map(|r| r.model.count).sum()
    }
    pub fn static_props(&self) -> usize {
        self.rows.iter().map(|r| r.model.static_count).sum()
    }
    pub fn static_models(&self) -> usize {
        self.rows.iter().filter(|r| r.model.static_count > 0).count()
    }
    pub fn missing(&self) -> usize {
        self.rows.iter().filter(|r| r.status == ModelStatus::Missing).count()
    }
    pub fn not_checked(&self) -> usize {
        self.rows.iter().filter(|r| r.status == ModelStatus::NotChecked).count()
    }
    pub fn static_rejected(&self) -> usize {
        self.rows.iter().map(InventoryRow::static_rejected).sum()
    }
    /// Share (0..) of the static prop limit one row uses.
    pub fn share(&self, row: &InventoryRow) -> f64 {
        if self.static_limit == 0 { 0.0 } else { row.model.static_count as f64 / self.static_limit as f64 }
    }

    /// CSV text: one line per model.
    pub fn to_csv(&self) -> String {
        let mut out = String::from("model,count,prop_static,status,source,staticprop_flag,limit_share,classes\n");
        for r in &self.rows {
            let classes: Vec<String> = r.model.classes.iter().map(|(c, n)| format!("{c}={n}")).collect();
            let flag = match r.static_flag {
                Some(true) => "yes",
                Some(false) => "no",
                None => "unknown",
            };
            out.push_str(&format!(
                "\"{}\",{},{},{},{},{},{:.4},\"{}\"\n",
                r.model.path.replace('"', "\"\""),
                r.model.count,
                r.model.static_count,
                r.status.id(),
                r.source.as_deref().unwrap_or(""),
                flag,
                self.share(r),
                classes.join(" "),
            ));
        }
        out
    }
}

/// Looks up each model of `uses` in `fs` (when given) and reads its header flags.
pub fn resolve(uses: Vec<ModelUse>, fs: Option<&GameFs>, static_limit: u64) -> Inventory {
    let mut kinds: HashMap<u32, String> = HashMap::new();
    let rows = uses
        .into_iter()
        .map(|model| {
            let Some(fs) = fs else {
                return InventoryRow { model, ..InventoryRow::default() };
            };
            let key = model_key(&model.path);
            match fs.which_source(&key) {
                None => InventoryRow { model, status: ModelStatus::Missing, source: None, static_flag: None },
                Some(id) => {
                    let source = kinds
                        .entry(id)
                        .or_insert_with(|| fs.source(id).map_or_else(String::new, |s| s.kind.name().to_owned()))
                        .clone();
                    let static_flag =
                        fs.read_with(&key, |b| hp_mdl::read_header(b).ok().map(|h| h.is_static_prop())).flatten();
                    InventoryRow {
                        model,
                        status: ModelStatus::Found,
                        source: (!source.is_empty()).then_some(source),
                        static_flag,
                    }
                }
            }
        })
        .collect();
    Inventory { rows, static_limit, checked: fs.is_some() }
}

/// The inventory of the open map against the mounted content, with the static prop limit of the active
/// limit profile.
pub fn for_state(state: &crate::AppState) -> Inventory {
    let limit = crate::runtime::HealthRuntime::profile_for(state).max_static_props();
    inventory(&state.doc, state.assets.fs(), limit)
}

/// The inventory of `doc` against the mounted content.
pub fn inventory(doc: &Document, fs: Option<&GameFs>, static_limit: u64) -> Inventory {
    resolve(doc.model_inventory(), fs, static_limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn use_of(path: &str, count: usize, statics: usize) -> ModelUse {
        ModelUse { path: path.into(), count, static_count: statics, ..ModelUse::default() }
    }

    #[test]
    fn without_content_nothing_is_missing() {
        let inv = resolve(vec![use_of("models/a.mdl", 3, 2)], None, 100);
        assert!(!inv.checked);
        assert_eq!((inv.missing(), inv.not_checked()), (0, 1));
        assert_eq!(inv.rows[0].status, ModelStatus::NotChecked);
        assert_eq!((inv.instances(), inv.static_props(), inv.static_models()), (3, 2, 1));
        assert!((inv.share(&inv.rows[0]) - 0.02).abs() < 1e-9);
        let csv = inv.to_csv();
        assert!(csv.lines().nth(1).unwrap().starts_with("\"models/a.mdl\",3,2,not_checked,,unknown,0.0200"));
    }

    #[test]
    fn loose_files_are_found_and_flags_read() {
        let dir = std::env::temp_dir().join(format!("hp-inventory-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("models")).unwrap();
        // A minimal header: "IDST", version 48, then flags at offset 152 (0x10 = $staticprop).
        let mut mdl = vec![0u8; 408];
        mdl[..4].copy_from_slice(b"IDST");
        mdl[4..8].copy_from_slice(&48i32.to_le_bytes());
        mdl[76..80].copy_from_slice(&408i32.to_le_bytes());
        mdl[152..156].copy_from_slice(&0x10u32.to_le_bytes());
        std::fs::write(dir.join("models/rock.mdl"), &mdl).unwrap();
        let fs = GameFs::empty();
        fs.add_game_dir(&dir).expect("mount");
        let inv = resolve(vec![use_of("Models\\Rock.MDL", 2, 2), use_of("models/gone.mdl", 1, 1)], Some(&fs), 10);
        assert!(inv.checked);
        assert_eq!(inv.rows[0].status, ModelStatus::Found);
        assert_eq!(inv.rows[0].source.as_deref(), Some("folder"));
        assert_eq!(inv.rows[1].status, ModelStatus::Missing);
        assert_eq!((inv.missing(), inv.not_checked()), (1, 0));
        if let Some(flag) = inv.rows[0].static_flag {
            assert!(flag);
            assert_eq!(inv.static_rejected(), 0);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn static_props_without_the_flag_are_rejected() {
        let row = InventoryRow { model: use_of("m.mdl", 4, 3), static_flag: Some(false), ..InventoryRow::default() };
        assert_eq!(row.static_rejected(), 3);
        let ok = InventoryRow { static_flag: None, ..row.clone() };
        assert_eq!(ok.static_rejected(), 0, "unknown is not reported");
    }
}
