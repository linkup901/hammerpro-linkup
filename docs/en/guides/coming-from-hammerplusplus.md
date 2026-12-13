# Coming from Hammer or Hammer++

CSEET can arrange the whole editor like the editor you already know, so you can start mapping right away.

## Pick a layout

- **First-run setup**: on the first page, answer *Coming from Hammer or Hammer++?*. The choice sets the shortcuts, the camera controls **and** the whole GUI layout. Under **Hammer++**, tick **Dark theme** to get the **Hammer++ (dark)** layout.
- **Later**: **Settings > Interface**. Pick **Hammer Pro**, **Classic Hammer**, **Hammer++**, **Hammer++ (dark)** or **Custom**. The switch applies live (no restart).
- **Hammer++ (dark)** is Hammer++ in every way (menus, toolbars, 2x2 views, narrow dock, shortcuts, camera controls, folded extras, black 2D/3D backgrounds, red selection) but keeps Hammer Pro's dark theme instead of the Windows grey look. Reset keeps it dark. Script: `layout hammerppdark`; MCP: `set_layout` with `preset: "hammerppdark"`.
- **Reset layout to preset** applies the preset again and folds the extras groups. When you change the layout by hand (open a group, turn the grey look off...), the choice becomes **Custom**; reset goes back to the preset you started from.

| | Hammer Pro | Classic Hammer | Hammer++ |
|---|---|---|---|
| Menus | File, Edit, Map, View, Tools, Window, Help, Other, Team Mapping, MCP | File, Edit, Map, View, Tools, Window, Help. Team Mapping, MCP and Other move to **Tools > CSEET extras** | same as Classic Hammer |
| Tool palette (left) | every tool | Selection, Camera, Entity, Block, Texture application, Apply current texture, Decal, Overlay, Clipping, Vertex, Path, Displacement, Cordon, Propper (Hammer Pro's *Brushes to prop*) | Classic Hammer + Polygon, Sprinkle, Physics |
| Top toolbar | Hammer Pro order | Hammer order: file, edit, groups (carve, group, ungroup, ignore groups), hide, grid, cordon, show, display, render | Classic Hammer + 3D skybox, fog preview and particles toggles |
| Views | 2x2: 3D, Top, Front, Side | 2x2: 3D top-left, Top top-right, Front bottom-left, Side bottom-right | same |
| Right side | dock with tabs | narrow (260 px) object bar: Textures (texture group, current texture, Browse, Replace), Entity, Visgroups, Prefabs | same |
| Status bar | every field | Hammer's fields: help text, selection, cursor position, size, snap, grid | same |
| Colours | dark theme, dark grey 2D | Windows grey theme, black 2D and 3D backgrounds, red selection | same |
| Shortcuts | Hammer Pro keys | Hammer keys | Hammer++ keys |
| Camera | Hammer Pro | Hammer (Z mouselook, WASD) | Hammer++ (hold Space or middle mouse) |
| Extras | all shown | folded | folded |

## Show only Hammer++ features

**Settings > Interface > Show only Hammer++ features** folds away every Hammer Pro / CSEET-only button, panel and toolbar so the editor looks like Hammer++. They are grouped; each group can be opened again on its own (Settings > Interface, the **⋯** button under the tool palette, a right click on the toolbar or **Tools > CSEET extras**). The same switch is in **View > Show / hide** (the overlay panel), and the guided tour points at it. The state is saved with the settings.

| Group id | What it holds |
|---|---|
| `extras.mesh_tools` | Extrude, Bevel, Loop cut, Knife, Slice |
| `extras.spline_tools` | Curve, Road, Pipe, Catwalk, Spline, Foliage |
| `extras.helper_tools` | Measure, Prop to brushes, Send to Blender, Isolate |
| `extras.toolbar_display` | Displacement walkable, Collision only, Fog volumes, Detail preview, Simulate ropes, Player view, Primitive stats |
| `extras.dock_panels` | Outliner, Map assets, Lighting, History panels |
| `extras.status_audit` | Problems and limits checks, lighting, game launch, MCP and FPS in the status bar |
| `extras.menus` | Team Mapping, MCP and Other top menus |

Folded tools keep their shortcuts and menu entries, so nothing is lost.

## Hammer++ feature map

Shortcuts are the ones of the Hammer++ preset (they match Hammer++'s `hammerplusplus_keybindings.cfg` defaults).

### Tools (left palette)

| Hammer++ | Shortcut | Hammer Pro / CSEET | Where |
|---|---|---|---|
| Selection tool | Shift+S | Select | palette, Tools menu |
| Magnify | Shift+G | *gap*: mouse wheel zooms in 2D/3D | - |
| Camera | Shift+C | Camera | palette |
| Entity tool | Shift+E | Entity | palette |
| Block tool | Shift+B | Block | palette |
| Texture application | Shift+A | Texture | palette |
| Apply current texture | Shift+T | Apply current texture | palette |
| Apply decals | Shift+D | Decal | palette |
| Overlay | Shift+O | Overlay | palette |
| Clipping | Shift+X | Clip | palette |
| Vertex manipulation | Shift+V | Vertex | palette |
| Path | - | Path | palette |
| Polygon tool | Shift+N | Polygon | palette |
| Sprinkle | Shift+F | Sprinkle | palette |
| Physics (simulate props) | Shift+P | Physics (Shift+P is Displacement in the Hammer Pro keys) | palette |
| Displacement sculpt (Face Edit > Paint geometry) | - | Displacement tool | palette |
| Cordon | - | Cordon tool, toggle cordon | palette, toolbar |
| Propper | Ctrl+Shift+P | Brushes to prop | palette, Tools menu |

### File

| Hammer++ | Shortcut | Hammer Pro / CSEET | Where |
|---|---|---|---|
| New / Open / Save | Ctrl+N / Ctrl+O / Ctrl+S | same | File, toolbar |
| Save As | - | Save as (Ctrl+Shift+S) | File |
| Export / Export again | - | Export selection, Export again (Alt+B) | File |
| Run Map (normal / expert) | F9 | Run map (F9), Compile now; expert sequences import `hammerplusplus_sequences.cfg` | File, toolbar compile button |
| Load / unload pointfile, portal file | - | same | Map |

### Edit

| Hammer++ | Shortcut | Hammer Pro / CSEET | Where |
|---|---|---|---|
| Undo / Redo | Ctrl+Z / Ctrl+Y | same | Edit |
| Cut / Copy / Paste / Paste special | Ctrl+X/C/V, Ctrl+Shift+V | same | Edit |
| Select all / Select none | Ctrl+Shift+A / Shift+Q | same | Edit |
| Find entities | Ctrl+Shift+F | Find entities | Edit |
| Replace (textures) | Ctrl+Shift+R | Replace textures | Tools |
| Properties | Alt+Enter | Properties | Edit |
| Ignore groups | Ctrl+W | Toggle ignore groups | Edit, toolbar |
| Edit mode (gizmo / box) | X | Cycle edit mode | Edit |
| Gizmo orientation | J | Toggle gizmo local (Ctrl+J in Hammer Pro keys) | Edit |
| Move to world / tie to entity | Ctrl+Shift+W / Ctrl+T | same | Tools |
| Tie individually | Ctrl+Shift+T | Tie each to entity | Tools |

### Map

| Hammer++ | Shortcut | Hammer Pro / CSEET | Where |
|---|---|---|---|
| Snap to grid | Shift+W | Toggle snap | Map, toolbar |
| Show grid | Shift+R | Toggle grid | Map, toolbar |
| Grid smaller / larger | [ / ] | same | Map |
| Check for problems | Alt+P | Check problems | Map, toolbar |
| Map properties, Entity report, Map information | - | same | Map |
| Go to brush number | Ctrl+Shift+G | Go to brush | Map |
| Show 3D grid | P | Toggle grid 3D | Map |

### View

| Hammer++ | Shortcut | Hammer Pro / CSEET | Where |
|---|---|---|---|
| 2D Top / Front / Side | F2 / F3 / F4 | View top / side / front | View |
| 3D textured / shaded | F5 / Shift+F5 | View 3D textured / flat | View |
| Lighting preview (baked) | Ctrl+F5 | Render baked | View |
| Next / previous pane | F7 / Shift+F7 | *gap*: click a view or Tab cycles the 2D view | - |
| Autosize 4 views | Ctrl+A | Reset view splits | View |
| Center 2D / 3D on selection | Ctrl+E / Ctrl+Shift+E | same | View |
| Maximize view | Shift+Z | Maximize view | View |
| Quick hide / hide unselected / unhide | H / Ctrl+H / U | Hide selected / Hide unselected / Unhide all | View, toolbar |
| Toggle helpers | Ctrl+Shift+H | Toggle helpers | View, toolbar |
| Show models in 2D | Shift+M | Props 2D / Toggle models | View, toolbar |
| Editor objects | Alt+O | Toggle editor objects | View, toolbar |
| 3D skybox | Alt+V | Toggle skybox 3D | View, toolbar |
| Tool textures | Ctrl+Shift+F2 | Toggle tool textures | View, toolbar |
| Entity names | Ctrl+Shift+N | Toggle entity names | View, toolbar |
| Texture browser | Alt+F8 | Show texture browser | View |
| Model browser / Particle browser / Sound browser | Shift+F10 / F11 / F12 | same | View |
| Visgroups | - | Visgroups panel (right dock) | View |
| Render distance closer / farther (3D) | 1 / 2 | Far plane closer / farther | View |
| 3D statistics | O | Toggle view info | View |

### Tools

| Hammer++ | Shortcut | Hammer Pro / CSEET | Where |
|---|---|---|---|
| Group / Ungroup | Ctrl+G / Ctrl+U | same | Tools, toolbar |
| Carve | Ctrl+Shift+C | Carve | Tools, toolbar |
| Merge | Ctrl+Shift+M | Merge brushes | Tools |
| Make hollow | Ctrl+H | Make hollow | Tools |
| Split face | Ctrl+F | Vertex split face | Tools |
| Transform | Ctrl+M | Transform dialog | Tools |
| Snap selected to grid (individually) | Ctrl+B / Ctrl+Shift+B | same | Tools |
| Flip horizontal / vertical | Ctrl+L / Ctrl+I | same | Tools |
| Texture lock / scale lock | Shift+L | Toggle texture lock / scale lock | Tools, toolbar |
| Move to floor / ceiling (aligned) | Alt+N / Alt+U (Ctrl+Alt) | same | Tools |
| Pivot | Ctrl+P | Toggle pivot (Ctrl+P is the command palette in the Hammer Pro keys) | Tools |
| Vertex scale | Alt+E | Vertex scale | Tools |
| Create prefab / insert prefab | Ctrl+R / Alt+Shift+C | Create prefab / Insert original prefab, Prefabs panel | Tools, dock |
| Instance from selection | Alt+S | Create instance | Tools |
| Collapse instances | - | Collapse instances | Tools |
| Lighting preview bake | L / I (in 3D) | Bake lighting / Bake around camera | Map |
| Colour picker | C (in 3D) | Edit color | Edit |
| Hidden objects to visgroup | - | Hidden to visgroup | View |
| Sculpt blend (4-way) | 1-4, [ ] | Displacement tool alpha paint | palette |

### Other Hammer++ features

| Hammer++ | Hammer Pro / CSEET |
|---|---|
| Gizmo (translate G / rotate R / scale E) | Selection gizmo, same keys, click cycles the mode |
| Box selection that waits for Enter | Settings > Selection > box confirm |
| Live transform preview | Settings > Selection > live transform |
| Discord Rich Presence | Settings > Discord |
| Instance auto-refresh | Settings > Instances |
| Lighting preview options (sun / ambient samples) | Map > Bake lighting options (`light_plus`) |
| Multiblend / 4-way blend | Displacement tool |
| FGD `hammerplusplus_fgd.fgd` | loaded automatically |
| Sprinkle definitions | read from the Hammer++ folder |
| Autosave | Settings > Editing |

## Gaps

- **Magnify tool**: not a palette tool; the mouse wheel zooms every view.
- **Next / previous pane (F7)**: no shortcut; click the view.
- **2D grid colours** (`Grid`, `Grid10`, `Grid1024` of `hammerplusplus_settings.ini`): Hammer Pro has no grid colour setting yet; the presets set only the 2D/3D background and selection colours.
- **Floating MFC windows**: Hammer's entity properties is a floating dialog; CSEET docks it (it can be floated from the dock tab).
- **Icons**: the palette keeps Hammer Pro's icons; the order and grouping follow Hammer.
- **Toolbar docking**: Hammer's toolbars can be dragged anywhere; CSEET's toolbar is fixed at the top (reorder in the right-click menu).

## MCP

`get_layout`, `set_layout` (preset, reset, hammer_grey), `list_layout_groups`, `set_layout_group` and `set_hammerpp_only` control all of the above. See [MCP](../../MCP.md).
