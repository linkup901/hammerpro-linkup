//! CSEET: live lighting checks (from the Map Audit Tool's light consistency and tonemap reports): lights of
//! one switch group with another colour or brightness, lights with no falloff set, and env_tonemap_controller
//! settings that cannot work.

use super::checks::problem;
use super::snapshot::MapSnapshot;
use crate::light_audit;
use crate::problems::{Problem, Severity};
use crate::selection::ObjRef;

pub(crate) fn check_lights(snap: &MapSnapshot, out: &mut Vec<Problem>) {
    let ents = || snap.entities.iter().map(|r| &r.entity);
    let c = light_audit::consistency(ents());
    if !c.mismatches.is_empty() {
        let mut ids: Vec<u32> = c.mismatches.iter().map(|m| m.id).collect();
        ids.sort_unstable();
        ids.dedup();
        let groups = {
            let mut g: Vec<&str> = c.mismatches.iter().map(|m| m.group.as_str()).collect();
            g.sort_unstable();
            g.dedup();
            g.len()
        };
        out.push(
            problem(
                Severity::Warning,
                "light_group_mismatch",
                format!(
                    "{} lights differ in colour or brightness from the other lights of their switch group (same \
                     targetname or style; {groups} groups): one switch turns on mismatched lights",
                    ids.len()
                ),
                ids.iter().map(|i| ObjRef::Entity(*i)).collect(),
                true,
            )
            .with_args(vec![ids.len().to_string(), groups.to_string()]),
        );
    }
    if !c.no_falloff.is_empty() {
        let n = c.no_falloff.len();
        out.push(
            problem(
                Severity::Info,
                "light_no_falloff",
                format!("{n} lights have no falloff set (no attenuation and no distances): the compiler assumes quadratic"),
                c.no_falloff.iter().map(|i| ObjRef::Entity(*i)).collect(),
                true,
            )
            .with_args(vec![n.to_string()]),
        );
    }
    for issue in light_audit::tonemap(ents()).issues {
        if issue.severity == Severity::Info {
            continue;
        }
        out.push(
            problem(issue.severity, "tonemap_settings", issue.message, issue.objects.into_iter().map(ObjRef::Entity).collect(), false)
                .with_args(vec![issue.code.to_owned()]),
        );
    }
}
