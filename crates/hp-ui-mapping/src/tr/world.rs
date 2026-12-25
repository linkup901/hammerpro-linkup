use hp_app::i18n::TrTable;

pub const TR: TrTable = &[
    ("world.layout", "Aligned map origins · click to filter", "Origines alignées · cliquer pour filtrer"),
    ("world.paths", "Campaign files", "Fichiers de la campagne"),
    ("world.files", "Optional absolute VMF paths, one per line. The active map uses live edits.", "Chemins VMF absolus facultatifs, un par ligne. La carte active inclut les modifications en cours."),
    ("world.title", "Black Stasis World Mode", "Mode Monde de Black Stasis"),
    ("world.scan", "Scan campaign", "Analyser la campagne"),
    ("world.failed", "World scan stopped", "Analyse interrompue"),
    ("world.summary", "{0} maps · {1} exits · origin {2}", "{0} cartes · {1} sorties · origine {2}"),
    ("world.help", "Offsets align landmarks. Click a local exit to edit it. Scan again after saving other maps.", "Les décalages alignent les repères. Cliquez sur une sortie locale pour la modifier. Relancez après avoir enregistré les autres cartes."),
    ("world.issues", "Only warnings and disconnected maps", "Avertissements et cartes isolées"),
    ("world.disconnected", "No aligned route", "Aucun chemin aligné"),
    ("world.edit", "Edit exit #{0}", "Modifier la sortie nº {0}"),
    ("world.guard", "Confirm the pair in map order first. Only the active map changes.", "Confirmez la paire dans l’ordre des cartes. Seule la carte active change."),
    ("world.map", "Destination", "Destination"),
    ("world.landmark", "Landmark", "Repère"),
    ("world.apply", "Validate and retarget", "Vérifier et rediriger"),
    ("world.saved", "Exit updated. Scan again to refresh.", "Sortie modifiée. Relancez l’analyse."),
];
