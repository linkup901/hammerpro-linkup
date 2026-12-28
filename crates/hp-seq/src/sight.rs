//! When an NPC of SDK 2013 (singleplayer) sees the player, and the `ai_script_conditions` entity.
//!
//! What the game does for the player (`ai_senses.cpp`, `basecombatcharacter.cpp`, `baseentity.cpp`):
//!
//! 1. The feet of the player must be closer to the origin of the NPC than its look distance: 2048 units, or 6000 with
//!    the "long visibility" spawnflag (`LookForHighPriorityEntities`, `ai_senses.cpp:388`; `NPCInit`,
//!    `ai_basenpc.cpp:6853`).
//! 2. The player must be inside the view cone, measured flat: the cone is infinitely tall (`FInViewCone`,
//!    `basecombatcharacter.cpp:524`).
//! 3. One line, from the eyes of the NPC to the eyes of the player, must be clear (`FVisible`, `baseentity.cpp:2770`).
//!    No other point of the body is tested: a player whose head is hidden is not seen.
//!
//! The light on the player plays no part. The gag spawnflag (2) only silences the NPC, and "wait for script" (128) does
//! not blind it. "Ignore unseen enemies" makes an NPC forget an enemy after 0.4 seconds out of sight
//! (`ai_basenpc.cpp:7733`); it does not change what is seen. Tests are repeated about every 0.15 seconds in the game.

use glam::DVec3;

use crate::actor::{Blocker, SceneWorld};
use crate::ain::Hull;

/// `SF_NPC_WAIT_TILL_SEEN`, `ai_basenpc.h:140`.
pub const SF_WAIT_TILL_SEEN: u32 = 1 << 0;
/// `SF_NPC_START_EFFICIENT`, `ai_basenpc.h:144`.
pub const SF_START_EFFICIENT: u32 = 1 << 4;
/// `SF_NPC_LONG_RANGE`, `ai_basenpc.h:148`.
pub const SF_LONG_RANGE: u32 = 1 << 8;
/// `SF_ANTLION_WORKER`, `npc_antlion.h:69`.
const SF_ANTLION_WORKER: u32 = 1 << 18;
/// `SF_METROPOLICE_MID_RANGE_ATTACK`, `npc_metropolice.cpp:34`.
const SF_METROPOLICE_MID_RANGE: u32 = 0x0200_0000;

/// Eyes of the player above the feet, `gamerules.cpp:46` and `:53`.
pub const PLAYER_EYE_STANDING: f64 = 64.0;
pub const PLAYER_EYE_CROUCHING: f64 = 28.0;
/// The view cone of the player when an NPC waits to be seen, `player.cpp:4942`.
const PLAYER_CONE_DOT: f64 = 0.766;

/// Eyes of a crouching NPC (`GetCrouchEyeOffset`, `ai_basenpc.h:2000`, and `npc_combine.cpp:52`). Use it as
/// [`SightRules::eye_offset`] while the NPC crouches.
pub const NPC_EYE_CROUCHING: DVec3 = DVec3::new(0.0, 0.0, 40.0);

/// Where the eyes of the player are.
pub fn player_eye(feet: DVec3, crouching: bool) -> DVec3 {
    feet + DVec3::Z * if crouching { PLAYER_EYE_CROUCHING } else { PLAYER_EYE_STANDING }
}

/// Whether an NPC looks around at all.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Attention {
    #[default]
    Awake,
    /// Spawnflag 1: blind until the player looks at it. See [`player_notices`]; set to `Awake` once that is true.
    WaitsTillSeen,
    /// Spawnflag 16 "efficient": never looks (`GatherConditions`, `ai_basenpc.cpp:4667`).
    Efficient,
    /// `sleepstate` 3: sleeps until the Wake input, or until the player is within this distance (0: only the input).
    ///
    /// The sleep states that end by themselves are left out as they do not change the result: a player with a clear
    /// line to the NPC also wakes it (`UpdateSleepState`, `ai_basenpc.cpp:3353`).
    Asleep { wake_radius: f64 },
    /// An antlion that starts burrowed sees nothing until it comes out (`npc_antlion.cpp:3379`).
    Burrowed,
}

/// How an NPC sees.
#[derive(Clone, Debug, PartialEq)]
pub struct SightRules {
    /// The feet of the player must be closer than this to the origin of the NPC.
    pub distance: f64,
    /// Cosine of half the view cone (`m_flFieldOfView`); -1 sees all around.
    pub cone_dot: f64,
    /// Eyes from the origin of the NPC; the game does not turn this with the NPC.
    pub eye_offset: DVec3,
    /// The "long visibility" spawnflag.
    pub long_range: bool,
    /// Closer than this the view cone is not tested (vortigaunts and Alyx); 0 for the others.
    pub all_round: f64,
    /// Does not see a player this much higher or lower (fast headcrabs that are not in combat).
    pub height_limit: Option<f64>,
    pub attention: Attention,
    /// False when the class is not in the table: the cone and the eyes are then only a guess.
    pub known_class: bool,
}

impl SightRules {
    /// The rules of a freshly spawned NPC. `key` gives the keyvalues of the entity by their FGD name.
    ///
    /// The eye heights are the `$eyeposition` of the stock HL2 and episode models, except for soldiers, where the code
    /// fixes them (`npc_combine.cpp:50`); 70 for Magnusson and generic actors and 24 for the fast zombie torso are
    /// guesses. For another model put its own `$eyeposition` in [`SightRules::eye_offset`].
    /// Human NPCs in view of the player look from the "eyes" attachment of the model as it is animated
    /// (`ai_baseactor.cpp:707`), soldiers excepted.
    pub fn for_class(class: &str, spawnflags: u32, key: &dyn Fn(&str) -> Option<String>) -> SightRules {
        let class = class.to_ascii_lowercase();
        let has = |flag: u32| spawnflags & flag != 0;
        let mut long_range = has(SF_LONG_RANGE);
        // The cone comes from the Spawn of each class.
        let known = match class.as_str() {
            // npc_combine.cpp:313 and :50.
            "npc_combine_s" | "npc_combine" => Some((-0.2, 66.0)),
            // npc_metropolice.cpp:649.
            "npc_metropolice" => Some((-0.2, 72.0)),
            // npc_playercompanion.cpp:210.
            "npc_citizen" | "npc_barney" | "npc_fisherman" => Some((0.02, 70.0)),
            "npc_alyx" => Some((0.02, 65.0)),
            "npc_vortigaunt" => Some((0.02, 43.0)),
            // npc_monk.cpp:274.
            "npc_monk" => Some((-0.707, 70.0)),
            "npc_eli" | "npc_kleiner" | "npc_breen" | "npc_gman" | "npc_magnusson" | "npc_dog" => Some((0.5, 70.0)),
            "npc_mossman" => Some((0.5, 65.0)),
            "generic_actor" | "monster_generic" => Some((0.5, 70.0)),
            // npc_zombie.cpp:285, npc_fastzombie.cpp:674, npc_PoisonZombie.cpp:297, npc_zombine.cpp:215.
            "npc_zombie" | "npc_fastzombie" | "npc_poisonzombie" | "npc_zombine" => Some((0.2, 64.0)),
            "npc_zombie_torso" | "npc_fastzombie_torso" => Some((0.2, 24.0)),
            // npc_headcrab.cpp:255.
            "npc_headcrab" | "npc_headcrab_fast" | "npc_headcrab_black" | "npc_headcrab_poison" => Some((0.5, 16.0)),
            // VIEW_FIELD_WIDE while it has no enemy, npc_antlion.cpp:561 and util.h:178.
            "npc_antlion" => Some((-0.7, 24.0)),
            // npc_antlionguard.cpp:84.
            "npc_antlionguard" => Some((-0.4, 90.0)),
            // npc_hunter.cpp:160.
            "npc_hunter" => Some((0.0, 80.0)),
            // npc_stalker.cpp:283.
            "npc_stalker" => Some((0.1, 73.0)),
            // npc_rollermine.cpp:557.
            "npc_rollermine" => Some((-1.0, 0.0)),
            // npc_manhack.cpp:2391.
            "npc_manhack" => Some((-1.0, 2.0)),
            // npc_turret_floor.cpp:303 and npc_turret_floor.h:163.
            "npc_turret_floor" => Some((0.4, 58.0)),
            // npc_enemyfinder.cpp:178 and :197: the cone is a keyvalue, and the eyes are at the origin.
            "npc_enemyfinder" => {
                let cone = number(key, "FieldOfView", 0.0);
                Some((if cone < -1.0 { 0.5 } else { cone.min(1.0) }, 0.0))
            }
            _ => None,
        };
        let (mut cone_dot, mut eye) = known.unwrap_or((0.5, 64.0));
        let mut distance = None;
        let mut attention = Attention::Awake;
        let burrowed = number(key, "startburrowed", 0.0) != 0.0;
        match class.as_str() {
            "npc_antlion" => {
                if has(SF_ANTLION_WORKER) {
                    // npc_antlion.cpp:278 and :337.
                    long_range = true;
                    eye = 32.0;
                }
                if burrowed {
                    attention = Attention::Burrowed;
                }
            }
            // A burrowed headcrab looks all around, npc_headcrab.cpp:708.
            c if c.starts_with("npc_headcrab") && burrowed => cone_dot = -1.0,
            // npc_metropolice.cpp:670.
            "npc_metropolice" if has(SF_METROPOLICE_MID_RANGE) => distance = Some(3500.0),
            // npc_stalker.cpp:305.
            "npc_stalker" => distance = Some(3599.0),
            // npc_rollermine.cpp:577.
            "npc_rollermine" => distance = Some(2048.0),
            // npc_turret_floor.cpp:1424.
            "npc_turret_floor" => distance = Some(1200.0),
            // npc_enemyfinder.cpp:198.
            "npc_enemyfinder" => distance = Some(number(key, "MaxSearchDist", 0.0)).filter(|&d| d != 0.0),
            _ => {}
        }
        if has(SF_WAIT_TILL_SEEN) {
            attention = Attention::WaitsTillSeen;
        }
        if number(key, "sleepstate", 0.0) == 3.0 {
            let radius = number(key, "wakeradius", 0.0);
            // The game ignores a radius up to 0.1 (ai_basenpc.cpp:3371).
            attention = Attention::Asleep { wake_radius: if radius > 0.1 { radius } else { 0.0 } };
        }
        // Never ends, so it goes before the others.
        if has(SF_START_EFFICIENT) {
            attention = Attention::Efficient;
        }
        SightRules {
            distance: distance.unwrap_or(if long_range { 6000.0 } else { 2048.0 }),
            cone_dot,
            eye_offset: DVec3::Z * eye,
            long_range,
            all_round: match class.as_str() {
                // npc_vortigaunt_episodic.cpp:1623 and npc_alyx_episodic.cpp:1525.
                "npc_vortigaunt" => 720.0,
                "npc_alyx" => 360.0,
                _ => 0.0,
            },
            // npc_headcrab.cpp:2994.
            height_limit: (class == "npc_headcrab_fast").then_some(150.0),
            attention,
            known_class: known.is_some(),
        }
    }

    /// Half the view cone in degrees: how far to each side the NPC sees.
    pub fn cone_half_angle(&self) -> f64 {
        self.cone_dot.clamp(-1.0, 1.0).acos().to_degrees()
    }

    /// `CBaseCombatCharacter::FInViewCone`, `basecombatcharacter.cpp:524`. Also returns the angle to the side, in
    /// degrees.
    fn in_cone(&self, eye: DVec3, forward: DVec3, spot: DVec3) -> (bool, f64) {
        let dot = flat(spot - eye).dot(flat(forward));
        (dot > self.cone_dot, dot.clamp(-1.0, 1.0).acos().to_degrees())
    }
}

/// Why an NPC sees the player or not.
#[derive(Clone, Debug, PartialEq)]
pub enum LookReason {
    Seen,
    /// The NPC does not look at all now.
    NotLooking(Attention),
    TooFar {
        distance: f64,
    },
    /// Too much higher or lower ([`SightRules::height_limit`]).
    TooHigh {
        height: f64,
    },
    /// Degrees between the view direction and the player, seen from above.
    OutsideCone {
        angle: f64,
    },
    Blocked(Blocker),
}

/// The answer of [`look`], with the numbers behind it whatever the answer is.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub seen: bool,
    pub reason: LookReason,
    /// From the origin of the NPC to the feet of the player.
    pub distance: f64,
    /// Degrees between the view direction and the player, seen from above.
    pub angle: f64,
    /// The point the NPC looks for.
    pub player_eye: DVec3,
}

/// Whether an NPC sees the player now.
///
/// `eye` is the position of its eyes and `forward` its view direction (that of its head; the height is ignored). The
/// origin of the NPC is taken to be `eye - rules.eye_offset`; use [`look_from`] when the eyes come from the animation.
pub fn look(
    rules: &SightRules,
    eye: DVec3,
    forward: DVec3,
    player_feet: DVec3,
    crouching: bool,
    world: &dyn SceneWorld,
) -> Look {
    look_from(rules, eye - rules.eye_offset, eye, forward, player_feet, crouching, world)
}

/// [`look`] with the origin of the NPC given apart from its eyes.
pub fn look_from(
    rules: &SightRules,
    origin: DVec3,
    eye: DVec3,
    forward: DVec3,
    player_feet: DVec3,
    crouching: bool,
    world: &dyn SceneWorld,
) -> Look {
    let target = player_eye(player_feet, crouching);
    let distance = origin.distance(player_feet);
    let (in_cone, angle) = rules.in_cone(eye, forward, player_feet);
    let height = (player_feet.z - origin.z).abs();
    let looking = match rules.attention {
        Attention::Awake => true,
        Attention::Asleep { wake_radius } => wake_radius > 0.0 && distance <= wake_radius,
        _ => false,
    };
    let reason = if !looking {
        LookReason::NotLooking(rules.attention)
    } else if distance >= rules.distance {
        LookReason::TooFar { distance }
    } else if rules.height_limit.is_some_and(|limit| height >= limit) {
        LookReason::TooHigh { height }
    } else if !in_cone && (rules.all_round <= 0.0 || distance > rules.all_round) {
        LookReason::OutsideCone { angle }
    } else if let Some(blocker) = world.blocks_sight(eye, target) {
        LookReason::Blocked(blocker)
    } else {
        LookReason::Seen
    };
    Look { seen: reason == LookReason::Seen, reason, distance, angle, player_eye: target }
}

/// Whether the player notices an NPC that waits till it is seen, which wakes it for good (`WaitingUntilSeen`,
/// `ai_senses.cpp:208`): it must be within about 40 degrees of the view direction of the player, seen from above, and
/// a part of its box must be visible.
///
/// The game tries five random points of the box (`FBoxVisible`, `h_ai.cpp:31`); this tries the centre and four points
/// spread over the box, so at the edge of cover the game may need a moment longer or shorter.
pub fn player_notices(
    player_eye: DVec3,
    player_forward: DVec3,
    npc_origin: DVec3,
    hull: Hull,
    world: &dyn SceneWorld,
) -> bool {
    if flat(npc_origin - player_eye).dot(flat(player_forward)) <= PLAYER_CONE_DOT {
        return false;
    }
    let (lo, hi) = hull.bounds();
    [(0.5, 0.5, 0.5), (0.1, 0.1, 0.9), (0.9, 0.9, 0.9), (0.1, 0.9, 0.1), (0.9, 0.1, 0.1)]
        .into_iter()
        .any(|(x, y, z)| world.blocks_sight(player_eye, npc_origin + lo + (hi - lo) * DVec3::new(x, y, z)).is_none())
}

/// A direction or offset seen from above, of length 1 (or zero when it has no length).
fn flat(v: DVec3) -> DVec3 {
    v.with_z(0.0).normalize_or_zero()
}

/// A keyvalue read like `atof` does: rubbish is 0. The default is for a key that is not there.
fn number(key: &dyn Fn(&str) -> Option<String>, name: &str, default: f64) -> f64 {
    let Some(text) = key(name) else { return default };
    let word = text.split_whitespace().next().unwrap_or("");
    word.parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(0.0)
}

/// A yes/no/any choice (`ThreeState_t`, `basetypes.h:150`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Want {
    No,
    Yes,
    #[default]
    Any,
}

impl Want {
    fn read(key: &dyn Fn(&str) -> Option<String>, name: &str) -> Want {
        match number(key, name, 2.0) as i64 {
            0 => Want::No,
            1 => Want::Yes,
            _ => Want::Any,
        }
    }

    fn accepts(self, is: bool) -> bool {
        match self {
            Want::Any => true,
            Want::Yes => is,
            Want::No => !is,
        }
    }
}

/// The state of an NPC (`NPC_STATE`, `ai_npcstate.h`), as far as the conditions care.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NpcState {
    #[default]
    Idle,
    Alert,
    Combat,
    /// Playing a scripted sequence.
    Script,
    /// Dead, held by a barnacle, not spawned yet...
    Other,
}

impl NpcState {
    fn rank(self) -> Option<u8> {
        match self {
            NpcState::Idle => Some(0),
            NpcState::Alert => Some(1),
            NpcState::Combat => Some(2),
            NpcState::Script | NpcState::Other => None,
        }
    }

    fn read(key: &dyn Fn(&str) -> Option<String>, name: &str) -> NpcState {
        match number(key, name, 1.0) as i64 {
            1 => NpcState::Idle,
            2 => NpcState::Alert,
            3 => NpcState::Combat,
            4 => NpcState::Script,
            _ => NpcState::Other,
        }
    }
}

/// The settings of an `ai_script_conditions` entity (`ai_scriptconditions.cpp`).
///
/// Distances: 0 is "do not care", a negative value means "farther than". View cones are the full angle in degrees: 360
/// is "do not care", a negative value means "not looking".
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptConditions {
    pub start_disabled: bool,
    /// Name of the NPC; empty for conditions about the player and the target only.
    pub actor: String,
    pub target: String,
    /// Seconds all conditions must hold.
    pub required_time: f64,
    /// Seconds until it gives up, 0 for never. With a maximum the game picks a random time between the two.
    pub min_timeout: f64,
    pub max_timeout: f64,
    pub min_state: NpcState,
    pub max_state: NpcState,
    /// Whether a scripted sequence is all right.
    pub script_status: Want,
    pub actor_sees_player: Want,
    pub player_actor_proximity: f64,
    pub player_actor_fov: f64,
    pub player_actor_true_cone: bool,
    pub player_actor_los: Want,
    pub actor_sees_target: Want,
    pub actor_target_proximity: f64,
    pub player_target_proximity: f64,
    pub player_target_fov: f64,
    pub player_target_true_cone: bool,
    pub player_target_los: Want,
    pub player_blocking_actor: Want,
    pub actor_in_pvs: Want,
    pub actor_in_vehicle: Want,
    pub player_in_vehicle: Want,
}

/// The NPC an `ai_script_conditions` watches.
#[derive(Clone, Debug, PartialEq)]
pub struct ActorNow {
    pub origin: DVec3,
    pub eye: DVec3,
    /// Its view direction.
    pub forward: DVec3,
    pub rules: SightRules,
    pub state: NpcState,
    /// Whether the player could see it from where he is (same visibility area). True unless you know better.
    pub in_player_pvs: bool,
    pub in_vehicle: bool,
}

/// The target entity. A target that is not an NPC has its eyes at its origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetNow {
    pub origin: DVec3,
    pub eye: DVec3,
    /// Centre of its box.
    pub center: DVec3,
}

/// Who is where when the conditions are tested. The entity ignores a condition about someone who is not there.
#[derive(Clone, Debug, PartialEq)]
pub struct Situation {
    pub player_feet: DVec3,
    pub player_crouching: bool,
    /// Where the player looks.
    pub player_forward: DVec3,
    pub player_in_vehicle: bool,
    pub actor: Option<ActorNow>,
    pub target: Option<TargetNow>,
}

/// One of the tests, in the order of the game (`gm_Evaluators`, `ai_scriptconditions.cpp:129`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Condition {
    ActorSeePlayer,
    State,
    PlayerActorProximity,
    PlayerTargetProximity,
    ActorTargetProximity,
    PlayerBlockingActor,
    PlayerActorLook,
    PlayerTargetLook,
    ActorSeeTarget,
    PlayerActorLos,
    PlayerTargetLos,
    ActorInPvs,
    PlayerInVehicle,
    ActorInVehicle,
}

/// The numbers behind a test.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    /// Set to "do not care", or it is about someone who is not there: passes.
    Ignored,
    /// Must be under the limit, or at least the limit when `closer` is false.
    Distance {
        distance: f64,
        limit: f64,
        closer: bool,
    },
    /// Degrees off the view direction, and the limit to each side; when `looking` is false it must be outside.
    Angle {
        angle: f64,
        limit: f64,
        looking: bool,
    },
    /// Full detail of what the NPC sees.
    Sees {
        look: Look,
        wanted: bool,
    },
    /// A line of sight, with what is in the way.
    Line {
        blocker: Option<Blocker>,
        wanted: bool,
    },
    /// The actor against the target: inside its view cone, and a clear line.
    SeesTarget {
        angle: f64,
        in_cone: bool,
        blocker: Option<Blocker>,
        wanted: bool,
    },
    State {
        state: NpcState,
        min: NpcState,
        max: NpcState,
    },
    /// A plain yes or no.
    Flag {
        is: bool,
        wanted: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub condition: Condition,
    pub passed: bool,
    pub detail: Detail,
}

/// All tests at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Evaluation {
    pub checks: Vec<Check>,
}

impl Evaluation {
    pub fn all_pass(&self) -> bool {
        self.checks.iter().all(|c| c.passed)
    }

    pub fn failed(&self) -> impl Iterator<Item = &Check> {
        self.checks.iter().filter(|c| !c.passed)
    }
}

impl ScriptConditions {
    /// `key` gives the keyvalues of the entity by their FGD name. Missing keys get the values of the constructor
    /// (`ai_scriptconditions.h:89`), which are not always "do not care": a missing `PlayerTargetFOV` is 0.
    pub fn from_keyvalues(key: &dyn Fn(&str) -> Option<String>) -> ScriptConditions {
        let num = |name: &str, default: f64| number(key, name, default);
        let want = |name: &str| Want::read(key, name);
        let yes = |name: &str, default: f64| num(name, default) != 0.0;
        ScriptConditions {
            start_disabled: yes("StartDisabled", 1.0),
            actor: key("Actor").unwrap_or_default(),
            target: key("target").unwrap_or_default(),
            required_time: num("RequiredTime", 0.0),
            min_timeout: num("MinTimeout", 0.0),
            max_timeout: num("MaxTimeout", 0.0),
            min_state: NpcState::read(key, "MinimumState"),
            max_state: NpcState::read(key, "MaximumState"),
            script_status: want("ScriptStatus"),
            actor_sees_player: want("ActorSeePlayer"),
            player_actor_proximity: num("PlayerActorProximity", 0.0),
            player_actor_fov: num("PlayerActorFOV", -1.0),
            player_actor_true_cone: yes("PlayerActorFOVTrueCone", 0.0),
            player_actor_los: want("PlayerActorLOS"),
            actor_sees_target: want("ActorSeeTarget"),
            actor_target_proximity: num("ActorTargetProximity", 0.0),
            player_target_proximity: num("PlayerTargetProximity", 0.0),
            player_target_fov: num("PlayerTargetFOV", 0.0),
            player_target_true_cone: yes("PlayerTargetFOVTrueCone", 0.0),
            player_target_los: want("PlayerTargetLOS"),
            player_blocking_actor: want("PlayerBlockingActor"),
            actor_in_pvs: want("ActorInPVS"),
            actor_in_vehicle: want("ActorInVehicle"),
            player_in_vehicle: want("PlayerInVehicle"),
        }
    }

    /// Runs every test. The game stops at the first that fails; the result is the same.
    pub fn evaluate(&self, now: &Situation, world: &dyn SceneWorld) -> Evaluation {
        let actor = now.actor.as_ref();
        let target = now.target.as_ref();
        let feet = now.player_feet;
        let eye = player_eye(feet, now.player_crouching);
        // The game traces towards the player (ai_scriptconditions.cpp:743).
        let line = |from: DVec3, wanted: Want| {
            let blocker = world.blocks_sight(from, eye);
            (wanted.accepts(blocker.is_none()), Detail::Line { blocker, wanted: wanted == Want::Yes })
        };
        let flag = |is: bool, wanted: Want| (wanted.accepts(is), Detail::Flag { is, wanted: wanted == Want::Yes });
        let ignored = (true, Detail::Ignored);

        let mut checks = Vec::with_capacity(14);
        let mut add = |condition, (passed, detail)| checks.push(Check { condition, passed, detail });

        add(
            Condition::ActorSeePlayer,
            match actor {
                Some(a) if self.actor_sees_player != Want::Any => {
                    let look = look_from(&a.rules, a.origin, a.eye, a.forward, feet, now.player_crouching, world);
                    let wanted = self.actor_sees_player;
                    (wanted.accepts(look.seen), Detail::Sees { look, wanted: wanted == Want::Yes })
                }
                _ => ignored.clone(),
            },
        );
        add(Condition::State, actor.map_or(ignored.clone(), |a| self.state(a.state)));
        add(
            Condition::PlayerActorProximity,
            actor.map_or(ignored.clone(), |a| proximity(feet, a.origin, self.player_actor_proximity)),
        );
        add(
            Condition::PlayerTargetProximity,
            target.map_or(ignored.clone(), |t| proximity(feet, t.origin, self.player_target_proximity)),
        );
        add(
            Condition::ActorTargetProximity,
            match (actor, target) {
                (Some(a), Some(t)) => proximity(a.origin, t.origin, self.actor_target_proximity),
                _ => ignored.clone(),
            },
        );
        // "For now, never say player is blocking", ai_scriptconditions.cpp:388.
        add(
            Condition::PlayerBlockingActor,
            if self.player_blocking_actor == Want::Any {
                ignored.clone()
            } else {
                flag(false, self.player_blocking_actor)
            },
        );
        let looks = |at: DVec3, fov, true_cone| in_fov(eye, now.player_forward, at, fov, true_cone);
        add(
            Condition::PlayerActorLook,
            actor.map_or(ignored.clone(), |a| looks(a.eye, self.player_actor_fov, self.player_actor_true_cone)),
        );
        add(
            Condition::PlayerTargetLook,
            target.map_or(ignored.clone(), |t| looks(t.eye, self.player_target_fov, self.player_target_true_cone)),
        );
        add(
            Condition::ActorSeeTarget,
            match (actor, target) {
                (Some(a), Some(t)) if self.actor_sees_target != Want::Any => {
                    // No distance limit here (ai_scriptconditions.cpp:242).
                    let (cone, angle) = a.rules.in_cone(a.eye, a.forward, t.center);
                    let near = a.rules.all_round > 0.0 && a.origin.distance(t.origin) <= a.rules.all_round;
                    let in_cone = cone || near;
                    let blocker = world.blocks_sight(a.eye, t.eye);
                    let wanted = self.actor_sees_target;
                    let passed = wanted.accepts(in_cone && blocker.is_none());
                    (passed, Detail::SeesTarget { angle, in_cone, blocker, wanted: wanted == Want::Yes })
                }
                _ => ignored.clone(),
            },
        );
        add(
            Condition::PlayerActorLos,
            match actor {
                Some(a) if self.player_actor_los != Want::Any => line(a.eye, self.player_actor_los),
                _ => ignored.clone(),
            },
        );
        add(
            Condition::PlayerTargetLos,
            match target {
                Some(t) if self.player_target_los != Want::Any => line(t.eye, self.player_target_los),
                _ => ignored.clone(),
            },
        );
        add(
            Condition::ActorInPvs,
            match actor {
                Some(a) if self.actor_in_pvs != Want::Any => flag(a.in_player_pvs, self.actor_in_pvs),
                _ => ignored.clone(),
            },
        );
        add(
            Condition::PlayerInVehicle,
            if self.player_in_vehicle == Want::Any {
                ignored.clone()
            } else {
                flag(now.player_in_vehicle, self.player_in_vehicle)
            },
        );
        add(
            Condition::ActorInVehicle,
            match actor {
                Some(a) if self.actor_in_vehicle != Want::Any => flag(a.in_vehicle, self.actor_in_vehicle),
                _ => ignored,
            },
        );
        Evaluation { checks }
    }

    /// `EvalState`, `ai_scriptconditions.cpp:179`.
    fn state(&self, state: NpcState) -> (bool, Detail) {
        let passed = match (state.rank(), self.min_state.rank(), self.max_state.rank()) {
            // A minimum the game does not know counts as below idle; such a maximum never passes.
            (Some(is), min, Some(max)) => (min.unwrap_or(0)..=max).contains(&is),
            (None, ..) => state == NpcState::Script && self.script_status != Want::No,
            _ => false,
        };
        (passed, Detail::State { state, min: self.min_state, max: self.max_state })
    }
}

/// `CAI_ProxTester`, `ai_scriptconditions.h`.
fn proximity(a: DVec3, b: DVec3, limit: f64) -> (bool, Detail) {
    if limit == 0.0 {
        return (true, Detail::Ignored);
    }
    let distance = a.distance(b);
    let closer = limit > 0.0;
    let limit = limit.abs();
    ((distance < limit) == closer, Detail::Distance { distance, limit, closer })
}

/// `CAI_ScriptConditions::IsInFOV`, `ai_scriptconditions.cpp:681`.
fn in_fov(eye: DVec3, forward: DVec3, spot: DVec3, fov: f64, true_cone: bool) -> (bool, Detail) {
    if fov >= 360.0 {
        return (true, Detail::Ignored);
    }
    let dot = if true_cone {
        (spot - eye).normalize_or_zero().dot(forward.normalize_or_zero())
    } else {
        flat(spot - eye).dot(flat(forward))
    };
    let looking = fov >= 0.0;
    let half = fov.abs() / 2.0;
    let inside = dot >= (fov / 2.0).to_radians().cos();
    (inside == looking, Detail::Angle { angle: dot.clamp(-1.0, 1.0).acos().to_degrees(), limit: half, looking })
}

/// What an `ai_script_conditions` fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConditionEvent {
    /// `OnConditionsSatisfied`
    Satisfied,
    /// `OnConditionsTimeout`
    TimedOut,
}

/// The clock of an enabled `ai_script_conditions` (`EvaluationThink`, `ai_scriptconditions.cpp:469`): it tests four
/// times a second, all conditions must hold for the required time in one go, and it switches itself off after it has
/// fired. Make a new one each time it is enabled, and one for each NPC when several have the name of the actor.
#[derive(Clone, Debug, PartialEq)]
pub struct ConditionRun {
    required: f64,
    /// When the required time is over if nothing fails before.
    ready_at: f64,
    gives_up_at: Option<f64>,
    next_test: f64,
    done: bool,
}

/// `SetThinkTime`, `ai_scriptconditions.h`.
const TEST_EVERY: f64 = 0.25;
/// `ST_EPS`, `simtimer.h:15`.
const TIMER_SLACK: f64 = 0.001;

impl ConditionRun {
    /// Enabled at `now` (seconds). `pick` from 0 to 1 chooses the timeout between the minimum and the maximum, where
    /// the game takes a random one.
    pub fn new(conditions: &ScriptConditions, now: f64, pick: f64) -> ConditionRun {
        let (min, max) = (conditions.min_timeout, conditions.max_timeout);
        let timeout = if max > 0.0 { min + (max - min) * pick.clamp(0.0, 1.0) } else { min };
        ConditionRun {
            required: conditions.required_time,
            ready_at: now + conditions.required_time.max(0.0),
            // Without a minimum the game never gives up, even with a maximum (ai_scriptconditions.cpp:521).
            gives_up_at: (min > 0.0).then_some(now + timeout),
            next_test: now + TEST_EVERY,
            done: false,
        }
    }

    /// True once it has fired.
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Seconds the conditions still have to hold.
    pub fn remaining(&self, now: f64) -> f64 {
        (self.ready_at - now).max(0.0)
    }

    /// When the next test is due.
    pub fn next_test(&self) -> f64 {
        self.next_test
    }

    /// Call this as time goes on; `test` is only asked when a test is due.
    pub fn step(&mut self, now: f64, test: impl FnOnce() -> bool) -> Option<ConditionEvent> {
        if self.done || now + 1e-9 < self.next_test {
            return None;
        }
        self.next_test = now + TEST_EVERY;
        let over = |at: f64| now - at > -TIMER_SLACK;
        let event = if self.gives_up_at.is_some_and(over) {
            Some(ConditionEvent::TimedOut)
        } else if !test() {
            self.ready_at = now + self.required;
            None
        } else {
            over(self.ready_at).then_some(ConditionEvent::Satisfied)
        };
        self.done = event.is_some();
        event
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A world with one wall: a plane at x = `wall` from the ground up to `top`.
    struct World {
        wall: f64,
        top: f64,
    }

    impl SceneWorld for World {
        fn blocks_sight(&self, from: DVec3, to: DVec3) -> Option<Blocker> {
            if (from.x - self.wall) * (to.x - self.wall) >= 0.0 {
                return None;
            }
            let point = from.lerp(to, (self.wall - from.x) / (to.x - from.x));
            (point.z < self.top).then_some(Blocker { point, object: Some(9) })
        }
        fn ground(&self, at: DVec3, _down: f64) -> Option<f64> {
            Some(at.z)
        }
    }

    const OPEN: World = World { wall: 1e9, top: 0.0 };

    fn rules(class: &str, flags: u32) -> SightRules {
        SightRules::for_class(class, flags, &|_| None)
    }

    fn keys(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |name| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    /// An NPC at the origin that looks along +x.
    fn sees(rules: &SightRules, player: DVec3, world: &World) -> LookReason {
        look(rules, rules.eye_offset, DVec3::X, player, false, world).reason
    }

    #[test]
    fn distance_is_2048_or_6000() {
        let soldier = rules("npc_combine_s", 0);
        assert_eq!(soldier.eye_offset.z, 66.0);
        assert_eq!(sees(&soldier, DVec3::X * 2047.0, &OPEN), LookReason::Seen);
        assert_eq!(sees(&soldier, DVec3::X * 2048.0, &OPEN), LookReason::TooFar { distance: 2048.0 });
        let far = rules("npc_combine_s", SF_LONG_RANGE);
        assert!(far.long_range);
        assert_eq!(sees(&far, DVec3::X * 5999.0, &OPEN), LookReason::Seen);
        assert_eq!(rules("npc_metropolice", SF_METROPOLICE_MID_RANGE | SF_LONG_RANGE).distance, 3500.0);
    }

    #[test]
    fn cone_is_flat_and_per_class() {
        let soldier = rules("npc_combine_s", 0);
        assert!((soldier.cone_half_angle() - 101.5).abs() < 0.1);
        let at = |deg: f64| DVec3::new(deg.to_radians().cos(), deg.to_radians().sin(), 0.0) * 500.0;
        assert_eq!(sees(&soldier, at(101.0), &OPEN), LookReason::Seen);
        assert!(matches!(sees(&soldier, at(102.0), &OPEN),
            LookReason::OutsideCone { angle } if (angle - 102.0).abs() < 1e-6));
        // Straight above but a little in front: still inside, the cone is infinitely tall.
        assert_eq!(sees(&soldier, DVec3::new(10.0, 0.0, 1500.0), &OPEN), LookReason::Seen);
        assert!(matches!(sees(&rules("npc_zombie", 0), at(80.0), &OPEN), LookReason::OutsideCone { .. }));
    }

    #[test]
    fn only_the_eyes_of_the_player_count() {
        let soldier = rules("npc_combine_s", 0);
        let player = DVec3::X * 400.0;
        let see = |top, crouching| {
            look(&soldier, soldier.eye_offset, DVec3::X, player, crouching, &World { wall: 390.0, top })
        };
        // A wall that hides all but the head.
        assert!(see(60.0, false).seen);
        let hidden = see(60.0, true);
        assert_eq!(hidden.player_eye, DVec3::new(400.0, 0.0, 28.0));
        assert!(matches!(hidden.reason, LookReason::Blocked(Blocker { object: Some(9), .. })));
        // The body behind it is no help: a wall up to 65 hides the eyes at 64.
        assert!(!see(65.0, false).seen);
    }

    #[test]
    fn some_npcs_do_not_look() {
        let near = DVec3::X * 100.0;
        for (flags, attention) in [
            (SF_WAIT_TILL_SEEN, Attention::WaitsTillSeen),
            (SF_START_EFFICIENT, Attention::Efficient),
            (SF_START_EFFICIENT | SF_WAIT_TILL_SEEN, Attention::Efficient),
        ] {
            assert_eq!(sees(&rules("npc_combine_s", flags), near, &OPEN), LookReason::NotLooking(attention));
        }
        // Gag and wait for script do not blind.
        assert_eq!(sees(&rules("npc_combine_s", 2 | 128), near, &OPEN), LookReason::Seen);
        let sleeper = SightRules::for_class("npc_zombie", 0, &keys(&[("sleepstate", "3"), ("wakeradius", "150")]));
        assert_eq!(sees(&sleeper, near, &OPEN), LookReason::Seen);
        assert!(matches!(sees(&sleeper, DVec3::X * 151.0, &OPEN), LookReason::NotLooking(Attention::Asleep { .. })));
        let antlion = SightRules::for_class("npc_antlion", 0, &keys(&[("startburrowed", "1")]));
        assert_eq!(sees(&antlion, near, &OPEN), LookReason::NotLooking(Attention::Burrowed));
    }

    #[test]
    fn special_senses() {
        let vort = rules("npc_vortigaunt", 0);
        assert_eq!(sees(&vort, DVec3::X * -720.0, &OPEN), LookReason::Seen);
        assert!(matches!(sees(&vort, DVec3::X * -721.0, &OPEN), LookReason::OutsideCone { .. }));
        let crab = rules("npc_headcrab_fast", 0);
        let up = |z| DVec3::new(300.0, 0.0, z);
        assert_eq!(sees(&crab, up(149.0), &OPEN), LookReason::Seen);
        assert_eq!(sees(&crab, up(-150.0), &OPEN), LookReason::TooHigh { height: 150.0 });
        let worker = rules("npc_antlion", SF_ANTLION_WORKER);
        assert_eq!((worker.distance, worker.eye_offset.z), (6000.0, 32.0));
        let finder =
            SightRules::for_class("npc_enemyfinder", 0, &keys(&[("FieldOfView", "0.9"), ("MaxSearchDist", "700")]));
        assert_eq!((finder.distance, finder.cone_dot, finder.eye_offset), (700.0, 0.9, DVec3::ZERO));
        assert!(!rules("npc_custom", 0).known_class);
    }

    #[test]
    fn player_wakes_a_waiting_npc() {
        let eye = DVec3::Z * 64.0;
        let npc = DVec3::X * 400.0;
        let facing = |deg: f64| DVec3::new(deg.to_radians().cos(), deg.to_radians().sin(), 0.0);
        assert!(player_notices(eye, facing(39.0), npc, Hull::Human, &OPEN));
        assert!(!player_notices(eye, facing(41.0), npc, Hull::Human, &OPEN));
        // Its head shows over a low wall, but not over a high one.
        assert!(player_notices(eye, facing(0.0), npc, Hull::Human, &World { wall: 380.0, top: 50.0 }));
        assert!(!player_notices(eye, facing(0.0), npc, Hull::Human, &World { wall: 380.0, top: 80.0 }));
    }

    /// Player at the origin looking along +x, a soldier 300 ahead looking back.
    fn scene() -> Situation {
        let rules = rules("npc_combine_s", 0);
        let origin = DVec3::X * 300.0;
        Situation {
            player_feet: DVec3::ZERO,
            player_crouching: false,
            player_forward: DVec3::X,
            player_in_vehicle: false,
            actor: Some(ActorNow {
                origin,
                eye: origin + rules.eye_offset,
                forward: -DVec3::X,
                rules,
                state: NpcState::Idle,
                in_player_pvs: true,
                in_vehicle: false,
            }),
            target: None,
        }
    }

    /// Conditions as Hammer writes them, all on "do not care", with some changed.
    fn conditions(changes: &[(&str, &str)]) -> ScriptConditions {
        let mut all = changes.to_vec();
        all.extend([
            ("StartDisabled", "0"),
            ("MinimumState", "1"),
            ("MaximumState", "3"),
            ("PlayerActorFOV", "360"),
            ("PlayerTargetFOV", "360"),
        ]);
        ScriptConditions::from_keyvalues(&keys(&all))
    }

    fn failures(changes: &[(&str, &str)], now: &Situation, world: &World) -> Vec<Condition> {
        conditions(changes).evaluate(now, world).failed().map(|c| c.condition).collect()
    }

    #[test]
    fn proximity_can_be_near_or_far() {
        let now = scene();
        assert!(conditions(&[]).evaluate(&now, &OPEN).all_pass());
        assert_eq!(failures(&[("PlayerActorProximity", "301")], &now, &OPEN), []);
        assert_eq!(failures(&[("PlayerActorProximity", "300")], &now, &OPEN), [Condition::PlayerActorProximity]);
        assert_eq!(failures(&[("PlayerActorProximity", "-300")], &now, &OPEN), []);
        assert_eq!(failures(&[("PlayerActorProximity", "-301")], &now, &OPEN), [Condition::PlayerActorProximity]);
        let result = conditions(&[("PlayerActorProximity", "200")]).evaluate(&now, &OPEN);
        let detail = Detail::Distance { distance: 300.0, limit: 200.0, closer: true };
        assert_eq!(result.failed().next().map(|c| c.detail.clone()), Some(detail));
    }

    #[test]
    fn view_cones_of_the_player() {
        let mut now = scene();
        now.player_forward = DVec3::new(1.0, 1.0, 0.0);
        assert_eq!(failures(&[("PlayerActorFOV", "91")], &now, &OPEN), []);
        assert_eq!(failures(&[("PlayerActorFOV", "89")], &now, &OPEN), [Condition::PlayerActorLook]);
        assert_eq!(failures(&[("PlayerActorFOV", "-89")], &now, &OPEN), []);
        assert_eq!(failures(&[("PlayerActorFOV", "-91")], &now, &OPEN), [Condition::PlayerActorLook]);
        // Looking up only matters with a true cone.
        now.player_forward = DVec3::new(1.0, 0.0, 1.0);
        assert_eq!(failures(&[("PlayerActorFOV", "60")], &now, &OPEN), []);
        let cone = [("PlayerActorFOV", "60"), ("PlayerActorFOVTrueCone", "1")];
        assert_eq!(failures(&cone, &now, &OPEN), [Condition::PlayerActorLook]);
    }

    #[test]
    fn sight_between_player_actor_and_target() {
        let now = scene();
        let wall = World { wall: 150.0, top: 200.0 };
        assert_eq!(failures(&[("ActorSeePlayer", "1"), ("PlayerActorLOS", "1")], &now, &OPEN), []);
        assert_eq!(
            failures(&[("ActorSeePlayer", "1"), ("PlayerActorLOS", "1")], &now, &wall),
            [Condition::ActorSeePlayer, Condition::PlayerActorLos]
        );
        assert_eq!(failures(&[("ActorSeePlayer", "0"), ("PlayerActorLOS", "0")], &now, &wall), []);
        // A line of sight is not the same as being seen: the soldier looks away.
        let mut away = now.clone();
        if let Some(a) = &mut away.actor {
            a.forward = DVec3::X;
        }
        assert_eq!(
            failures(&[("ActorSeePlayer", "1"), ("PlayerActorLOS", "1")], &away, &OPEN),
            [Condition::ActorSeePlayer]
        );
        let mut with_target = now;
        let at = DVec3::X * -100.0;
        with_target.target = Some(TargetNow { origin: at, eye: at, center: at });
        let near = [("PlayerTargetProximity", "128"), ("ActorTargetProximity", "128"), ("ActorSeeTarget", "1")];
        assert_eq!(failures(&near, &with_target, &OPEN), [Condition::ActorTargetProximity]);
        assert_eq!(
            failures(&[("PlayerTargetFOV", "90"), ("PlayerTargetLOS", "1")], &with_target, &OPEN),
            [Condition::PlayerTargetLook]
        );
    }

    #[test]
    fn state_and_flags() {
        let mut now = scene();
        assert_eq!(failures(&[("MinimumState", "2")], &now, &OPEN), [Condition::State]);
        assert_eq!(failures(&[("MinimumState", "0")], &now, &OPEN), []);
        assert_eq!(failures(&[("PlayerBlockingActor", "1")], &now, &OPEN), [Condition::PlayerBlockingActor]);
        assert_eq!(failures(&[("PlayerInVehicle", "1")], &now, &OPEN), [Condition::PlayerInVehicle]);
        assert_eq!(failures(&[("ActorInPVS", "0")], &now, &OPEN), [Condition::ActorInPvs]);
        if let Some(a) = &mut now.actor {
            a.state = NpcState::Script;
        }
        assert_eq!(failures(&[("ScriptStatus", "2")], &now, &OPEN), []);
        assert_eq!(failures(&[("ScriptStatus", "0")], &now, &OPEN), [Condition::State]);
    }

    #[test]
    fn required_time_starts_again_after_a_failure() {
        let mut run = ConditionRun::new(&conditions(&[("RequiredTime", "0.5")]), 10.0, 0.0);
        assert_eq!(run.step(10.1, || panic!("too early")), None);
        assert_eq!(run.step(10.25, || true), None);
        assert_eq!(run.step(10.5, || false), None);
        assert_eq!(run.step(10.75, || true), None);
        assert_eq!(run.step(11.0, || true), Some(ConditionEvent::Satisfied));
        assert!(run.is_done());
        assert_eq!(run.step(11.25, || true), None);
        let mut at_once = ConditionRun::new(&conditions(&[]), 0.0, 0.0);
        assert_eq!(at_once.step(0.25, || true), Some(ConditionEvent::Satisfied));
    }

    #[test]
    fn timeout_needs_a_minimum() {
        let mut run = ConditionRun::new(&conditions(&[("MinTimeout", "1"), ("MaxTimeout", "2")]), 0.0, 0.5);
        assert_eq!(run.step(1.25, || false), None);
        assert_eq!(run.step(1.5, || true), Some(ConditionEvent::TimedOut));
        let mut never = ConditionRun::new(&conditions(&[("MaxTimeout", "2")]), 0.0, 0.5);
        assert_eq!(never.step(100.0, || false), None);
    }
}
