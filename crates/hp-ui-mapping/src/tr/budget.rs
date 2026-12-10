use hp_app::i18n::TrTable;

pub const TR: TrTable = &[
    ("budget.title", "Near a map limit", "Proche d'une limite de la carte"),
    (
        "budget.intro",
        "This edit raised a limit that is already near its maximum:",
        "Cette modification augmente une limite d\u{e9}j\u{e0} proche de son maximum :",
    ),
    ("budget.rise", "{0}: +{1} (now {2} of {3}, {4}%)", "{0} : +{1} (maintenant {2} sur {3}, {4} %)"),
    ("budget.never", "Don't show again for this map", "Ne plus afficher pour cette carte"),
    ("budget.snooze", "Snooze for 1 hour", "Masquer pendant 1 heure"),
    ("budget.ok", "OK", "OK"),
];
