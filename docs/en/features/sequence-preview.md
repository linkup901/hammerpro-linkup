[Documentation](../README.md) > Features > Sequence Preview | [Français](../../fr/features/sequence-preview.md) | [Русский](../../ru/features/sequence-preview.md)

# Sequence Preview

Sequence Preview plays scripted scenes in the [player view](player-view.md) (`F6`): NPCs walk, turn and animate, carry their lights, and see you or not, without starting the game. Nothing in the map changes.

## Playing a scene

1. Select what starts the scene (a `logic_relay`, a `point_template`, a script...), press `F6`, then `G`. Or start it the way the map does: walk into its trigger, press its button, shoot its glass (click). `J` puts you where the editor camera was.
2. Walk around and watch. `R` starts the logic of the map again from the beginning.
3. `O` hides or shows the scene overlay.

An NPC takes part when a script, a template or an `ai_script_conditions` names it, or when it has an `OnFound...` or `OnLost...` output. The others stand as in the editor.

## What the overlay shows

- **View cone** on the floor, at the real distance and angle of the NPC: green when it sees you, red when it does not.
- **Label** over each NPC: its script and what it does, then why it sees you or not ("too far: 2300 of 2048", "blocked by a wall (brush 12)"...). A line ends where something is in the way of its eyes.
- **Light**: how fast the light an NPC carries turns, its fastest turn so far, and how far it points away from where the NPC faces. The line starts with `!` above 120 degrees per second (it looks like a jerk) or beyond 45 degrees to the side.
- **Rings**: the distances of the `ai_script_conditions` that are on, with the condition that is still missing.
- **Dotted line**: the way ahead. Blue follows the node graph of the game (`maps/graphs/<map>.ain`), orange is a straight guess because there is none or because it has no way there. The game writes the graph when it first loads a compiled map; the view tells when the map was compiled again since.
- The **Inputs and outputs** log also tells mistakes: a script that finds no NPC, a busy NPC, a sequence or attachment the model does not have.

## What plays

- `scripted_sequence`: all move types, pre-action idle, entry, action and post-action idle animations, **Next Script**, scripts of the same name that wait for each other, `BeginSequence`, `MoveToPosition`, `CancelSequence` and the outputs, except `OnScriptEvent01` to `08`.
- `point_template` and `env_entity_maker` (`ForceSpawn`, `ForceSpawnAtEntityOrigin`): their entities do not exist until then. One copy is shown.
- `SetParent`, `SetParentAttachment`, `SetParentAttachmentMaintainOffset`, `ClearParent`, the **Parent** key, and `logic_measure_movement`.
- `prop_dynamic`: `SetAnimation`, `SetDefaultAnimation`, `OnAnimationDone`.
- `ai_script_conditions`, `OnFoundPlayer`, `OnFoundEnemy`, `UpdateEnemyMemory`, `ai_relationship` about the player.
- `point_viewcontrol`: the view goes to the camera. `Escape` goes back to your eyes while the scene goes on. Its **Path Corner** is not followed.
- `Kill` (with everything parented) and `SetHealth 0` on an NPC: it fires `OnDeath`, falls as a ragdoll, and what hangs on it goes two seconds later.
- Physics props, physboxes, breaking and explosions, from the moment an input (`EnableMotion`, `Break`, `Explode`, `ForceSpawn`...) sets them free.

## Like in the game

- An NPC in a script **ignores you**, even when it sees you. Only damage or `CancelSequence` ends the script, and `OnFoundPlayer` comes after. To break off a scene near the player, use an `ai_script_conditions` that cancels the scripts.
- A script without **Override AI** cannot take an NPC that is in another script. It fires `OnCancelSequence` and tries again every second.
- A script that is not **Repeatable** plays once.
- `logic_measure_movement` looks its entities up when it appears. When they come from a template later, send `SetMeasureTarget` after the spawn.
- Without **Preserve entity names** the game renames the entities of a template that use each other.

## What is not simulated

Fighting: an NPC that attacks only turns to you, comes to about 300 units and aims. Also choreographed scenes (`logic_choreographed_scene`), NPCs in each other's way, opening doors, blending between animations, and the correction of the place at the end of an animation that moves the body but not its origin.

## Designing a scene in the editor

This works in the normal 2D and 3D views, without `F6`.

- **Distances**: select one or more `ai_script_conditions`, or an NPC. Rings show the distances they test, and the NPC shows its view cone. Drag the violet handle of a ring to change the keyvalue (steps of 10, `Shift`: 1). The other selected conditions with the same distance change with it. One undo step.
- **Test player**: right-click the floor > **Test player here**, or **View > Diagnostics > Test player**. His label tells which conditions would fire there (`+`) and what the others miss (`-`). Drag him by the disc at his feet, turn him with the disc in front of him, click the lower disc to make him crouch. Without a selection he tests every condition of the map.
- **In `F6`**: `PgUp` and `PgDn` change the distance of the nearest running condition by 50, with `Shift` that of all conditions with the same distance. `P` keeps the change: it is written into the map when you leave, as one undo step, and the console names it. Without `P` the console only tells what you tried.
- **Actor of the selected script**: with a `scripted_sequence` selected, its NPC stands at the script in the first frame of the action animation. **View > Show / hide > Actor in the last frame** shows the end instead.

### Scene timeline

**View > Panels > Scene timeline**.

1. Choose the **Start**: a relay, template, trigger, button or script, or select one and press **Selected**. For a trigger its output fires, as if the player walked in.
2. Choose the **Player**: not there, the test player, or the way you walked in the last `F6` view.
3. If something earlier in the map matters, such as a door that is open by then, choose it under **Before the start** (see below).
4. Press **Simulate**. It runs in the background. With **Auto** on it runs again after each change of the map.

Every actor has a lane: blue walks, teal turns, orange animations, violet waits, grey without a script. The green line below says when it sees the player. Below are the doors that move (brown open, light brown opening or closing, grey closed; hover to read which output did it), the lights, the sounds, the conditions that fired, and a lane for each entity that sends outputs. Click or drag in the lanes to move the playhead, `Space` plays; the views show the actors, doors, trains and lights at that moment (projected light shows best in the Lit render mode). `Ctrl` + wheel zooms, `Shift` + wheel moves. Click a bar to select its script.

Drag a diamond to change the delay of its output. Drag the white end of a bar to change the one value that decides it: a delay, or the **Refire Interval** of a `logic_timer`. Steps of 0.1 s, `Shift`: finer. An end without a white line follows from the walking distance, the length of the animation, a train that passes a `path_track`, or the player; hover it to read which.

**Warnings** lists what may be wrong: a script above or under the floor or without room for the NPC, no way in the node graph, a missing sequence, NPC or target, **No Interruptions** on an NPC that an alarm watches, a light that turns faster than 120 degrees per second or points more than 45 degrees aside for over half a second, several projected lights with shadows at once, and an NPC that walks through a door that is closed at that moment, with what opens it. NPCs open a `prop_door_rotating` themselves, so that one only counts when it is locked. Click one to go there.

#### Before the start

The simulation begins with the map as it spawns: all doors closed, no relay used. **Before the start** is a list of earlier starts that are played through quickly first, one after the other, each until its last output came and the doors rest. Starts that open doors in the way of the NPCs are suggested at the top. If the last one in the list leads to the start of the scene itself, the scene begins at that moment and does not start twice. While they are played the player is away and touches nothing. The list is kept for each map until you close the editor. The map does not change.

#### Compare with the game

1. Start the game with the launch option `-condebug`, type `developer 2` in the console and play the scene. The file is `console.log` in the mod folder.
2. Simulate the same scene, press **Compare with game log...** and open the file. If the scene started several times in it, choose the **Start in the log**; the last one is chosen first.

A pink triangle at the bottom of a lane shows when the game did it, with a line to where the preview does; hover it for both times. The list on the right has the biggest differences first, then what happened only in the game and only in the preview. Click one to go there. It is compared again after each simulation. **Remove** takes the comparison away.

Compared are the inputs that the scene sends and when the scripts fire their outputs. Entities that this map does not have are only counted. Of a file above 96 MB only the end is read.

## With an AI (MCP)

`play_scene` plays a scene without a view and returns every actor over time, what it sees, the events and the speed of the lights:

```json
{
  "fire": [{"target": "squad_start", "input": "Trigger"}],
  "player": [{"feet": [0, -900, 0]}, {"feet": [0, 0, 0], "at": 12}],
  "seconds": 30,
  "every": 0.5
}
```

`at` is in seconds. `fire` also takes `Interrupt` on an NPC, which stands for damage.

`test_player` puts the test player somewhere and tells which conditions would fire. `scene_timeline` simulates into lanes, tells for every bar which value of the map decides its end, and lists the warnings. With `log_file` it also returns the comparison with the game as rows. `before` is the list of earlier starts, such as `["cp_scan.Trigger"]`.

## Related pages

- [Player view](player-view.md)
- [I/O and logical view](io-logical-view.md)

---
[Back to the documentation index](../README.md)
