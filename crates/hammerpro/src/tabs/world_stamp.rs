use super::*;
use hp_editor::transition::MapSummary;
use hp_ui_mapping::WorldStamp;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(1);

fn anchor(doc: &Document, name: &str) -> Result<(DVec3, DVec3), String> {
    let summary = MapSummary::of_document(doc);
    let matches = summary.landmarks_named(name);
    let [m] = matches.as_slice() else {
        return Err(format!("Expected one landmark named {name}"));
    };
    let entity = &doc.scene().entity(m.id).ok_or("Missing landmark")?.entity;
    let pos = entity.origin().filter(|p| p.is_finite()).ok_or("Invalid landmark origin")?;
    if !m.angles.is_finite() {
        return Err("Invalid landmark angles".into());
    }
    Ok((pos, m.angles))
}

impl Tabs {
    pub(crate) fn world_stamp(&mut self, state: &mut AppState, req: WorldStamp) -> Result<String, String> {
        if state.doc.in_transaction() || self.active_id() != req.source || state.doc.revision() != req.revision {
            return Err("Active map changed or is busy".into());
        }
        if req.undo {
            let (label, ids) = self.last_stamp.clone().ok_or("No pending World Mode copy")?;
            for &id in &ids {
                let doc = self.doc(state, id).ok_or("A destination tab has closed")?;
                if doc.in_transaction() || doc.undo_label() != Some(label.as_str()) {
                    return Err(format!("Undo blocked by changes in tab {id}"));
                }
            }
            for &id in &ids {
                self.with_document(state, id, |s| {
                    s.doc.undo();
                });
            }
            self.last_stamp = None;
            self.version += 1;
            state.runtime.health.recheck = true;
            return Ok(format!("Undid {label} on tabs {ids:?}"));
        }
        if req.targets.is_empty() || req.targets.len() > 128 || req.landmark.trim().is_empty() {
            return Err("Choose destination tabs and a shared landmark".into());
        }
        let (_, source) = hp_app::transition_sync::current_map(&state.doc).ok_or("Save the source map first")?;
        let (origin, angles) = anchor(&state.doc, &req.landmark)?;
        let text = state.doc.copy_selection();
        Document::clipboard_bounds(&text).map_err(|e| e.to_string())?;
        let fragment = hp_vmf::parse_fragment_full(&text).map_err(|e| e.to_string())?;
        if fragment.entities.iter().any(|e| {
            e.classname.eq_ignore_ascii_case("info_landmark") || e.classname.eq_ignore_ascii_case("trigger_changelevel")
        }) {
            return Err("Exclude transition landmarks and triggers from the source selection".into());
        }
        let mut names = HashSet::from([source]);
        let mut plan = Vec::new();
        for &id in &req.targets {
            let doc = self.doc(state, id).ok_or("Unknown tab")?;
            let (_, name) = hp_app::transition_sync::current_map(doc).ok_or("Save each destination first")?;
            if !names.insert(name.clone()) || doc.in_transaction() || !hp_app::transition_sync::confirmed(state, &name)
            {
                return Err(format!("Duplicate, busy or unconfirmed destination {name}"));
            }
            let (pos, rot) = anchor(doc, &req.landmark)?;
            if (rot - angles).abs().max_element() > 0.01 {
                return Err(format!("Landmark angles differ in {name}"));
            }
            plan.push((id, pos - origin));
        }
        let details =
            plan.iter().map(|(id, v)| format!("tab {id} [{}, {}, {}]", v.x, v.y, v.z)).collect::<Vec<_>>().join(", ");
        if !req.apply {
            return Ok(format!("Preview offsets: {details}"));
        }
        let label = format!("World Mode copy #{}", NEXT.fetch_add(1, Ordering::Relaxed));
        // Keep every outer transaction open until the last destination accepts its fragment.
        let mut staged = Vec::new();
        for (id, delta) in plan {
            let mut error = None;
            self.with_document(state, id, |s| {
                s.doc.begin(label.clone());
                if let Err(e) = s.doc.paste(&text, delta) {
                    error = Some(e.to_string());
                }
            });
            staged.push(id);
            if let Some(e) = error {
                for id in staged {
                    self.with_document(state, id, |s| s.doc.cancel());
                }
                return Err(e);
            }
        }
        for &id in &staged {
            self.with_document(state, id, |s| {
                s.doc.commit();
            });
        }
        self.last_stamp = Some((label.clone(), staged));
        self.version += 1;
        Ok(format!("{label}: {details}"))
    }
}
