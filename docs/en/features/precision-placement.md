[Documentation](../README.md) > Features > Precision Placement

# Precision Placement

Puts models and brushes in exact contact with what is around them, on their real shapes, and extends beams so they meet a surface with no gap. **Tools > Placement and props > Precision placement**.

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

Steps below 1 unit are meant for models. The compiler rounds brush planes, so a small step of a brush can open or close hairline gaps.

## Extend to meet

Select one or more beams (any brush, turned or not) and press **Extend to meet**. The end of the long direction that is nearest to a surface grows, or shrinks, until it meets the ceiling, platform, wall, slope, terrain or model straight ahead.

- **No gap.** On a flat face the end takes the very plane of that face, with the numbers of the map, so both are one plane for the compiler too.
- **Uneven surfaces** (terrain, models) are met by the best fitting flat cut, pushed in just far enough that no gap is left anywhere. The message says how far it goes in. **keep the end square** keeps the angle of the end instead.
- **No texture stretching.** The long sides keep their planes and their texture exactly; the texture of the end turns with the end and keeps its scale.
- An end that already goes into a surface stays as it is, because that may be intended. **also cut back** trims it to the surface.
- An end joined to another selected brush stays, so a beam made of several brushes only grows at its outer ends.
- Where only a part of the end has a surface ahead (the edge of a platform), it meets that surface and does not run on to something far behind it.

## Map inspector

**Scan the map** looks at the whole map in the background and lists:

| Kind | Meaning | Fix |
| --- | --- | --- |
| Floating, Buried | a prop above or sunk into the surface below (same check and tolerance as [Check for problems](check-problems.md)) | Settle |
| Badly supported | a prop with a foot in the air whose weight is not over the feet that carry | Balance |
| Beam stops short | the end of a beam up to 8 units before a surface | Extend to meet |
| Brush gap, Model gap | faces of two brushes, or two big models, up to 1 unit apart | extend the face, or make contact |
| Misaligned | two faces side by side with a lip of up to 0.5 unit | level the lower face |
| Coplanar overlap | two visible faces in one plane that overlap and can flicker | by hand |

A click on a line selects the object and looks at the place from the side. **Fix** corrects it in one undo step. **Intended** marks it as accepted for this map (kept in the map's sidecar file, not in the VMF).

Props sunk into terrain are not listed unless they are mostly gone: trees and rocks are embedded on purpose. World and `func_detail` brushes that overlap in one plane are not listed: the compiler cuts them against each other.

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
