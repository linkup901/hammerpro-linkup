//! CSEET Sequence Preview, the design side: the Scene timeline and the test player of the editor views.

use hp_app::Action;
use hp_app::i18n::TrTable;

use super::Package;
use crate::app::HammerProApp;

pub(crate) mod panel;

pub(crate) struct SceneDesign;

const HANDLED: &[Action] = &[Action::ToggleTestPlayer, Action::SceneTimeline];

impl Package for SceneDesign {
    fn handled(&self) -> &'static [Action] {
        HANDLED
    }

    fn handle(&self, app: &mut HammerProApp, ctx: &egui::Context, action: Action) -> bool {
        match action {
            Action::ToggleTestPlayer => hp_ui_viewports::design::toggle_player(&mut app.state),
            Action::SceneTimeline => panel::open(&mut app.state, None),
            _ => return false,
        }
        ctx.request_repaint();
        true
    }

    fn tick(&self, app: &mut HammerProApp, ctx: &egui::Context) {
        panel::tick(&mut app.state, ctx);
    }

    fn map_loaded(&self, app: &mut HammerProApp) {
        panel::forget(&mut app.state);
    }

    fn translations(&self) -> TrTable {
        TR
    }
}

const TR: TrTable = &[
    ("scene_tl.start", "Start", "Départ"),
    ("scene_tl.warnings", "Warnings: {0}", "Avertissements : {0}"),
    ("scene_tl.warnings_tip", "Show or hide what may be wrong in this scene", "Afficher ou masquer ce qui peut clocher dans cette scène"),
    ("scene_tl.go", "Click: go there", "Clic : y aller"),
    ("scene_tl.warn_floating", "{0} is {1} units above the floor: put it on the floor", "{0} est à {1} unités au-dessus du sol : posez-le au sol"),
    ("scene_tl.warn_sunk", "{0} is {1} units under the floor: put it on the floor", "{0} est à {1} unités sous le sol : posez-le au sol"),
    ("scene_tl.warn_room", "{0}: no room for the NPC there, {1} is in the way", "{0} : pas de place pour le PNJ, {1} gêne"),
    ("scene_tl.warn_route", "The node graph has no way to {0}: the walk is a straight guess", "Le graphe de nœuds ne mène pas à {0} : le trajet est deviné en ligne droite"),
    ("scene_tl.warn_sequence", "{0}: the model of {1} has no sequence {2}", "{0} : le modèle de {1} n'a pas de séquence {2}"),
    ("scene_tl.warn_actor", "{0}: the map has no NPC named {1}", "{0} : la carte n'a pas de PNJ nommé {1}"),
    ("scene_tl.warn_target", "{0} fires at a name nothing has then: {1}", "{0} vise un nom que rien ne porte à ce moment : {1}"),
    ("scene_tl.warn_interrupt", "{0} has No Interruptions, but an alarm watches its NPC: shots do not end the script, only CancelSequence does", "{0} a No Interruptions, mais une alarme surveille son PNJ : les tirs n'arrêtent pas le script, seul CancelSequence le fait"),
    ("scene_tl.warn_fast", "{0} turns {1} degrees per second: it looks like a jerk above 120", "{0} tourne à {1} degrés par seconde : au-dessus de 120 on voit une saccade"),
    ("scene_tl.warn_aside", "{0} points up to {1} degrees to the {2} of where {3} faces", "{0} pointe jusqu'à {1} degrés vers la {2} par rapport au regard de {3}"),
    ("scene_tl.warn_shadows", "{0} projected lights with shadows at once, the game shows one: {1}", "{0} lumières projetées avec ombres en même temps, le jeu en montre une : {1}"),
    ("scene_tl.game", "Game: {0}", "Jeu : {0}"),
    ("scene_tl.game_tip", "Show or hide the comparison with the game", "Afficher ou masquer la comparaison avec le jeu"),
    ("scene_tl.game_open", "Compare with game log...", "Comparer au journal du jeu..."),
    ("scene_tl.game_open_tip", "Shows in the lanes when the game did the same, and lists the differences. Simulate the scene first.", "Montre dans les lignes quand le jeu a fait la même chose, et liste les écarts. Simulez d'abord la scène."),
    ("scene_tl.game_help", "To make a log: start the game with the launch option -condebug, type developer 2 in the console and play the scene. The file is console.log in the mod folder.", "Pour créer un journal : lancez le jeu avec l'option de lancement -condebug, tapez developer 2 dans la console et jouez la scène. Le fichier est console.log dans le dossier du mod."),
    ("scene_tl.game_files", "Console log", "Journal de la console"),
    ("scene_tl.game_failed", "The log cannot be read: {0}", "Impossible de lire le journal : {0}"),
    ("scene_tl.game_start", "Start in the log", "Départ dans le journal"),
    ("scene_tl.game_remove", "Remove", "Retirer"),
    ("scene_tl.game_empty", "This log has no inputs and outputs: developer 2 was not on.", "Ce journal n'a ni entrées ni sorties : developer 2 n'était pas actif."),
    ("scene_tl.game_no_start", "The start of this scene is not in the log. Was it played, and is the right start chosen above?", "Le départ de cette scène n'est pas dans le journal. A-t-elle été jouée, et le bon départ est-il choisi en haut ?"),
    ("scene_tl.game_sums", "In both: {0}. Biggest difference {1} s, half are within {2} s.", "Dans les deux : {0}. Plus grand écart {1} s, la moitié sous {2} s."),
    ("scene_tl.game_cut", "The log is big: only its end was read.", "Le journal est gros : seule sa fin a été lue."),
    ("scene_tl.game_unknown", "Names in the log that this map does not have: {0}", "Noms du journal que cette carte n'a pas : {0}"),
    ("scene_tl.game_script", "{0} fires its outputs", "{0} déclenche ses sorties"),
    ("scene_tl.game_both", "game {0} s, preview {1} s ({2})", "jeu {0} s, aperçu {1} s ({2})"),
    ("scene_tl.game_only", "only in the game: {0} s", "seulement dans le jeu : {0} s"),
    ("scene_tl.preview_only", "only in the preview: {0} s", "seulement dans l'aperçu : {0} s"),
    ("scene_tl.before", "Before the start", "Avant le départ"),
    ("scene_tl.before_n", "Before: {0}", "Avant : {0}"),
    ("scene_tl.before_tip", "What happened in the map before this scene. It is played through quickly first, in this order, so the doors, relays and NPCs are as they would be. When the last one leads to the start of the scene, the scene begins there. Kept for this map until the editor is closed; the map does not change.", "Ce qui s'est passé dans la carte avant cette scène. C'est joué rapidement d'abord, dans cet ordre, pour que portes, relais et PNJ soient comme il faut. Si le dernier mène au départ de la scène, la scène commence là. Gardé pour cette carte jusqu'à la fermeture de l'éditeur ; la carte ne change pas."),
    ("scene_tl.before_doors", "Opens doors that are closed in the way of the NPCs:", "Ouvre des portes fermées sur le trajet des PNJ :"),
    ("scene_tl.before_remove", "Click: remove", "Clic : retirer"),
    ("scene_tl.door_closed", "closed", "fermée"),
    ("scene_tl.door_opening", "opening", "s'ouvre"),
    ("scene_tl.door_open", "open", "ouverte"),
    ("scene_tl.door_closing", "closing", "se ferme"),
    ("scene_tl.end_door", "Cannot be dragged: it follows from the way and the speed of the door", "Ne se glisse pas : cela vient du trajet et de la vitesse de la porte"),
    ("scene_tl.end_reset", "Cannot be dragged: {0} closes by itself after its Delay Before Reset", "Ne se glisse pas : {0} se referme seule après son délai (Delay Before Reset)"),
    ("scene_tl.warn_closed", "{0} walks through {1}, which is not open then", "{0} traverse {1}, qui n'est pas ouverte à ce moment"),
    ("scene_tl.warn_locked", "{0} walks through {1}, which is locked", "{0} traverse {1}, qui est verrouillée"),
    ("scene_tl.warn_opener", "Opened by: {0}. If that happens earlier in the map, add it to Before the start.", "Ouverte par : {0}. Si cela arrive plus tôt dans la carte, ajoutez-le à Avant le départ."),
    ("scene_tl.warn_no_opener", "Nothing in the map opens it.", "Rien dans la carte ne l'ouvre."),
    ("scene_tl.all", "All logic", "Toute la logique"),
    ("scene_tl.all_tip", "Also the outputs of the map that the start of this scene did not set off, like music loops", "Aussi les sorties de la carte que le départ de cette scène n'a pas déclenchées, comme les boucles de musique"),
    ("scene_tl.start_tip", "What sets the scene off: a relay, a template, a trigger, a script...", "Ce qui lance la scène : un relais, un modèle, un trigger, un script..."),
    ("scene_tl.map_start", "Map start only", "Début de la carte seulement"),
    ("scene_tl.filter", "Name or class", "Nom ou classe"),
    ("scene_tl.input_tip", "The input that is sent, or the output of a trigger that fires", "L'entrée envoyée, ou la sortie du trigger qui se déclenche"),
    ("scene_tl.from_selection", "Selected", "Sélection"),
    ("scene_tl.from_selection_tip", "Start at the selected relay, trigger, template, button or script", "Partir du relais, trigger, modèle, bouton ou script sélectionné"),
    ("scene_tl.player", "Player", "Joueur"),
    ("scene_tl.player_tip", "Where the player is meanwhile: nowhere, where the test player stands (View > Diagnostics > Test player), or on the way you walked in the last player view (F6)", "Où est le joueur pendant ce temps : nulle part, à la place du joueur de test (Affichage > Diagnostics > Joueur de test), ou sur le chemin parcouru dans la dernière vue joueur (F6)"),
    ("scene_tl.nobody", "Not there", "Absent"),
    ("scene_tl.test_player", "Test player stays there", "Le joueur de test reste là"),
    ("scene_tl.walk", "Recorded F6 walk", "Parcours F6 enregistré"),
    ("scene_tl.walk_of", "Recorded F6 walk ({0} s)", "Parcours F6 enregistré ({0} s)"),
    ("scene_tl.length_tip", "Seconds to simulate", "Secondes à simuler"),
    ("scene_tl.simulate", "Simulate", "Simuler"),
    ("scene_tl.simulate_tip", "Plays the scene in the background. The map does not change.", "Joue la scène en arrière-plan. La carte ne change pas."),
    ("scene_tl.auto", "Auto", "Auto"),
    ("scene_tl.auto_tip", "Simulate again after each change of the map", "Simuler à nouveau après chaque modification de la carte"),
    ("scene_tl.shown", "In the views", "Dans les vues"),
    ("scene_tl.shown_tip", "Show the actors and lights at this moment in the 2D and 3D views. The light of projected textures shows best in the Lit render mode.", "Montrer les acteurs et lumières à cet instant dans les vues 2D et 3D. La lumière des textures projetées se voit le mieux en mode Éclairé."),
    ("scene_tl.old", "The map has changed", "La carte a changé"),
    ("scene_tl.no_graph", "No node graph (maps/graphs): the walks are straight guesses. Load the compiled map in the game once to get one.", "Pas de graphe de nœuds (maps/graphs) : les trajets sont devinés en ligne droite. Chargez une fois la carte compilée dans le jeu pour l'obtenir."),
    ("scene_tl.close", "Close the Scene timeline", "Fermer la chronologie de scène"),
    ("scene_tl.failed", "The simulation failed: {0}", "La simulation a échoué : {0}"),
    ("scene_tl.intro", "Choose what starts the scene and press Simulate. Every actor gets a lane with its walks, animations and waits. Drag a diamond or a white bar end to change a delay in the map.", "Choisissez ce qui lance la scène et appuyez sur Simuler. Chaque acteur a une ligne avec ses trajets, animations et attentes. Glissez un losange ou une fin de barre blanche pour changer un délai dans la carte."),
    ("scene_tl.nothing", "Nothing happened in this time", "Rien ne s'est passé pendant ce temps"),
    ("scene_tl.sounds", "Sounds", "Sons"),
    ("scene_tl.alarms", "Conditions met", "Conditions remplies"),
    ("scene_tl.walks", "walks to", "marche vers"),
    ("scene_tl.runs", "runs to", "court vers"),
    ("scene_tl.turns", "turns", "se tourne"),
    ("scene_tl.waits", "waits", "attend"),
    ("scene_tl.plays", "plays", "joue"),
    ("scene_tl.idles", "idles", "au repos"),
    ("scene_tl.free", "stands, no script", "debout, sans script"),
    ("scene_tl.attacks", "attacks", "attaque"),
    ("scene_tl.dead", "dead", "mort"),
    ("scene_tl.light_on", "on", "allumée"),
    ("scene_tl.end_delay", "Drag the end: it is the delay of {0} ({1})", "Glissez la fin : c'est le délai de {0} ({1})"),
    ("scene_tl.end_timer", "Drag the end: it is the Refire Interval of {0}, which counts for every use of the timer", "Glissez la fin : c'est l'intervalle (Refire Interval) de {0}, valable pour chaque usage du minuteur"),
    ("scene_tl.end_walk", "Cannot be dragged: it follows from the walking distance. Move the script, or let him run.", "Ne se glisse pas : cela vient de la distance à parcourir. Déplacez le script, ou faites-le courir."),
    ("scene_tl.end_turn", "Cannot be dragged: it follows from the turning speed of the NPC", "Ne se glisse pas : cela vient de la vitesse de rotation du PNJ"),
    ("scene_tl.end_animation", "Cannot be dragged: it is the length of the animation. Choose another one, or loop it.", "Ne se glisse pas : c'est la durée de l'animation. Choisissez-en une autre, ou jouez-la en boucle."),
    ("scene_tl.end_script", "Cannot be dragged: it follows at once when {0} is done. Drag the diamond of that output to add a delay.", "Ne se glisse pas : cela suit dès que {0} est fini. Glissez le losange de cette sortie pour ajouter un délai."),
    ("scene_tl.end_train", "Cannot be dragged: a train passes {0} then, so its speed and the way decide. Drag the diamond of that output to add a delay.", "Ne se glisse pas : un train passe {0} à ce moment, sa vitesse et le trajet décident. Glissez le losange de cette sortie pour ajouter un délai."),
    ("scene_tl.end_conditions", "Cannot be dragged: {0} fired, which depends on where the player is", "Ne se glisse pas : {0} s'est déclenché, selon la position du joueur"),
    ("scene_tl.end_player", "Cannot be dragged: the player decides it", "Ne se glisse pas : c'est le joueur qui décide"),
    ("scene_tl.end_start", "Lasts until the end of the simulation, or starts with it", "Dure jusqu'à la fin de la simulation, ou commence avec elle"),
    ("scene_tl.end_other", "Cannot be dragged: no single value of the map decides it", "Ne se glisse pas : aucune valeur unique de la carte n'en décide"),
    ("scene_tl.new_delay", "delay {0} -> {1} s", "délai {0} -> {1} s"),
    ("scene_tl.new_interval", "interval {0} -> {1} s", "intervalle {0} -> {1} s"),
    ("scene_tl.mark_delay", "Drag it to change its delay ({0} s). Shift: finer.", "Glissez-le pour changer son délai ({0} s). Maj : plus fin."),
    ("scene_tl.mark_missing", "Nothing with this name existed at that moment", "Rien de ce nom n'existait à ce moment"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_clean() {
        let p = hp_app::i18n::lint_table(TR);
        assert!(p.is_empty(), "{p:#?}");
    }
}
