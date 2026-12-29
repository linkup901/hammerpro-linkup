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

## Concevoir une scène dans l'éditeur

Ceci fonctionne dans les vues 2D et 3D normales, sans `F6`.

- **Distances** : sélectionnez un ou plusieurs `ai_script_conditions`, ou un PNJ. Des anneaux montrent les distances testées, et le PNJ montre son cône de vue. Glissez la poignée violette d'un anneau pour changer la valeur (pas de 10, `Maj` : 1). Les autres conditions sélectionnées avec la même distance suivent. Une seule étape d'annulation.
- **Joueur de test** : clic droit sur le sol > **Joueur de test ici**, ou **Affichage > Diagnostics > Joueur de test**. Son étiquette dit quelles conditions se déclencheraient là (`+`) et ce qui manque aux autres (`-`). Glissez-le par le disque à ses pieds, tournez-le avec le disque devant lui, cliquez le premier disque pour l'accroupir. Sans sélection, il teste toutes les conditions de la carte.
- **Dans `F6`** : `PgUp` et `PgDn` changent de 50 la distance de la condition active la plus proche, avec `Maj` celle de toutes les conditions de même distance. `P` garde le changement : il est écrit dans la carte quand vous partez, en une étape d'annulation, et la console le nomme. Sans `P`, la console dit seulement ce que vous avez essayé.
- **Acteur du script sélectionné** : avec un `scripted_sequence` sélectionné, son PNJ se tient à l'endroit du script, dans la première image de l'animation. **Affichage > Afficher / masquer > Acteur dans la dernière image** montre la fin.

### Chronologie de scène

**Affichage > Panneaux > Chronologie de scène**.

1. Choisissez le **Départ** : un relais, modèle, trigger, bouton ou script, ou sélectionnez-en un et appuyez sur **Sélection**. Pour un trigger, sa sortie se déclenche, comme si le joueur entrait.
2. Choisissez le **Joueur** : absent, le joueur de test, ou le chemin parcouru dans la dernière vue `F6`.
3. Si quelque chose de plus tôt dans la carte compte, comme une porte déjà ouverte, choisissez-le sous **Avant le départ** (voir plus bas).
4. Appuyez sur **Simuler**. Cela tourne en arrière-plan. Avec **Auto**, cela recommence après chaque modification de la carte.

Chaque acteur a une ligne : bleu les trajets, vert d'eau les rotations, orange les animations, violet les attentes, gris sans script. Le trait vert dessous dit quand il voit le joueur. Suivent les portes qui bougent (brun ouverte, brun clair en mouvement, gris fermée ; survolez pour lire quelle sortie en est la cause), les lumières, les sons, les conditions remplies, et une ligne par entité qui envoie des sorties. Cliquez ou glissez dans les lignes pour déplacer la tête de lecture, `Espace` lance la lecture ; les vues montrent les acteurs, portes, trains et lumières à cet instant (la lumière projetée se voit le mieux en mode Éclairé). `Ctrl` + molette zoome, `Maj` + molette déplace. Cliquez une barre pour sélectionner son script.

Glissez un losange pour changer le délai de sa sortie. Glissez la fin blanche d'une barre pour changer la seule valeur qui en décide : un délai, ou le **Refire Interval** d'un `logic_timer`. Pas de 0,1 s, `Maj` : plus fin. Une fin sans trait blanc vient de la distance, de la durée de l'animation, d'un train qui passe un `path_track`, ou du joueur ; survolez-la pour savoir.

**Avertissements** liste ce qui peut clocher : un script au-dessus ou sous le sol ou sans place pour le PNJ, aucun chemin dans le graphe de nœuds, une séquence, un PNJ ou une cible qui manque, **No Interruptions** sur un PNJ qu'une alarme surveille, une lumière qui tourne à plus de 120 degrés par seconde ou pointe à plus de 45 degrés de côté pendant plus d'une demi-seconde, plusieurs lumières projetées avec ombres à la fois, et un PNJ qui traverse une porte fermée à ce moment, avec ce qui l'ouvre. Les PNJ ouvrent eux-mêmes une `prop_door_rotating` : elle ne compte que verrouillée. Cliquez pour y aller.

#### Avant le départ

La simulation commence avec la carte telle qu'elle apparaît : portes fermées, aucun relais utilisé. **Avant le départ** est une liste de départs antérieurs joués rapidement d'abord, l'un après l'autre, chacun jusqu'à sa dernière sortie et l'arrêt des portes. Ceux qui ouvrent des portes sur le trajet des PNJ sont proposés en haut. Si le dernier de la liste mène au départ de la scène, la scène commence à ce moment et ne démarre pas deux fois. Pendant ce temps le joueur est absent et ne touche rien. La liste est gardée pour chaque carte jusqu'à la fermeture de l'éditeur. La carte ne change pas.

#### Comparer avec le jeu

1. Lancez le jeu avec l'option de lancement `-condebug`, tapez `developer 2` dans la console et jouez la scène. Le fichier est `console.log` dans le dossier du mod.
2. Simulez la même scène, appuyez sur **Comparer au journal du jeu...** et ouvrez le fichier. Si la scène y a démarré plusieurs fois, choisissez le **Départ dans le journal** ; le dernier est pris d'abord.

Un triangle rose en bas d'une ligne montre quand le jeu l'a fait, avec un trait vers le moment de l'aperçu ; survolez-le pour les deux temps. La liste à droite donne d'abord les plus grands écarts, puis ce qui n'est arrivé que dans le jeu et que dans l'aperçu. Cliquez pour y aller. La comparaison se refait après chaque simulation. **Retirer** l'enlève.

Sont comparées les entrées que la scène envoie et le moment où les scripts déclenchent leurs sorties. Les entités que cette carte n'a pas sont seulement comptées. D'un fichier de plus de 96 Mo, seule la fin est lue.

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

`test_player` place le joueur de test et dit quelles conditions se déclencheraient. `scene_timeline` simule en lignes, dit pour chaque barre quelle valeur de la carte décide de sa fin, et liste les avertissements. Avec `log_file`, il renvoie aussi la comparaison avec le jeu en lignes. `before` est la liste des départs antérieurs, comme `["cp_scan.Trigger"]`.

## Pages liées

- [Vue joueur](player-view.md)
- [E/S et vue logique](io-logical-view.md)

---
[Retour à l'index de la documentation](../README.md)
