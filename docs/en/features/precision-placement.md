[Documentation](../README.md) > Features > Precision Placement

# Precision Placement

Puts models and brushes in exact contact with what is around them, on their real shapes, and extends beams so they meet a surface with no gap. **Tools > Placement and props > Precision Placement...** opens the panel; **Extend beam to meet surface** is also in **Tools > Vertices and edges**, the switches of Contact Assist in **View > Diagnostics**. Every command can be given a shortcut and is in the command palette.

The assistant says precisely what is happening and leaves the decision to you: an overlap you want stays, and nothing moves unless you press a command. The receiving object never moves.

## Distances

Distances are in Hammer units and signed: **+** is a gap, **−** is a depth. The number is the true distance; within the tolerance (0.01 by default) it is called a contact.

| Distance | Status | Colour |
| ---: | --- | --- |
| over 4 | separated | grey |
| 0.5 to 4 | approaching | blue |
| 0.01 to 0.5 | almost touching | yellow |
| within ±0.01 | contact | green |
| −0.01 to −1 | penetrating | red |
| below −1 | intersecting | red |

What is measured: the triangles of a model after its angles, `modelscale` and body groups, the planes of a brush, the displaced surface of a displacement. Tool textures (trigger, clip, hint, skip, skybox...), hidden objects and the 3D skybox room are never receiving surfaces. When only the collision model of a prop goes into something and the visible mesh does not, the panel warns about it.

## The panel

**Precision Placement...** opens it. The top shows the contacts of the selection, then the distance under every foot (front left, front right, rear left, rear right). Point at a button for a moment: the views show where the objects would go (green, or red when they would still overlap something). A click is one undo step.

| Button | What it does |
| --- | --- |
| **Make Contact** | Closes the exact gap to the nearest surface, or moves out of an overlap until it just touches. |
| **Remove Intersection** | Moves outward by the shortest way until clear of everything. |
| **Align to Surface** | Turns the side that faces the surface flat onto it and touches. The turn around the normal stays. |
| **Centre on Surface** | Centres on the face it is on, along that face only. |
| **Offset**, **Embed** | Keeps a gap, or goes in on purpose, by the number next to it. |
| **Flush** | Two selected faces: the object of the first one moves until both lie in one plane. **may turn** lets it rotate when they are not parallel. |
| **Best seat** | For lamps, books and gauges on desks and shelves, level or sloped: settles the object, and tilts it only when that leaves a smaller gap under its feet. |
| **Settle** | Lowers until first contact, or lifts out of the ground. |
| **Balance** | Tilts so three feet carry the weight and no foot is in the ground. |
| **Conform** | Turns to the slope under it, then settles. |
| **Extend to meet** | See below. |
| **Small steps** | 0.01, 0.1, 0.5 or 1 unit, away from or closer to the nearest surface, or along an axis. |

Best seat, Settle, Balance and Conform handle several selected objects one after the other, lowest first, so a book on a box follows the box. **Several objects as one** moves them as one rigid object instead.

After Best seat the message says when an object would tip over or stands on a part of its base only. Best seat leaves a gauge, picture or shelf that hangs on a wall where it is, and anything with no surface within 48 units below it: use **Against wall** for those.

Steps below 1 unit are meant for models. The compiler rounds brush planes, so a small step of a brush can open or close hairline gaps.

## Contact Assist, the live mode

**Contact Assist** shows the contact while you drag, and for a selection at rest. Switch it on and off in the panel or the menu. It covers up to 400 objects at a time and changes nothing by itself: an ordinary drag moves exactly as without it.

- **Colours** on both objects around the contact (blue, yellow, green, red as in the table above; purple while the object is held against a surface), always with the number, a sign and a word beside the cursor.
- **Contact area.** When the objects touch, the exact touching area is filled and outlined: a table on its whole foot frame looks different from a table on one leg.
- **Which surface the number is about:** the surface that holds the object, else the close surface it moves toward, else the nearest one.
- **X-ray.** While an object is inside another one, the receiving object becomes see-through and the buried part is solid red, with the line where both surfaces cross. It works during a drag; `xray_at_rest` shows it for a selection at rest too.
- **Embedded as before.** A rock that was in the ground before the drag and goes no deeper is called embedded: its number stays, without red and without X-ray.

### Keys during a drag

| Key | What it does |
| --- | --- |
| hold `V` | **Magnet.** Closes the last 16 units to the nearest surface, never enters a surface, and slides along it when you go on moving. Pull away more than 16 units, or let the key go, and the object is free. The grid still applies along the surface. An overlap deeper than 0.5 that was there before the drag is left alone. |
| `B` | With **Landing place** on: moves the object to the projected place at once. Also works on a selection without a drag. |

The magnet keeps to the direction you drag in: on one arrow of the gizmo it closes the gap along that arrow only. Move with a gizmo plane, in a 2D view, or with `G` to slide freely over a wall. **Turn to the surface** (`magnet_align`) also turns the nearest side of the object flat onto it.

### Landing place

A green outline shows where the object would come to rest: against a wall within the magnet distance, else straight down (up to 1024 units). Dotted lines join it to the object with the distance on them. Red: something is in the way there.

### Surface following

Once the object touches a surface, a drag keeps it on that surface: up and down terrain, over steps, along walls and ceilings. A rock that was embedded in the ground stays embedded by the same depth, and an object on the ground or a wall passes props on its way instead of climbing them. **Follow the slope** (`follow_align`) also turns it with the surface; the turn around the normal stays.

### Contact camera

A small window that looks along the nearest contact, so the gap is seen from the side: the object's cut in orange, the surface's in white. It gets closer as the gap closes. **Freeze angle** keeps the side; **Second camera** adds a view at right angles. It uses a 1 degree lens from far away, which is flat like an orthographic view.

### Settings of the live mode

In `settings.toml` under `[placement.contact]`: `enabled`, `tolerance`, `almost`, `approach`, `deep`, `reach`, `mode`, `cursor_distance`, `xray`, `xray_at_rest`, `magnet_key`, `magnet_distance`, `magnet_align`, `camera`, `camera_second`, `projection`, `project_key`, `follow`, `follow_align`. The keys take a key name such as `V` or `F7`.

## Extend to meet

Select one or more beams (any brush, turned or not) and press **Extend to meet**. The end of the long direction that is nearest to a surface grows, or shrinks, until it meets the ceiling, platform, wall, slope, terrain or model straight ahead.

- **No gap.** On a flat face the end takes the very plane of that face, with the numbers of the map, so both are one plane for the compiler too.
- **Uneven surfaces** (terrain, models) are met by the best fitting flat cut, pushed in just far enough that no gap is left anywhere. The message says how far it goes in. **keep the end square** keeps the angle of the end instead.
- **No texture stretching.** The long sides keep their planes and their texture exactly; the texture of the end turns with the end and keeps its scale.
- An end that already goes into a surface stays as it is, because that may be intended. **also cut back** trims it to the surface.
- Trees, plants, small and loose props are not something to build against: such an end stays and the message says it was skipped. Grass and leaves are passed.
- An end joined to another selected brush stays, so a beam made of several brushes only grows at its outer ends.
- Where only a part of the end has a surface ahead (the edge of a platform), it meets that surface and does not run on to something far behind it.

## Map inspector

**Scan the map** looks at the whole map in the background and lists:

| Kind | Meaning | Fix |
| --- | --- | --- |
| Floating, Buried | a prop above or sunk into the surface below (same check and tolerance as [Check for problems](check-problems.md)) | Settle |
| Badly supported | a prop with a foot in the air whose weight is not over the feet that carry | Balance |
| Off its wall | a picture, a board or a shelf in the air, up to 24 units in front of a wall | Make Contact with the wall, never down |
| Beam stops short | the end of a beam just before a surface (up to 2 units), touching nothing | Extend to meet |
| Brush gap, Model gap | faces of two brushes, or two big models, up to 0.25 unit apart | extend the face, or make contact |
| Misaligned | two faces side by side with a lip of up to 0.25 unit | level the lower face |
| Coplanar overlap | two visible faces in one plane that overlap and can flicker | by hand |

Left out as intended: trees, plants and rocks, posts and signs in the ground, loose physics props, leaning things, and things a wall or a ceiling holds. The MCP tool lists them too with `natural`.

Two sorts are one line with a count above the list, tick it to see them one by one: the same model equally high or deep three times or more (the same for a gap between beams), and everything up to 1 unit, which is hard to see.

A click on a line selects the object and looks at the place from the side. **Fix** corrects it in one undo step. **Intended** marks it as accepted for this map (kept in the map's sidecar file, not in the VMF).

The list is kept short on purpose: trees, plants, rocks, debris and ragdolls are left out, and so are props sunk into terrain and things that hang far above the ground. World and `func_detail` brushes that overlap in one plane are not listed: the compiler cuts them against each other.

## For the AI (MCP)

| Tool | Use |
| --- | --- |
| `contact_report` | Measure: contacts, contact area, distance per foot, collision warnings. |
| `precise_place` | One command: `make_contact`, `remove_intersection`, `align`, `offset`, `embed`, `centre`, `settle`, `balance`, `conform`, `seat`, `step`, `step_out`; `dry_run` only answers. |
| `flush_faces` | Make two faces flush. |
| `extend_to_meet` | Extend beams; `ends`, `direction` or `face` choose the end. |
| `contact_inspector`, `contact_inspector_fix` | Scan the map, then fix, go to, accept. |
| `contact_points` | Your own contact points of a model, for the `custom_points` mode (kept in the map's sidecar file). |

Every result is measured again on the map after the change.

## Differences from Hammer and Hammer++

Hammer and Hammer++ snap to a grid and to bounding boxes; closing a gap to a slope, to terrain or to a model is done by eye, and extending a turned beam means moving its vertices by hand.
