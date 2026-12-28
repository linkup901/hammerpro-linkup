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

## Related pages

- [Player view](player-view.md)
- [I/O and logical view](io-logical-view.md)

---
[Back to the documentation index](../README.md)
