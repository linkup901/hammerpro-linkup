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
    (
        "transitions.tab",
        "Transitions",
        "Transitions",
    ),
    (
        "transitions.tab_tip",
        "Level transitions: changelevel pairs, compare the landmark area with the next map, the mod map order",
        "Transitions de niveau : paires de changelevel, comparer la zone du landmark avec la map suivante, l'ordre des maps du mod",
    ),
    (
        "transitions.changelevels",
        "Changelevels",
        "Changelevels",
    ),
    (
        "transitions.none",
        "This map has no trigger_changelevel",
        "Cette map n'a aucun trigger_changelevel",
    ),
    (
        "transitions.landmark",
        "landmark {0}",
        "landmark {0}",
    ),
    (
        "transitions.compare",
        "Compare",
        "Comparer",
    ),
    (
        "transitions.confirm",
        "Turn on sync",
        "Activer la synchro",
    ),
    (
        "transitions.confirm_tip",
        "Confirm this pair in the mod map order: transition sync only runs for confirmed pairs",
        "Confirmer cette paire dans l'ordre des maps du mod : la synchro de transition ne s'applique qu'aux paires confirmées",
    ),
    (
        "transitions.comparing",
        "Reading the other map...",
        "Lecture de l'autre map...",
    ),
    (
        "transitions.save_first",
        "Save the map first: the other map is read from its folder",
        "Enregistrez d'abord la map : l'autre map est lue dans son dossier",
    ),
    (
        "transitions.compare_title",
        "Around landmark {0}, compared with {1}",
        "Autour du landmark {0}, comparé à {1}",
    ),
    (
        "transitions.summary",
        "{0} the same, {1} only here, {2} only in the other map, {3} changed (radius {4})",
        "{0} identiques, {1} seulement ici, {2} seulement dans l'autre map, {3} modifiés (rayon {4})",
    ),
    (
        "transitions.offset_hint",
        "Much of the other map sits shifted by {0} {1} {2} from the landmark: the landmark is probably off in one of the maps",
        "Une grande partie de l'autre map est décalée de {0} {1} {2} par rapport au landmark : le landmark est sans doute mal placé dans l'une des maps",
    ),
    (
        "transitions.col_status",
        "Difference",
        "Différence",
    ),
    (
        "transitions.col_here",
        "This map",
        "Cette map",
    ),
    (
        "transitions.col_other",
        "Other map",
        "Autre map",
    ),
    (
        "transitions.only_here",
        "only here",
        "seulement ici",
    ),
    (
        "transitions.only_other",
        "only in the other map",
        "seulement dans l'autre map",
    ),
    (
        "transitions.changed",
        "changed",
        "modifié",
    ),
    (
        "transitions.choose_all",
        "Choose all",
        "Tout choisir",
    ),
    (
        "transitions.choose_none",
        "Choose none",
        "Ne rien choisir",
    ),
    (
        "transitions.copy",
        "Copy from other map ({0})",
        "Copier depuis l'autre map ({0})",
    ),
    (
        "transitions.copy_tip",
        "Make the chosen differences match the other map, in this map only and in one undo step: objects only here are deleted, objects only there are copied here, changed ones are replaced. The other map is never written",
        "Aligner les différences choisies sur l'autre map, dans cette map seulement et en une étape d'annulation : les objets seulement ici sont supprimés, ceux seulement là-bas sont copiés ici, les modifiés sont remplacés. L'autre map n'est jamais écrite",
    ),
    (
        "transitions.copied",
        "{0} objects removed, {1} copied from the other map (one undo step)",
        "{0} objets supprimés, {1} copiés depuis l'autre map (une étape d'annulation)",
    ),
    (
        "transitions.order_title",
        "Mod map order ({0})",
        "Ordre des maps du mod ({0})",
    ),
    (
        "transitions.order_help",
        "One map per line, in play order. Neighbours in this list are synced; guessed neighbours are offered once",
        "Une map par ligne, dans l'ordre de jeu. Les voisines dans cette liste sont synchronisées ; les voisines devinées sont proposées une fois",
    ),
    (
        "transitions.order_hint",
        "map01\nmap02\nmap03",
        "map01\nmap02\nmap03",
    ),
    (
        "transitions.order_apply",
        "Save order",
        "Enregistrer l'ordre",
    ),
    (
        "transitions.import",
        "Import from folder",
        "Importer depuis le dossier",
    ),
    (
        "transitions.import_tip",
        "Build the order from the changelevel targets found in the VMFs and BSPs of this map's folder",
        "Construire l'ordre à partir des cibles de changelevel trouvées dans les VMF et BSP du dossier de cette map",
    ),
    (
        "transitions.imported",
        "Map order: {0} maps",
        "Ordre des maps : {0} maps",
    ),
    (
        "transitions.yes",
        "Yes",
        "Oui",
    ),
    (
        "transitions.no",
        "No",
        "Non",
    ),
    (
        "transitions.never",
        "Never",
        "Jamais",
    ),
    (
        "transitions.never_tip",
        "Never offer this pair again",
        "Ne plus jamais proposer cette paire",
    ),
    (
        "transitions.stop_asking",
        "Don't ask again",
        "Ne plus demander",
    ),
    (
        "transitions.stop_asking_tip",
        "Stops these suggestions for every map. Turn them back on in Settings > Transitions.",
        "Arrête ces propositions pour toutes les maps. Réactivez-les dans Paramètres > Transitions.",
    ),
    (
        "transitions.stop_asking_where",
        "Back on: Settings > Transitions",
        "Réactiver : Paramètres > Transitions",
    ),
    (
        "transitions.stopped",
        "Transition sync suggestions are off. Turn them back on in Settings > Transitions.",
        "Les propositions de synchro de transition sont désactivées. Réactivez-les dans Paramètres > Transitions.",
    ),
    (
        "transitions.forget",
        "Forget",
        "Oublier",
    ),
    (
        "transitions.prompt_title",
        "Transition sync",
        "Synchro de transition",
    ),
    (
        "transitions.prompt",
        "{0} looks like it follows {1}: turn on transition sync between them?",
        "{0} semble suivre {1} : activer la synchro de transition entre elles ?",
    ),
    (
        "transitions.why_name",
        "Guessed from the map names",
        "Deviné d'après les noms des maps",
    ),
    (
        "transitions.why_changelevel",
        "A trigger_changelevel links them",
        "Un trigger_changelevel les relie",
    ),
    (
        "transitions.issue_missing",
        "trigger_changelevel {0} leads to {1}, which is not in the folder of this map",
        "Le trigger_changelevel {0} mène à {1}, absente du dossier de cette map",
    ),
    (
        "transitions.issue_no_landmark",
        "trigger_changelevel {0}: {1} has no info_landmark named {2}",
        "trigger_changelevel {0} : {1} n'a aucun info_landmark nommé {2}",
    ),
    (
        "transitions.issue_no_reverse",
        "{0} has no changelevel back to this map with landmark {1}",
        "{0} n'a aucun changelevel de retour vers cette map avec le landmark {1}",
    ),
    (
        "transitions.issue_angles",
        "The landmark {0} has other angles in {1}",
        "Le landmark {0} a d'autres angles dans {1}",
    ),
];
