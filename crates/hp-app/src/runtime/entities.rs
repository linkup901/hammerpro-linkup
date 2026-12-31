use hp_vmf::Id;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetKind {
    Material,
    Decal,
    Sprite,
    Sound,
    Particle,
}

impl AssetKind {
    pub fn is_material(self) -> bool {
        matches!(self, AssetKind::Material | AssetKind::Decal | AssetKind::Sprite)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AssetPick {
    pub kind: AssetKind,
    pub entities: Vec<Id>,
    pub world: bool,
    pub key: String,
    pub label: String,
    pub current: String,
    pub result: Option<String>,
}

impl AssetPick {
    pub fn pending(pick: &Option<AssetPick>, kinds: &[AssetKind]) -> bool {
        pick.as_ref().is_some_and(|p| p.result.is_none() && kinds.contains(&p.kind))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyvalueClip {
    pub class: String,
    pub keys: Vec<(String, String)>,
    pub targetname: Option<String>,
}

#[derive(Debug, Default)]
pub struct EntitiesRuntime {
    pub asset_pick: Option<AssetPick>,
    pub clipboard: Option<KeyvalueClip>,
    pub show_find_replace: bool,
    pub help_class: Option<String>,
    pub edit_color: bool,
    pub display_color_window: bool,
    pub show_soundscapes: bool,
    pub sound_window: bool,
    pub particle_window: bool,
    pub set_max_distance: bool,
    pub rename_references: bool,
    /// CSEET: the selected line of the entity properties, and the last frame that drew it.
    selected_key: Option<String>,
    key_frame: Option<u64>,
}

/// The views may be drawn before the panel, so a line counts as on screen a frame longer.
const KEY_FRAMES: u64 = 2;

impl EntitiesRuntime {
    pub fn select_key(&mut self, key: &str) {
        self.selected_key = Some(key.trim().to_ascii_lowercase());
    }

    pub fn selected_key(&self) -> Option<&str> {
        self.selected_key.as_deref()
    }

    pub fn key_selected(&self, key: &str) -> bool {
        self.selected_key.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(key))
    }

    /// Every list of entity properties calls it while it is drawn.
    pub fn show_key(&mut self, frame: u64) {
        self.key_frame = Some(frame);
    }

    pub fn key_on_screen(&self, key: &str, frame: u64) -> bool {
        self.key_selected(key) && self.key_frame.is_some_and(|f| frame.saturating_sub(f) <= KEY_FRAMES)
    }
}
