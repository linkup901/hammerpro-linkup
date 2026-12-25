//! CSEET Precision Placement: writes brushes whose sides were worked out outside the editor
//! (an end extended to a surface).

use hp_vmf::Side;

use crate::{Document, EditError, EditResult, Id, ObjRef};

impl Document {
    /// Replaces the sides of some brushes; everything else of them stays. Every one must be a
    /// valid convex solid, or nothing is changed. One undo step.
    pub fn replace_solid_sides(&mut self, label: &str, changes: Vec<(Id, Vec<Side>)>) -> EditResult<()> {
        if changes.is_empty() {
            return Err(EditError::Nothing("no brush to change"));
        }
        let mut updates = Vec::with_capacity(changes.len());
        for (id, sides) in changes {
            let n = self.scene.solids.get(&id).ok_or(EditError::NotFound(ObjRef::Solid(id)))?;
            hp_geom::validate_solid(&sides)
                .map_err(|e| EditError::Invalid(format!("solid {id} would not be a valid solid: {e}")))?;
            let mut solid = n.solid.clone();
            solid.sides = sides;
            updates.push((id, solid));
        }
        self.tx(label, |doc| {
            doc.update_solids(updates);
            doc.deselect_missing();
            Ok(())
        })
    }
}
