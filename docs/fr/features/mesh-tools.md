[Documentation](../README.md) > Fonctionnalités > Outils boucle d'arêtes et couteau | [English](../../en/features/mesh-tools.md) | [Русский](../../ru/features/mesh-tools.md)

# Outils boucle d'arêtes et couteau

Deux outils de maillage à la manière de Hammer Source 2 qui laissent toujours des brushes convexes valides, plus **Étendre la face jusqu'au plan**.

## Outil boucle d'arêtes (`Alt+Maj+R`)

**Outils > Sommets et arêtes > Outil boucle d'arêtes**, la barre d'outils (après l'outil biseau) ou `Maj+R`.

1. Survolez une arête dans n'importe quelle vue (3D : l'arête visible sous le curseur ; 2D : les arêtes vues comme des lignes, brushes sélectionnés d'abord). Son **anneau d'arêtes** s'affiche en jaune à travers tous les brushes qui le partagent, et le contour de chaque boucle en vert.
2. Déplacez la souris **le long de l'arête** pour faire glisser la boucle (sur la grille ; `Alt` : libre ; `Maj` : centrée).
3. La **molette** au-dessus de l'arête change le nombre de boucles (1 à 32). Hors d'une arête, la molette zoome.
4. Clic (ou `Entrée`) : insérer. Chaque brush de l'anneau est coupé par des plans : chaque morceau est convexe et garde ses textures. Une seule étape d'annulation.

Barre d'options : **Boucles** et **Espacement régulier**. Scripts : options `cuts` et `even`.

## Outil couteau (`Alt+Maj+K`)

1. Cliquez sur une face de brush : la face est choisie et le premier point posé.
2. Cliquez d'autres points : ils restent sur le plan de la face et s'aimantent aux **coins**, aux **arêtes** ou à la **grille** (`Alt` : libre).
3. Les vues montrent la coupe de chaque segment en vert.
4. `Entrée`, double clic ou **Couper** : couper. `Retour arrière` ou clic droit : retirer le dernier point, `Échap` : effacer.

Chaque segment devient un plan passant par le segment, perpendiculaire à la face, qui ne coupe que les morceaux qu'il survole : une ligne coudée donne plusieurs morceaux convexes. Avec **Couper tous les brushes sélectionnés**, la ligne coupe aussi les brushes sélectionnés en dessous. Une seule étape d'annulation (**Couteau**).

## Étendre la face jusqu'au plan

**Outils > Opérations sur les faces > Étendre la face jusqu'au plan**, avec exactement deux faces sélectionnées : la première est amenée sur le plan de la seconde. Le brush est étendu ou rogné et reste convexe ; les côtés sans face sont retirés.

## Différences avec Hammer, Hammer++ et Hammer Source 2

- Hammer et Hammer++ n'ont ni boucle d'arêtes ni couteau (seulement l'outil de découpe à un plan).
- Hammer Source 2 ajoute des arêtes à un seul maillage ; ici une boucle ou une ligne de couteau est une vraie coupe entre brushes convexes, et le plan traverse tout le morceau coupé.