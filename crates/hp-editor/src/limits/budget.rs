//! CSEET: budget-near-limit warnings. When an edit raises a limit that is already close to its
//! maximum, the editor shows a popup naming the limit and how much the edit added. This module
//! holds the pure logic (which rises to report, and when a mute has run out); the app keeps the
//! per-map mute state in the map's sidecar and draws the dialog. Nothing here is game specific:
//! the maximums come from the active `LimitProfile`.

use super::{Limit, LimitProfile, LimitUse};

/// A limit at or above this share of its maximum counts as "near the limit".
pub const BUDGET_NEAR: f64 = 0.85;

/// How long "Snooze for 1 hour" mutes the popup, in seconds.
pub const SNOOZE_SECS: u64 = 3600;

/// One limit an edit raised while it is near its maximum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BudgetRise {
    pub limit: Limit,
    pub before: u64,
    pub after: u64,
    pub max: u64,
}

impl BudgetRise {
    pub fn delta(&self) -> u64 {
        self.after.saturating_sub(self.before)
    }

    pub fn fraction(&self) -> f64 {
        if self.max == 0 { 0.0 } else { self.after as f64 / self.max as f64 }
    }
}

/// Limits that went up from `before` to `after` and now use at least `near` of their maximum.
/// Limits without a maximum (max 0: not a limit for this profile) never count. A limit missing
/// from `before` is not reported: there is nothing to compare against (first result after a load).
pub fn budget_rises(before: &[LimitUse], after: &[LimitUse], near: f64) -> Vec<BudgetRise> {
    let mut out: Vec<BudgetRise> = after
        .iter()
        .filter(|a| a.max > 0 && a.fraction() >= near)
        .filter_map(|a| {
            let b = before.iter().find(|b| b.limit == a.limit)?;
            (a.used > b.used).then_some(BudgetRise { limit: a.limit, before: b.used, after: a.used, max: a.max })
        })
        .collect();
    out.sort_by(|x, y| y.fraction().total_cmp(&x.fraction()));
    out
}

/// Is the popup muted: never again for this map, or snoozed until `snooze_until` (Unix seconds)?
pub fn budget_muted(never: bool, snooze_until: u64, now: u64) -> bool {
    never || now < snooze_until
}

/// The one displacement maximum of the editor (Budget panel, Map information, near-limit popup, the Mesh to
/// displacement dialog and MCP). It comes from the active limit profile:
/// - the Automatic profile follows the game: `game_max` is what that game's engine loads
///   (`hp_fs::games::displacement_limit`: 2048, 16384 for Garry's Mod, 32768 for CS:S, DoD:S and HL2:DM);
/// - a profile picked by hand keeps its own maximum, but never more than the game loads.
/// A side without a number (0) leaves the other one.
pub fn displacement_max(profile: LimitProfile, hand_picked: bool, game_max: u64) -> u64 {
    let own = profile.max(Limit::Displacements);
    match (hand_picked, own, game_max) {
        (_, _, 0) => own,
        (false, _, g) | (true, 0, g) => g,
        (true, p, g) => p.min(g),
    }
}

/// Give the Displacements row of a limit list the maximum of [`displacement_max`] (0: leave it).
pub fn cap_displacements(limits: &mut [LimitUse], max: u64) {
    if max > 0 {
        for l in limits.iter_mut().filter(|l| l.limit == Limit::Displacements) {
            l.max = max;
        }
    }
}

/// Undo steps whose own dialog already warned about the displacement maximum (Mesh to displacement and
/// Tile displacements from selection show a toast after Create).
pub const DISPLACEMENT_WARNED_STEPS: [&str; 2] = ["Mesh to displacement", "Tile displacements from selection"];

/// Drop the Displacements rise when the edit that caused it is one of [`DISPLACEMENT_WARNED_STEPS`]: the user
/// was told once already. Other limits the same edit raised stay.
pub fn without_warned(mut rises: Vec<BudgetRise>, last_step: Option<&str>) -> Vec<BudgetRise> {
    if last_step.is_some_and(|s| DISPLACEMENT_WARNED_STEPS.contains(&s)) {
        rises.retain(|r| r.limit != Limit::Displacements);
    }
    rises
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(limit: Limit, used: u64, max: u64) -> LimitUse {
        LimitUse { limit, used, max, top: Vec::new() }
    }

    #[test]
    fn rises_near_the_limit_are_reported_with_their_delta() {
        let before = [u(Limit::Displacements, 1940, 2048), u(Limit::Edicts, 1000, 2048)];
        let after = [u(Limit::Displacements, 1947, 2048), u(Limit::Edicts, 1100, 2048)];
        let r = budget_rises(&before, &after, BUDGET_NEAR);
        assert_eq!(r.len(), 1, "edicts rose but are far from the limit");
        assert_eq!(r[0].limit, Limit::Displacements);
        assert_eq!(r[0].delta(), 7);
    }

    #[test]
    fn crossing_into_the_near_band_counts_and_falls_do_not() {
        let before = [u(Limit::Texinfo, 10000, 12288), u(Limit::Lightmaps, 900, 1000)];
        let after = [u(Limit::Texinfo, 10500, 12288), u(Limit::Lightmaps, 890, 1000)];
        let r = budget_rises(&before, &after, BUDGET_NEAR);
        assert_eq!(r.iter().map(|r| r.limit).collect::<Vec<_>>(), vec![Limit::Texinfo]);
    }

    #[test]
    fn no_maximum_or_no_previous_result_means_no_popup() {
        let after = [u(Limit::Hunk, 999, 0), u(Limit::Edicts, 2000, 2048)];
        assert!(budget_rises(&[u(Limit::Hunk, 1, 0)], &after, BUDGET_NEAR).is_empty());
        assert!(budget_rises(&[], &after, BUDGET_NEAR).is_empty());
    }

    #[test]
    fn worst_rise_comes_first() {
        let before = [u(Limit::Edicts, 1800, 2048), u(Limit::Displacements, 2000, 2048)];
        let after = [u(Limit::Edicts, 1801, 2048), u(Limit::Displacements, 2001, 2048)];
        let r = budget_rises(&before, &after, BUDGET_NEAR);
        assert_eq!(r[0].limit, Limit::Displacements);
    }

    #[test]
    fn mute_never_and_snooze() {
        assert!(!budget_muted(false, 0, 100));
        assert!(budget_muted(false, 100 + SNOOZE_SECS, 100 + SNOOZE_SECS - 1));
        assert!(!budget_muted(false, 100 + SNOOZE_SECS, 100 + SNOOZE_SECS));
        assert!(budget_muted(true, 0, u64::MAX));
    }

    #[test]
    fn one_displacement_maximum_from_the_profile_and_the_game() {
        use LimitProfile::{Gmod64, PlusPlus, Stock};
        // Automatic profile: what the game loads.
        assert_eq!(displacement_max(Stock, false, 2_048), 2_048, "SDK 2013");
        assert_eq!(displacement_max(Gmod64, false, 16_384), 16_384, "Garry's Mod");
        assert_eq!(displacement_max(Stock, false, 32_768), 32_768, "CS:S, DoD:S, HL2:DM");
        // Picked by hand: the profile's own number, never above the game's.
        assert_eq!(displacement_max(PlusPlus, true, 2_048), 2_048, "VBSP++ on SDK 2013 still loads 2048");
        assert_eq!(displacement_max(Stock, true, 32_768), 2_048, "Valve's limits asked for");
        assert_eq!(displacement_max(Gmod64, true, 32_768), 16_384);
        assert_eq!(displacement_max(Gmod64, true, 0), 16_384, "no game number");
        let mut uses = vec![u(Limit::Displacements, 1800, 2048), u(Limit::Brushes, 10, 8192)];
        cap_displacements(&mut uses, 32_768);
        assert_eq!((uses[0].max, uses[1].max), (32_768, 8192));
        cap_displacements(&mut uses, 0);
        assert_eq!(uses[0].max, 32_768);
    }

    #[test]
    fn a_step_that_warned_itself_does_not_raise_the_displacement_popup() {
        let before = [u(Limit::Displacements, 1700, 2048), u(Limit::Brushes, 7000, 8192)];
        let after = [u(Limit::Displacements, 1900, 2048), u(Limit::Brushes, 7100, 8192)];
        let rises = budget_rises(&before, &after, BUDGET_NEAR);
        assert_eq!(rises.len(), 2);
        for step in DISPLACEMENT_WARNED_STEPS {
            let left = without_warned(rises.clone(), Some(step));
            assert_eq!(left.iter().map(|r| r.limit).collect::<Vec<_>>(), vec![Limit::Brushes], "{step}");
        }
        assert_eq!(without_warned(rises.clone(), Some("Subdivide")).len(), 2);
        assert_eq!(without_warned(rises.clone(), Some("MCP: mesh to displacement")).len(), 2, "no toast over MCP");
        assert_eq!(without_warned(rises, None).len(), 2);
    }
}
