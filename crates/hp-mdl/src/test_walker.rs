//! CSEET: a tiny model that walks, built in memory for tests. hp-assets includes this file in its own tests too, so
//! it uses nothing of the crate.
//!
//! Two bones: `root` at the origin and `arm` 50 units above it. In a sequence with a sway the arm moves to +y, `sway`
//! units per frame. The mesh is one square of 40 x 40 units on the arm, seen from -x or +x.

pub const CHECKSUM: i32 = 0x5359_4e54;
pub const ARM_HEIGHT: f32 = 50.0;

/// One stretch of movement: last frame, speed at its start and end, yaw at its end, direction, position at its end.
pub type Move = (i32, f32, f32, f32, [f32; 3], [f32; 3]);

pub struct Seq {
    pub name: &'static str,
    pub activity: &'static str,
    pub weight: i32,
    pub looping: bool,
    pub frames: i32,
    pub fps: f32,
    pub sway: i16,
    pub moves: Vec<Move>,
}

pub fn seq(name: &'static str, activity: &'static str, frames: i32, sway: i16, moves: Vec<Move>) -> Seq {
    Seq { name, activity, weight: 1, looping: true, frames, fps: 10.0, sway, moves }
}

/// Straight ahead at one speed: `distance` units over the whole sequence.
pub fn ahead(frames: i32, distance: f32) -> Vec<Move> {
    vec![(frames - 1, distance, distance, 0.0, [1.0, 0.0, 0.0], [distance, 0.0, 0.0])]
}

/// The sequences of the usual test NPC: in the model itself an idle and a walk, in the included model a run.
pub fn own_sequences() -> Vec<Seq> {
    vec![seq("idle01", "ACT_IDLE", 3, 0, Vec::new()), seq("walk_all", "ACT_WALK", 11, 4, ahead(11, 100.0))]
}

pub fn included_sequences() -> Vec<Seq> {
    vec![seq("run_all", "ACT_RUN", 6, 8, ahead(6, 100.0))]
}

struct Out(Vec<u8>);

impl Out {
    fn at(&mut self, off: usize, bytes: &[u8]) {
        if self.0.len() < off + bytes.len() {
            self.0.resize(off + bytes.len(), 0);
        }
        self.0[off..off + bytes.len()].copy_from_slice(bytes);
    }
    fn i32(&mut self, off: usize, v: i32) {
        self.at(off, &v.to_le_bytes());
    }
    fn i16(&mut self, off: usize, v: i16) {
        self.at(off, &v.to_le_bytes());
    }
    fn f32s(&mut self, off: usize, v: &[f32]) {
        for (i, f) in v.iter().enumerate() {
            self.at(off + i * 4, &f.to_le_bytes());
        }
    }
    /// Zeroed room at the end.
    fn room(&mut self, size: usize) -> usize {
        let off = self.0.len().next_multiple_of(4);
        self.0.resize(off + size, 0);
        off
    }
    /// A string at the end; its offset from `base` is written at `slot`.
    fn text(&mut self, slot: usize, base: usize, s: &str) {
        let off = self.room(s.len() + 1);
        self.at(off, s.as_bytes());
        self.i32(slot, (off - base) as i32);
    }
}

pub fn mdl(sequences: &[Seq], include: Option<&str>) -> Vec<u8> {
    let mut b = Out(vec![0; 408]);
    b.at(0, b"IDST");
    b.i32(4, 48);
    b.i32(8, CHECKSUM);
    b.at(12, b"test/walker.mdl");
    b.f32s(104, &[-20.0, -20.0, 0.0, 20.0, 60.0, 90.0]);
    let bones = b.room(2 * 216);
    b.i32(156, 2);
    b.i32(160, bones as i32);
    for (i, (name, parent, z)) in [("root", -1, 0.0), ("arm", 0, ARM_HEIGHT)].into_iter().enumerate() {
        let at = bones + i * 216;
        b.text(at, at, name);
        b.i32(at + 4, parent);
        b.f32s(at + 32, &[0.0, 0.0, z, 0.0, 0.0, 0.0, 1.0]);
        b.f32s(at + 72, &[1.0; 3]);
        b.f32s(at + 96, &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, -z]);
    }
    let light = b.room(92);
    b.i32(240, 1);
    b.i32(244, light as i32);
    b.text(light, light, "light");
    b.i32(light + 8, 1);
    b.f32s(light + 12, &[1.0, 0.0, 0.0, 5.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0]);

    let anims = b.room(sequences.len() * 100);
    b.i32(180, sequences.len() as i32);
    b.i32(184, anims as i32);
    let descs = b.room(sequences.len() * 212);
    b.i32(188, sequences.len() as i32);
    b.i32(192, descs as i32);
    for (i, s) in sequences.iter().enumerate() {
        let a = anims + i * 100;
        b.i32(a, -(a as i32));
        b.f32s(a + 8, &[s.fps]);
        b.i32(a + 16, s.frames);
        if !s.moves.is_empty() {
            let table = b.room(s.moves.len() * 44);
            b.i32(a + 20, s.moves.len() as i32);
            b.i32(a + 24, (table - a) as i32);
            for (k, m) in s.moves.iter().enumerate() {
                let at = table + k * 44;
                b.i32(at, m.0);
                b.f32s(at + 8, &[m.1, m.2, m.3]);
                b.f32s(at + 20, &m.4);
                b.f32s(at + 32, &m.5);
            }
        }
        // One record: the position of the arm, its y one value per frame.
        let data = b.room(4 + 6 + 2 + s.frames as usize * 2);
        b.i32(a + 56, (data - a) as i32);
        b.at(data, &[1, 0x04]);
        b.i16(data + 4 + 2, 6);
        b.at(data + 10, &[s.frames as u8, s.frames as u8]);
        for f in 0..s.frames {
            b.i16(data + 12 + f as usize * 2, f as i16 * s.sway);
        }
        let d = descs + i * 212;
        b.i32(d, -(d as i32));
        b.text(d + 4, d, s.name);
        b.text(d + 8, d, s.activity);
        b.i32(d + 12, i32::from(s.looping));
        b.i32(d + 20, s.weight);
        b.i32(d + 56, 1);
        let blend = b.room(2);
        b.i16(blend, i as i16);
        b.i32(d + 60, (blend - d) as i32);
        b.i32(d + 68, 1);
        b.i32(d + 72, 1);
    }
    if let Some(path) = include {
        let group = b.room(8);
        b.i32(336, 1);
        b.i32(340, group as i32);
        b.text(group + 4, group, path);
    }

    let texture = b.room(64);
    b.i32(204, 1);
    b.i32(208, texture as i32);
    b.text(texture, texture, "walker");
    let dirs = b.room(4);
    b.i32(212, 1);
    b.i32(216, dirs as i32);
    b.text(dirs, 0, "models/test/");
    let skins = b.room(2);
    b.i32(220, 1);
    b.i32(224, 1);
    b.i32(228, skins as i32);
    let part = b.room(16);
    b.i32(232, 1);
    b.i32(236, part as i32);
    b.text(part, part, "body");
    b.i32(part + 4, 1);
    b.i32(part + 8, 1);
    let model = b.room(148);
    b.i32(part + 12, (model - part) as i32);
    b.at(model, b"square");
    let mesh = b.room(116);
    b.i32(model + 72, 1);
    b.i32(model + 76, (mesh - model) as i32);
    b.i32(model + 80, 4);
    b.i32(mesh + 8, 4);
    for lod in 0..8 {
        b.i32(mesh + 52 + lod * 4, 4);
    }
    b.0
}

pub fn vvd() -> Vec<u8> {
    let mut b = Out(Vec::new());
    b.at(0, b"IDSV");
    b.i32(4, 4);
    b.i32(8, CHECKSUM);
    b.i32(12, 1);
    for lod in 0..8 {
        b.i32(16 + lod * 4, 4);
    }
    b.i32(52, 64);
    b.i32(56, 64);
    b.i32(60, 64 + 4 * 48);
    for (i, c) in [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0f32]].iter().enumerate() {
        let v = 64 + i * 48;
        b.f32s(v, &[1.0, 0.0, 0.0]);
        b.at(v + 12, &[1, 0, 0, 1]);
        let (y, z) = (c[0] * 40.0 - 20.0, ARM_HEIGHT + c[1] * 40.0 - 20.0);
        b.f32s(v + 16, &[0.0, y, z, -1.0, 0.0, 0.0, c[0], 1.0 - c[1]]);
        b.f32s(64 + 4 * 48 + i * 16, &[0.0, 1.0, 0.0, 1.0]);
    }
    b.0
}

pub fn vtx() -> Vec<u8> {
    let mut b = Out(Vec::new());
    b.i32(0, 7);
    b.i32(16, CHECKSUM);
    b.i32(20, 1);
    b.i32(24, 600);
    b.i32(28, 1);
    b.i32(32, 36);
    b.i32(36, 1);
    b.i32(40, 8);
    b.i32(44, 1);
    b.i32(48, 8);
    b.i32(52, 1);
    b.i32(56, 12);
    b.i32(64, 1);
    b.i32(68, 100 - 64);
    let (g, vertices, indices, strip) = (100usize, 200usize, 300usize, 400usize);
    // Both faces of the square.
    let list: [i16; 12] = [0, 2, 1, 0, 3, 2, 0, 1, 2, 0, 2, 3];
    b.i32(g, 4);
    b.i32(g + 4, (vertices - g) as i32);
    b.i32(g + 8, list.len() as i32);
    b.i32(g + 12, (indices - g) as i32);
    b.i32(g + 16, 1);
    b.i32(g + 20, (strip - g) as i32);
    for i in 0..4usize {
        let v = vertices + i * 9;
        b.at(v, &[0, 1, 2, 1]);
        b.i16(v + 4, i as i16);
        b.at(v + 6, &[1, 0, 0]);
    }
    for (i, ix) in list.iter().enumerate() {
        b.i16(indices + i * 2, *ix);
    }
    b.i32(strip, list.len() as i32);
    b.i32(strip + 8, 4);
    b.i16(strip + 16, 1);
    b.at(strip + 18, &[1]);
    b.at(600, &[0; 8]);
    b.0
}

/// The usual test NPC as files below the game folder. `run_all` lives in the included model.
pub fn files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("models/test/walker.mdl", mdl(&own_sequences(), Some("models/test/walker_anims.mdl"))),
        ("models/test/walker.vvd", vvd()),
        ("models/test/walker.dx90.vtx", vtx()),
        ("models/test/walker_anims.mdl", mdl(&included_sequences(), None)),
    ]
}
