use hp_app::i18n::TrTable;

pub mod areaportals;
pub mod array;
pub mod audio;
pub mod autovis;
pub mod budget;
pub mod compile;
pub mod compile_stats;
pub mod compilers;
pub mod cpresets;
pub mod cordons;
pub mod cubemaps;
pub mod goto;
pub mod inspector;
pub mod instancing;
pub mod launch;
pub mod lighting;
pub mod links;
pub mod mapassets;
pub mod mapinfo;
pub mod optimize;
pub mod outliner;
pub mod paste;
pub mod pointfile;
pub mod portals;
pub mod prefabs;
pub mod problems;
pub mod propper;
pub mod raytrace;
pub mod review;
pub mod release;
pub mod scatter;
pub mod smart_ground;
pub mod target;
pub mod transform;
pub mod transitions;
pub mod world;
pub mod seamless;
pub mod lighting_audit;
pub mod sky_align;
pub mod valve_flags;
pub mod visgroups;
pub mod workshop;

pub const TABLES: &[(&str, TrTable)] = &[
    ("visgroups", visgroups::TR),
    ("workshop", workshop::TR),
    ("array", array::TR),
    ("autovis", autovis::TR),
    ("outliner", outliner::TR),
    ("compile", compile::TR),
    ("compilestats", compile_stats::TR),
    ("compilers", compilers::TR),
    ("problems", problems::TR),
    ("transform", transform::TR),
    ("paste", paste::TR),
    ("goto", goto::TR),
    ("mapinfo", mapinfo::TR),
    ("optimize", optimize::TR),
    ("cubemaps", cubemaps::TR),
    ("pointfile", pointfile::TR),
    ("cordons", cordons::TR),
    ("portals", portals::TR),
    ("budget", budget::TR),
    ("links", links::TR),
    ("smartground", smart_ground::TR),
    ("areaportals", areaportals::TR),
    ("release", release::TR),
    ("scatter", scatter::TR),
    ("inspector", inspector::TR),
    ("lighting", lighting::TR),
    ("prefabs", prefabs::TR),
    ("propper", propper::TR),
    ("instancing", instancing::TR),
    ("launch", launch::TR),
    ("mapassets", mapassets::TR),
    ("target", target::TR),
    ("valveflags", valve_flags::TR),
    ("raytrace", raytrace::TR),
    ("transitions", transitions::TR),
    ("world", world::TR),
    ("seamless", seamless::TR),
    ("lightaudit", lighting_audit::TR),
    ("skywin", sky_align::TR),
    ("audio", audio::TR),
    ("review", review::TR),
    ("cpresets", cpresets::TR),
];
