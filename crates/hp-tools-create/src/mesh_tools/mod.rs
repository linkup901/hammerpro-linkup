//! Source 2 style mesh tools that keep every brush convex: the interactive edge loop
//! (loop cut) and the knife.

mod knife;
mod loop_cut;
mod tr;

#[cfg(test)]
mod tests;

pub use knife::{KnifeSnap, KnifeTool};
pub use loop_cut::LoopCutTool;
pub use tr::MESH_TOOLS_TR;