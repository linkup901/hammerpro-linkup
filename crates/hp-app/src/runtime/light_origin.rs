//! CSEET: the light origin point. With the `lightingorigin` line selected in the entity properties, the select tool
//! shows a circle where the light of the model is measured. Dragging it makes the target entity, names it, fills the
//! key and moves it, in one undo step.
//!
//! Which entity it makes depends on who reads the key. vbsp (`staticprop.cpp`) looks only at `info_lighting`, by its
//! exact name, for `prop_static`, then deletes them from the map. The game (`CBaseAnimating::SetLightingOrigin`) finds
//! any entity by name when the map starts: `info_lighting` is gone by then, so moving props need an `info_target`.

use std::collections::HashSet;

use glam::DVec3;
use hp_editor::{Document, EditError, EditResult, Id, ObjRef};
use hp_fgd::ResolvedFgd;
use hp_vmf::Entity;

use crate::i18n::TrTable;
use crate::state::AppState;
use crate::{t, tf};

pub const KEY: &str = "lightingorigin";
pub const VERTEX_KEY: &str = "disablevertexlighting";
pub const COLOR: egui::Color32 = egui::Color32::from_rgb(0x5f, 0xd3, 0xf3);
pub const TEXT_COLOR: egui::Color32 = egui::Color32::from_rgb(0x9b, 0xe6, 0xfb);

const LABEL: &str = "Lighting origin";
const REMOVE_LABEL: &str = "Remove lighting origin";
const MAX_NAME: usize = 40;
const SAME_PLACE: f64 = 0.01;

/// Who reads the key of a class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    Compiler,
    Game,
}

impl Reader {
    pub fn class(self) -> &'static str {
        match self {
            Reader::Compiler => "info_lighting",
            Reader::Game => "info_target",
        }
    }

    fn accepts(self, class: &str) -> bool {
        class.eq_ignore_ascii_case(Reader::Compiler.class()) == (self == Reader::Compiler)
    }
}

fn is_point_class(class: &str) -> bool {
    [Reader::Compiler, Reader::Game].iter().any(|r| r.class().eq_ignore_ascii_case(class))
}

/// `None` when the class has no lighting origin.
pub fn reader(fgd: &ResolvedFgd, class: &str) -> Option<Reader> {
    let class = fgd.class(class)?;
    class.property(KEY)?;
    // Only props that the compiler places have the vertex lighting key.
    Some(if class.property(VERTEX_KEY).is_some() || class.name.eq_ignore_ascii_case("prop_static") {
        Reader::Compiler
    } else {
        Reader::Game
    })
}

fn key_value(e: &Entity) -> Option<&str> {
    e.get(KEY).map(str::trim).filter(|v| !v.is_empty())
}

/// The light origin of the selected props.
#[derive(Clone, Debug, PartialEq)]
pub struct LightPoint {
    pub props: Vec<(Id, Reader)>,
    /// Where the lines to the circle start: the bounds centre of each prop.
    pub centers: Vec<DVec3>,
    /// Name of the entity the key points to, when that entity can be moved.
    pub name: Option<String>,
    pub pos: DVec3,
}

fn center(state: &AppState, id: Id) -> Option<DVec3> {
    let bounds = state.doc.scene().object_bounds(ObjRef::Entity(id), &|e| state.entity_bounds(e));
    bounds
        .filter(|b| !b.is_empty())
        .map(|b| b.center())
        .or_else(|| state.doc.scene().entity(id)?.entity.origin())
        .filter(|c| c.is_finite())
}

/// The point entities with this name that a drag may move, in map order.
fn movable(doc: &Document, name: &str, props: &[(Id, Reader)]) -> Vec<(Id, DVec3)> {
    if name.starts_with('!') || name.contains('*') {
        return Vec::new();
    }
    let scene = doc.scene();
    doc.entities_named(name)
        .into_iter()
        .filter(|id| !scene.is_brush_entity(*id) && !props.iter().any(|(p, _)| p == id))
        .filter_map(|id| Some((id, scene.entity(id)?.entity.origin().filter(|o| o.is_finite())?)))
        .collect()
}

fn pick(doc: &Document, found: &[(Id, DVec3)], reader: Reader) -> Option<(Id, DVec3)> {
    let fits =
        |(id, _): &&(Id, DVec3)| doc.scene().entity(*id).is_some_and(|n| reader.accepts(&n.entity.classname));
    // vbsp takes the last one of several with the same name, the game the first.
    match reader {
        Reader::Compiler => found.iter().rev().find(fits).copied(),
        Reader::Game => found.iter().find(fits).copied(),
    }
}

/// The light origin of the selection, when every selected object is an entity whose class has the key.
pub fn find(state: &AppState) -> Option<LightPoint> {
    let fgd = state.assets.fgd()?;
    let scene = state.doc.scene();
    let objects = &state.doc.selection().objects;
    let mut props = Vec::with_capacity(objects.len());
    for o in objects {
        let ObjRef::Entity(id) = *o else { return None };
        props.push((id, reader(fgd, &scene.entity(id)?.entity.classname)?));
    }
    let (_, first) = *props.first()?;
    let centers: Vec<DVec3> = props.iter().filter_map(|(id, _)| center(state, *id)).collect();
    let value = props.iter().find_map(|(id, _)| key_value(&scene.entity(*id)?.entity));
    if let Some(value) = value {
        let found = movable(&state.doc, value, &props);
        if let Some((id, pos)) = pick(&state.doc, &found, first).or_else(|| found.first().copied()) {
            let name = scene.entity(id).and_then(|n| n.entity.get("targetname")).unwrap_or(value).trim().to_owned();
            return Some(LightPoint { props, centers, name: Some(name), pos });
        }
    }
    if centers.is_empty() {
        return None;
    }
    // Whole units: a drag in a 2D view keeps the third number, and model bounds have long ones.
    let pos = (centers.iter().sum::<DVec3>() / centers.len() as f64).round();
    Some(LightPoint { props, centers, name: None, pos })
}

/// Same as [`find`], only while the key is the selected line of the entity properties on screen.
pub fn active(state: &AppState) -> Option<LightPoint> {
    if !state.runtime.entities.key_on_screen(KEY, state.frame.index) {
        return None;
    }
    find(state)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Moved {
    pub name: String,
    pub created: Vec<&'static str>,
    /// Vertex lighting was turned off on the props.
    pub vertex: bool,
    /// Other props that use the same point.
    pub shared: usize,
}

fn base_name(e: &Entity) -> String {
    let named = e.get("targetname").map(str::trim).filter(|n| !n.is_empty());
    let raw = named.unwrap_or_else(|| {
        let model = e.get("model").unwrap_or("").trim();
        let file = model.rsplit(['/', '\\']).next().unwrap_or("");
        file.rsplit_once('.').map_or(file, |(stem, _)| stem)
    });
    let clean: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c.to_ascii_lowercase() } else { '_' })
        .take(MAX_NAME)
        .collect();
    // rock01, rock_1 and rock01a all give rock.
    let digits = |s: &str| s.ends_with(|c: char| c.is_ascii_digit());
    let mut s = clean.as_str();
    if let Some(head) = s.strip_suffix(|c: char| c.is_ascii_lowercase()).filter(|h| digits(h)) {
        s = head;
    }
    let s = s.trim_end_matches(|c: char| c.is_ascii_digit()).trim_matches('_');
    if s.is_empty() { "prop".to_owned() } else { s.to_owned() }
}

fn unique_name(doc: &Document, prop: Id) -> String {
    let scene = doc.scene();
    let base = scene.entity(prop).map_or_else(|| "prop".to_owned(), |n| base_name(&n.entity));
    let used: HashSet<String> = scene
        .entities()
        .values()
        .flat_map(|n| [n.entity.get("targetname"), n.entity.get(KEY)])
        .flatten()
        .map(|n| n.trim().to_ascii_lowercase())
        .collect();
    let mut i = 1usize;
    loop {
        let name = format!("{base}_light_{i}");
        if !used.contains(&name) {
            return name;
        }
        i += 1;
    }
}

/// A name that is in the key but on no entity: the new point takes it.
fn dangling_name(doc: &Document, props: &[(Id, Reader)]) -> Option<String> {
    let scene = doc.scene();
    let name = props.iter().find_map(|(id, _)| key_value(&scene.entity(*id)?.entity))?;
    let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    (plain && doc.entities_named(name).is_empty()).then(|| name.to_owned())
}

/// Puts the light origin of `point` at `pos`: one undo step for all it makes and changes.
pub fn apply(doc: &mut Document, fgd: &ResolvedFgd, point: &LightPoint, pos: DVec3) -> EditResult<Moved> {
    let selection = doc.selected_objects();
    doc.transaction(LABEL, |doc| {
        let moved = apply_inner(doc, fgd, point, pos)?;
        // A new entity takes the selection: the props keep it, with their properties.
        doc.set_selection(&selection);
        Ok::<_, EditError>(moved)
    })
}

fn apply_inner(doc: &mut Document, fgd: &ResolvedFgd, point: &LightPoint, pos: DVec3) -> EditResult<Moved> {
    let props = &point.props;
    let ids: Vec<Id> = props.iter().map(|(id, _)| *id).collect();
    let Some(first) = ids.first().copied() else { return Ok(Moved::default()) };
    let found = point.name.as_deref().map(|n| movable(doc, n, props)).unwrap_or_default();
    let name = match &point.name {
        Some(name) if !found.is_empty() => name.clone(),
        _ => dangling_name(doc, props).unwrap_or_else(|| unique_name(doc, first)),
    };
    let mut out = Moved { name: name.clone(), ..Moved::default() };

    // Twins stand at the same place: an info_lighting for the compiler and an info_target for the game.
    let mut move_ids: Vec<Id> = found
        .iter()
        .filter(|(id, at)| {
            at.distance(point.pos) < SAME_PLACE
                && doc.scene().entity(*id).is_some_and(|n| is_point_class(&n.entity.classname))
        })
        .map(|(id, _)| *id)
        .collect();
    let groups = doc.visgroups_of(&ids.iter().map(|id| ObjRef::Entity(*id)).collect::<Vec<_>>());
    for reader in [Reader::Compiler, Reader::Game] {
        if !props.iter().any(|(_, r)| *r == reader) {
            continue;
        }
        if let Some((id, _)) = pick(doc, &found, reader) {
            if !move_ids.contains(&id) {
                move_ids.push(id);
            }
            continue;
        }
        let mut keys = fgd.class(reader.class()).map(|c| c.default_keyvalues()).unwrap_or_default();
        keys.retain(|(k, _)| !k.eq_ignore_ascii_case("targetname") && !k.eq_ignore_ascii_case("origin"));
        keys.insert(0, ("targetname".to_owned(), name.clone()));
        let id = doc.create_point_entity(reader.class(), pos, &keys)?;
        for g in &groups {
            doc.add_to_visgroup(*g, &[ObjRef::Entity(id)])?;
        }
        out.created.push(reader.class());
    }
    let origin = hp_vmf::fmt_vec3(pos);
    doc.set_entity_key(&move_ids, "origin", &origin)?;

    // vbsp compares the names letter by letter, so the key gets the exact spelling.
    let attached = doc.set_entity_key(&ids, KEY, &name)? > 0 || !out.created.is_empty();
    if attached {
        // The baked vertex light would hide the light of the point.
        let has_key = |id: Id| {
            let class = doc.scene().entity(id).and_then(|n| fgd.class(&n.entity.classname));
            class.is_some_and(|c| c.property(VERTEX_KEY).is_some())
        };
        let statics: Vec<Id> = ids.iter().copied().filter(|id| has_key(*id)).collect();
        out.vertex = doc.set_entity_key(&statics, VERTEX_KEY, "1")? > 0;
    }
    out.shared = doc
        .scene()
        .entities()
        .iter()
        .filter(|(id, n)| !ids.contains(id) && key_value(&n.entity).is_some_and(|v| v.eq_ignore_ascii_case(&name)))
        .count();
    Ok(out)
}

/// The status line after a drag; `None` when there is nothing to say.
pub fn moved_text(m: &Moved) -> Option<String> {
    let mut parts = Vec::new();
    if !m.created.is_empty() {
        parts.push(tf!("light_origin.created", m.created.join(" + "), m.name));
    }
    if m.vertex {
        parts.push(t!("light_origin.vertex_off").to_owned());
    }
    if m.shared > 0 {
        parts.push(tf!("light_origin.shared", m.shared, m.name));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub cleared: usize,
    pub deleted: Vec<String>,
    /// Names of points that stay because something else uses them.
    pub kept: Vec<String>,
}

fn names_it(value: &str, name: &str) -> bool {
    value.split([',', ' ', ';', '\u{1b}']).map(str::trim).any(|v| {
        v.eq_ignore_ascii_case(name)
            || v.split_once('*').is_some_and(|(head, _)| {
                !head.is_empty() && name.get(..head.len()).is_some_and(|n| n.eq_ignore_ascii_case(head))
            })
    })
}

fn is_used(doc: &Document, name: &str, points: &[Id]) -> bool {
    let conns = |e: &Entity| e.connections.iter().any(|c| names_it(&c.target, name) || names_it(&c.param, name));
    let scene = doc.scene();
    conns(scene.world())
        || scene.entities().iter().any(|(id, n)| {
            let e = &n.entity;
            if points.contains(id) {
                // Outputs or a parent were added by hand: it does more than hold the light.
                return !e.connections.is_empty() || e.get("parentname").is_some_and(|p| !p.trim().is_empty());
            }
            conns(e) || e.props.iter().any(|(_, v)| names_it(v, name))
        })
}

/// Clears the key of these entities and deletes the point it named when nothing else uses it, as one undo step.
pub fn remove(doc: &mut Document, ids: &[Id]) -> EditResult<Removed> {
    let mut names: Vec<String> = Vec::new();
    for id in ids {
        if let Some(v) = doc.scene().entity(*id).and_then(|n| key_value(&n.entity))
            && !names.iter().any(|n| n.eq_ignore_ascii_case(v))
        {
            names.push(v.to_owned());
        }
    }
    doc.transaction(REMOVE_LABEL, |doc| {
        let mut out = Removed { cleared: doc.remove_entity_key(ids, KEY)?, ..Removed::default() };
        for name in names {
            let mut points = doc.entities_named(&name);
            points.retain(|id| {
                !doc.scene().is_brush_entity(*id)
                    && doc.scene().entity(*id).is_some_and(|n| is_point_class(&n.entity.classname))
            });
            if points.is_empty() {
                continue;
            }
            if is_used(doc, &name, &points) {
                out.kept.push(name);
            } else {
                doc.delete(&points.iter().map(|id| ObjRef::Entity(*id)).collect::<Vec<_>>())?;
                out.deleted.push(name);
            }
        }
        Ok::<_, EditError>(out)
    })
}

pub fn removed_text(r: &Removed) -> Option<String> {
    let mut parts = Vec::new();
    if !r.deleted.is_empty() {
        parts.push(tf!("light_origin.removed", r.deleted.join(", ")));
    }
    if !r.kept.is_empty() {
        parts.push(tf!("light_origin.kept", r.kept.join(", ")));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The first of these entities whose key names an entity its reader cannot use, as text.
pub fn wrong_target(doc: &Document, fgd: &ResolvedFgd, ids: &[Id]) -> Option<String> {
    ids.iter().find_map(|id| {
        let e = &doc.scene().entity(*id)?.entity;
        let reader = reader(fgd, &e.classname)?;
        let name = key_value(e)?;
        let named = doc.entities_named(name);
        let classes: Vec<&str> =
            named.iter().filter_map(|t| Some(doc.scene().entity(*t)?.entity.classname.as_str())).collect();
        if classes.is_empty() || classes.iter().any(|c| reader.accepts(c)) {
            return None;
        }
        Some(match reader {
            Reader::Compiler => tf!("light_origin.static_needs", e.classname, name, classes[0]),
            Reader::Game => tf!("light_origin.game_needs", e.classname, name),
        })
    })
}

/// A compiled prop with a point but with vertex lighting still on: the point has little effect.
pub fn vertex_hides_point(doc: &Document, fgd: &ResolvedFgd, ids: &[Id]) -> bool {
    ids.iter().filter_map(|id| doc.scene().entity(*id)).any(|n| {
        let e = &n.entity;
        key_value(e).is_some()
            && reader(fgd, &e.classname) == Some(Reader::Compiler)
            && e.get(VERTEX_KEY).is_none_or(|v| v.trim() != "1")
    })
}

pub const TR: TrTable = &[
    ("light_origin.created", "Light origin: new {0} \"{1}\".", "Origine de la lumière : nouveau {0} « {1} »."),
    (
        "light_origin.vertex_off",
        "Disable Vertex lighting is now Yes, so the Final compile uses the point.",
        "Désactiver l'éclairage par sommet est maintenant sur Oui, pour que la compilation finale utilise le point.",
    ),
    (
        "light_origin.shared",
        "Other props that use {1} and follow it: {0}.",
        "Autres props qui utilisent {1} et le suivent : {0}.",
    ),
    ("light_origin.removed", "Light origin removed: {0}.", "Origine de la lumière supprimée : {0}."),
    (
        "light_origin.kept",
        "Key cleared. {0} stays: something else uses it.",
        "Clé vidée. {0} reste : autre chose l'utilise.",
    ),
    (
        "light_origin.remove_tip",
        "Remove the light origin: clears the key, and deletes the point if nothing else uses it",
        "Supprimer l'origine de la lumière : vide la clé et supprime le point si rien d'autre ne l'utilise",
    ),
    (
        "light_origin.drag",
        "Drag the blue circle in a view to where the light should come from.",
        "Glissez le cercle bleu dans une vue vers l'endroit d'où la lumière doit venir.",
    ),
    (
        "light_origin.hint",
        "Light origin: drag the circle to where the light should come from (Alt: no snap).",
        "Origine de la lumière : glissez le cercle vers l'endroit d'où la lumière doit venir (Alt : sans magnétisme).",
    ),
    (
        "light_origin.hint_drag",
        "Light origin at {0}. Alt: no snap, Esc: cancel.",
        "Origine de la lumière en {0}. Alt : sans magnétisme, Échap : annuler.",
    ),
    (
        "light_origin.game_needs",
        "{0} finds no light origin in the game: {1} is an info_lighting, which the compile deletes. Drag the circle to add an info_target.",
        "{0} ne trouve pas d'origine de lumière dans le jeu : {1} est un info_lighting, que la compilation supprime. Glissez le cercle pour ajouter un info_target.",
    ),
    (
        "light_origin.static_needs",
        "The compile reads only info_lighting for {0}: {1} is {2}. Drag the circle to add one.",
        "La compilation ne lit que info_lighting pour {0} : {1} est {2}. Glissez le cercle pour en ajouter un.",
    ),
    (
        "light_origin.vertex_on",
        "Disable Vertex lighting is No: the Final compile lights each corner and the point has little effect.",
        "Désactiver l'éclairage par sommet est sur Non : la compilation finale éclaire chaque sommet et le point a peu d'effet.",
    ),
];

#[cfg(test)]
#[path = "light_origin_tests.rs"]
mod tests;
