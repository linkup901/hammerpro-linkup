use hp_app::i18n::TrTable;

pub const TR: TrTable = &[
    ("smartground.title", "Smart ground", "Pose intelligente"),
    ("smartground.prompt", "{0} props could be smart grounded.", "{0} props pourraient être posés intelligemment."),
    ("smartground.prompt_one", "1 prop could be smart grounded.", "1 prop pourrait être posé intelligemment."),
    (
        "smartground.preview_note",
        "Selected. Orange: where they are; green: where they would go.",
        "Sélectionnés. Orange : leur place actuelle ; vert : où ils iraient.",
    ),
    ("smartground.preview", "Preview", "Aperçu"),
    (
        "smartground.preview_tip",
        "Select them and draw their base before and after",
        "Les sélectionner et dessiner leur base avant et après",
    ),
    ("smartground.apply", "Smart ground", "Poser intelligemment"),
    (
        "smartground.apply_tip",
        "Seat them on the slope now, in one undo step",
        "Les caler dans la pente maintenant, en une étape d'annulation",
    ),
    ("smartground.not_now", "Not now", "Pas maintenant"),
    ("smartground.never", "Don't ask for this map", "Ne plus demander pour cette carte"),
];
