//! CSEET: what the Lighting audit window and the lighting audit MCP tools share, so both show the same
//! numbers: the reports of `hp_editor::light_audit` for the open map, the mergeable lights of Optimize the
//! map, the glow suggestions with the map's settings, and the double-glow warning.

use glam::DVec3;
use hp_editor::light_audit::{ConsistencyReport, GlowOptions, GlowSuggestion, TonemapReport, UsageReport};
use hp_editor::optimize::lights::LightFix;

use crate::AppState;

/// What `glow_sprites` says when the compile options also add glow halos.
pub const DOUBLE_GLOW_WARNING: &str = "The compile options have ray tracing glow halos on (-rtglow, compile option \
    rt_glow): a lamp that also gets a glow sprite glows twice. Use one of the two: turn rt_glow off \
    (set_compile_options) or leave out the glow sprites (strip: true removes them).";

/// True when the compile options add glow halos around strong lights (ray tracing on, with `-rtglow`).
pub fn rt_glow_on(state: &AppState) -> bool {
    let rt = &state.settings.compile.raytracing;
    rt.on && rt.glow
}

/// True when glow sprites and the compile's glow halos would both show: `-rtglow` is on and the glow tool
/// adds sprites (not small lights) or the map already has some of its sprites.
pub fn double_glow(state: &AppState, opts: &GlowOptions) -> bool {
    rt_glow_on(state) && (opts.sprites || !state.doc.tagged_entities(&opts.tag_key).is_empty())
}

/// The glow suggestions of the open map: light-emitting props (by `words`, else the map's lighting audit
/// settings, else the built-in lamp words) with no glow near the top of their model.
pub fn glow_suggestions(state: &AppState, opts: &GlowOptions, words: &[String]) -> Vec<GlowSuggestion> {
    let settings = state.doc.light_audit_settings();
    let emits = |m: &str| {
        if words.is_empty() {
            settings.emits(m)
        } else {
            let name = m.rsplit(['/', '\\']).next().unwrap_or(m).to_ascii_lowercase();
            words.iter().any(|w| name.contains(w.as_str()))
        }
    };
    let anchor = |e: &hp_vmf::Entity| {
        state.assets.entity_bounds(e).map(|b| DVec3::new((b.min.x + b.max.x) * 0.5, (b.min.y + b.max.y) * 0.5, b.max.z))
    };
    state.doc.glow_suggestions(opts, &emits, &anchor)
}

/// Every section of the lighting audit that needs no compiled map, for one scene revision.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub revision: u64,
    pub consistency: ConsistencyReport,
    pub usage: UsageReport,
    /// The merge fixes of `usage.mergeable` (Optimize the map's `light_redundant`).
    pub merges: Vec<LightFix>,
    pub tonemap: TonemapReport,
    pub glow: Vec<GlowSuggestion>,
    pub glow_options: GlowOptions,
    /// Entities carrying the glow tag (what the glow tool added).
    pub glow_tagged: usize,
    pub rt_glow: bool,
    pub double_glow: bool,
}

pub fn summary(state: &AppState) -> Summary {
    let glow_options = state.doc.light_audit_settings().glow;
    Summary {
        revision: state.doc.scene_revision(),
        consistency: state.doc.light_consistency(),
        usage: state.doc.light_usage(state.runtime.health.profile.max_switchable_lights()),
        merges: state.doc.light_merge_fixes(),
        tonemap: state.doc.tonemap_report(),
        glow: glow_suggestions(state, &glow_options, &[]),
        glow_tagged: state.doc.tagged_entities(&glow_options.tag_key).len(),
        rt_glow: rt_glow_on(state),
        double_glow: double_glow(state, &glow_options),
        glow_options,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::test_state;

    fn kv(k: &str, v: &str) -> (String, String) {
        (k.to_owned(), v.to_owned())
    }

    #[test]
    fn double_glow_needs_rtglow_and_sprites() {
        let mut s = test_state();
        let sprites = GlowOptions::default();
        let lights = GlowOptions { sprites: false, ..GlowOptions::default() };
        assert!(!rt_glow_on(&s) && !double_glow(&s, &sprites), "off by default");
        s.settings.compile.raytracing.glow = true;
        assert!(!rt_glow_on(&s), "-rtglow does nothing without ray tracing");
        s.settings.compile.raytracing.on = true;
        assert!(rt_glow_on(&s) && double_glow(&s, &sprites));
        assert!(!double_glow(&s, &lights), "small baked lights are not a second glow");
        s.doc.create_point_entity("env_sprite", DVec3::ZERO, &[kv(&lights.tag_key, "1")]).unwrap();
        assert!(double_glow(&s, &lights), "sprites the tool added earlier are");
        s.settings.compile.raytracing.glow = false;
        assert!(!double_glow(&s, &sprites));
    }

    #[test]
    fn summary_follows_the_map() {
        let mut s = test_state();
        let before = summary(&s);
        s.doc.create_point_entity("prop_static", DVec3::new(4000.0, 4000.0, 0.0), &[kv("model", "models/props/wall_sconce01.mdl")]).unwrap();
        s.doc.create_point_entity("light", DVec3::new(5000.0, 0.0, 64.0), &[kv("_light", "255 255 255 200")]).unwrap();
        s.doc.create_point_entity("light", DVec3::new(5008.0, 0.0, 64.0), &[kv("_light", "255 255 255 200")]).unwrap();
        let after = summary(&s);
        assert_ne!(before.revision, after.revision);
        assert_eq!(after.glow.len(), before.glow.len() + 1, "the sconce is a lamp by the one word list");
        assert_eq!(after.merges.len(), before.merges.len() + 1);
        assert_eq!(after.usage.mergeable.len(), after.merges.len());
        let own = glow_suggestions(&s, &after.glow_options, &["crate".to_owned()]);
        assert!(own.iter().all(|g| g.model.contains("crate")));
    }
}