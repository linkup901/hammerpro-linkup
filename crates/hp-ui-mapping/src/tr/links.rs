//! CSEET: texts of the links between windows that show the same data (`hp_app::links`).

use hp_app::i18n::TrTable;

pub const TR: TrTable = &[
    ("links.open_limits", "Map information: Limits", "Informations sur la map : Limites"),
    (
        "links.open_limits_tip",
        "The same limits as a list in Map information, with the last compile's counts, the edicts, the lightmaps and the texture memory",
        "Les m\u{ea}mes limites en liste dans Informations sur la map, avec les nombres de la derni\u{e8}re compilation, les edicts, les lightmaps et la m\u{e9}moire des textures",
    ),
    ("links.open_budget", "Open the Budget panel", "Ouvrir le panneau Budget"),
    (
        "links.open_budget_tip",
        "The same limits as a docked panel that stays open while you edit: pins, history and the biggest users of each limit",
        "Les m\u{ea}mes limites dans un panneau ancr\u{e9} qui reste ouvert pendant l'\u{e9}dition : \u{e9}pingles, historique et plus gros consommateurs de chaque limite",
    ),
    ("links.show_edict_fixes", "Show fixes ({0})", "Afficher les corrections ({0})"),
    (
        "links.show_edict_fixes_tip",
        "Open Check for problems on the edict optimizer's suggestions only: each one can be fixed there, with the edicts it saves",
        "Ouvrir la v\u{e9}rification des probl\u{e8}mes sur les seules suggestions de l'optimiseur d'edicts : chacune peut y \u{ea}tre corrig\u{e9}e, avec les edicts \u{e9}conomis\u{e9}s",
    ),
    (
        "links.no_edict_fixes",
        "The edict optimizer lists no fix for this advice right now: the entities are referenced (name, outputs, parent), its checks are off in Checks and automation, or the check is still running",
        "L'optimiseur d'edicts ne propose aucune correction pour ce conseil pour l'instant : les entit\u{e9}s sont r\u{e9}f\u{e9}renc\u{e9}es (nom, sorties, parent), ses v\u{e9}rifications sont d\u{e9}sactiv\u{e9}es dans V\u{e9}rifications et automatisation, ou la v\u{e9}rification est encore en cours",
    ),
    ("links.show_in_assets", "Show files in Map assets", "Afficher les fichiers dans Ressources de la map"),
    (
        "links.show_in_assets_tip",
        "Open the Map assets tab on this model: its files, where they come from, what is missing and the pack tick",
        "Ouvrir l'onglet Ressources de la map sur ce mod\u{e8}le : ses fichiers, leur provenance, ce qui manque et la case d'empaquetage",
    ),
    ("links.show_in_models", "Show in Models", "Afficher dans Mod\u{e8}les"),
    (
        "links.show_in_models_tip",
        "Open Map information > Models on this model: how many the map uses, in which classes, its share of the static prop limit and its $staticprop flag",
        "Ouvrir Informations sur la map > Mod\u{e8}les sur ce mod\u{e8}le : combien la map en utilise, dans quelles classes, sa part de la limite de props statiques et son indicateur $staticprop",
    ),
    ("links.code_filter", "Only {0}*  (show all)", "Seulement {0}*  (tout afficher)"),
    (
        "links.code_filter_tip",
        "Another window asked for the problems of these checks only. Click to list every problem again.",
        "Une autre fen\u{ea}tre a demand\u{e9} seulement les probl\u{e8}mes de ces v\u{e9}rifications. Cliquez pour lister \u{e0} nouveau tous les probl\u{e8}mes.",
    ),
];