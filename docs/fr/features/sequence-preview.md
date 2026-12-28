[Documentation](../README.md) > Fonctionnalités > Sequence Preview | [English](../../en/features/sequence-preview.md) | [Русский](../../ru/features/sequence-preview.md)

# Sequence Preview (aperçu des séquences)

Sequence Preview joue les scènes scriptées dans la [vue joueur](player-view.md) (`F6`) : les PNJ marchent, tournent, s'animent, portent leur lumière et vous voient ou non, sans lancer le jeu. Rien ne change dans la map.

## Jouer une scène

1. Appuyez sur `F6` et lancez la scène comme la map le fait : entrez dans son trigger, appuyez sur son bouton ou attendez son `logic_auto`.
2. Promenez-vous et regardez. `R` relance la logique de la map depuis le début.
3. `O` masque ou affiche les informations de la scène.

Un PNJ participe quand un script, un template ou un `ai_script_conditions` le nomme, ou quand il a une sortie `OnFound...` ou `OnLost...`. Les autres restent comme dans l'éditeur.

## Ce qui s'affiche

- **Cône de vue** au sol, à la distance et à l'angle réels du PNJ : vert quand il vous voit, rouge sinon.
- **Étiquette** au-dessus de chaque PNJ : son script et ce qu'il fait, puis pourquoi il vous voit ou non. Une ligne s'arrête là où quelque chose gêne ses yeux.
- **Lumière** : la vitesse de rotation de la lumière qu'il porte, son maximum, et son écart avec la direction du PNJ. La ligne commence par `!` au-dessus de 120 degrés par seconde ou au-delà de 45 degrés sur le côté.
- **Anneaux** : les distances des `ai_script_conditions` actifs, avec la condition qui manque encore.
- **Ligne pointillée** : le chemin à venir. Bleue, elle suit le graphe de nœuds du jeu (`maps/graphs/<map>.ain`) ; orange, c'est une supposition en ligne droite, faute de graphe ou de chemin. Le jeu écrit ce graphe au premier chargement d'une map compilée ; la vue signale une map recompilée depuis.
- Le journal **Entrées et sorties** signale aussi les erreurs : PNJ introuvable ou occupé, séquence ou point d'attache absent du modèle.

## Ce qui est joué

- `scripted_sequence` : tous les déplacements, animations d'attente, d'entrée, d'action et de fin, **Next Script**, scripts du même nom qui s'attendent, `BeginSequence`, `MoveToPosition`, `CancelSequence` et les sorties, sauf `OnScriptEvent01` à `08`.
- `point_template` et `env_entity_maker` (`ForceSpawn`, `ForceSpawnAtEntityOrigin`) : leurs entités n'existent pas avant. Une seule copie est montrée.
- `SetParent`, `SetParentAttachment`, `SetParentAttachmentMaintainOffset`, `ClearParent`, la clé **Parent** et `logic_measure_movement`.
- `prop_dynamic` : `SetAnimation`, `SetDefaultAnimation`, `OnAnimationDone`.
- `ai_script_conditions`, `OnFoundPlayer`, `OnFoundEnemy`, `UpdateEnemyMemory`, `ai_relationship` envers le joueur.
- `point_viewcontrol` : la vue passe à la caméra. `Escape` revient à vos yeux, la scène continue. Son **Path Corner** n'est pas suivi.
- `Kill` (avec tout ce qui est attaché) et `SetHealth 0` sur un PNJ : il déclenche `OnDeath`, tombe en ragdoll, et ce qu'il porte disparaît deux secondes plus tard.
- Les props physiques, les physbox, la casse et les explosions, dès qu'une entrée (`EnableMotion`, `Break`, `Explode`, `ForceSpawn`...) les libère.

## Comme dans le jeu

- Un PNJ dans un script **vous ignore**, même s'il vous voit. Seuls des dégâts ou `CancelSequence` arrêtent le script, et `OnFoundPlayer` vient après. Pour interrompre une scène près du joueur, utilisez un `ai_script_conditions` qui annule les scripts.
- Un script sans **Override AI** ne prend pas un PNJ déjà dans un autre script. Il déclenche `OnCancelSequence` et réessaie chaque seconde.
- Un script qui n'est pas **Repeatable** ne joue qu'une fois.
- `logic_measure_movement` cherche ses entités quand il apparaît. Si elles viennent plus tard d'un template, envoyez `SetMeasureTarget` après l'apparition.
- Sans **Preserve entity names**, le jeu renomme les entités d'un template qui se servent l'une de l'autre.

## Ce qui n'est pas simulé

Le combat : un PNJ qui attaque se tourne vers vous, vient à environ 300 unités et vise, rien de plus. Ni les scènes chorégraphiées (`logic_choreographed_scene`), les PNJ qui se gênent, l'ouverture des portes, le fondu entre animations, ou la correction de position après une animation qui déplace le corps sans son origine.

## Avec une IA (MCP)

`play_scene` joue une scène sans vue et renvoie chaque acteur au fil du temps, ce qu'il voit, les événements et la vitesse des lumières :

```json
{
  "fire": [{"target": "squad_start", "input": "Trigger"}],
  "player": [{"feet": [0, -900, 0]}, {"feet": [0, 0, 0], "at": 12}],
  "seconds": 30,
  "every": 0.5
}
```

`at` est en secondes. `fire` accepte aussi `Interrupt` sur un PNJ, qui représente des dégâts.

## Pages liées

- [Vue joueur](player-view.md)
- [E/S et vue logique](io-logical-view.md)

---
[Retour à l'index de la documentation](../README.md)
