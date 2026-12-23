# Prep for Workshop

**File > Publish > Prep for Workshop...** checks a mod, or a whole campaign, against the rules of a Steam Workshop and tells you what can ship, what must change and which release shape fits. It works offline from a built-in rule table. It only reads the mod folder. Automatic fixes go to a staging copy, and CSEET never uploads or publishes anything.

## Where it is

Prep for Workshop is a tab of the **Release window**, next to Build, Report, Checklist, Addon and Publish. **File > Publish > Prep for Workshop...** opens the window on that tab. It used to be a window of its own.

- The other tabs build and publish a Garry's Mod addon for the open map. The Prep for Workshop tab works for every game, with or without a saved map. In a game other than Garry's Mod the window shows only this tab.
- The **Checklist** tab shows two lists: the release checklist of the open map (compiled, leak free, lit, cubemaps...) and, under it, a **Workshop rules** line with the counts of the last audit and a button to this tab.

## What a map needs: one resolver

The audit reads each compiled BSP (materials, static props, entity keys, packed files) and asks Hammer Pro's dependency resolver what those names need. It is the same resolver as [Map assets](map-assets.md), Collect and [Build and save as content](build-content-release.md). It follows VMT textures and include materials, model parts (`.vvd`, `.vtx` variants including `.sw.vtx`, `.phy`, `.ani`), include models, sky sides and wave files. It looks in the mod folder first, then the mod's own VPKs, then the target game's stock VPKs.

- Paths with spaces are followed (`materials/my pack/old wall.vtf`).
- Animation-only include models need no mesh files.
- A game sound name is still matched against every script in the mod's `scripts/` folder, also scripts no manifest lists. Its wave files ship.
- If a VPK cannot be opened the report says so (**Not every content source could be opened**) and the audit goes on with the rest.

## Map assets ticks

The tick list of the [Map assets](map-assets.md) tab ("pack only ticked entries") is where you confirm what ships. The audit honours it and helps you fill it in.

- An entry you unticked for a map is **left out on purpose**. The audit does not call it missing or unused, and the staging copy never gets it. The report lists these files once, under **files are unticked in Map assets**.
- A file one map leaves out still ships when another audited map uses it.
- The ticks are saved with each VMF. The audit finds them for the open map, and for the other maps through **VMF folders** (the open map's folder is always searched). A map whose VMF is not found has no ticks.
- The report has **tick suggestions**, each with its reason: untick a file that has the path of a stock file, or a type the target does not accept; tick again a file a map uses that the stock game does not have.
- **Apply to the open map's Map assets ticks** writes the suggestions into the open map's tick list. Nothing ships differently until you look at the list and compile or build. **Open Map assets** takes you there.

## Targets
| Target | Package | Notes |
| --- | --- | --- |
| Half-Life 2 (20th Anniversary Update, 2024+) | folder or VPK, packed by the in-game uploader | Content items mount everywhere; Campaign items mount only from the Workshop menu. No captions or loose VCDs from Workshop VPKs. |
| Half-Life 2 episodes | same Workshop as HL2 (app 220) | |
| Garry's Mod | GMA with addon.json | gmad whitelist, 512x512 baseline JPEG icon, gmad / gmpublish. |
| Left 4 Dead 2 | VPK with addoninfo.txt | `addonSteamAppID 550`. |
| Portal 2, Team Fortress 2 | one BSP per item | Custom content packed into the BSP. |
| Counter-Strike 2 | not possible | Source 2 only. |

Each rule in the table names its source. Rules marked unconfirmed come from community guides, or from looking at the Workshop items installed on this PC, not from an official Valve page. Check them again before you publish. `workshop_targets` lists the table and its sources.

## The audit

Choose the target, the mod folder (by default the active game configuration's folder) and the scope: the whole campaign (every map in `maps/` except review, test and backup copies) or chosen maps. The audit reads the compiled BSPs and checks:

- **Entities** that are not in the target's stock FGD. These need the mod's game code. It says which ones come from the mod's own FGD.
- **Shaders** used by the map's materials, model materials included, that stock games do not have. These need `game_shader_dx9.dll`.
- **BSP version and static prop lump version**.
- **Stock overrides**: mod files that have the same path as a file in the target's VPKs (the "Mansion 4 mistake"). As a content item, they would replace the stock file in every game. Files packed into a BSP that override stock files are listed separately.
- **Prefix**: shipped files that do not carry the mod prefix (a folder or file name that starts with it).
- **Missing and unused assets**: references that are in neither the mod, the map's pakfile nor the stock game, and mod files no audited map uses.
- **Transitions** that lead to maps outside the release.
- **Chapters, menu, captions, VScript, gameinfo**.
- **Custom game code**: the DLLs in `bin`.
- **Size** against the target's limit, if it has one.

The report recommends a **release shape**:

- **Workshop only**: no map needs custom code or shaders.
- **Workshop lite + full mod**: some maps do.
- **Full mod only**: every map does.

Every item has a severity and a reason, and one of three actions:

- an **automatic fix**;
- a **user task**, with steps;
- a **decision**, answered with buttons.

## Automatic fixes (staging copy only)

The staging folder must be outside the mod folder. It must also be empty, or one that Prep for Workshop made earlier. Turn on **Dry run** first to see what would happen.

- **pack**: copies what ships into `<staging>\<prefix>`, including files from the mod's own VPKs, and writes a VPK if you pick VPK or both.
- **prefix_rename**: renames unprefixed textures (`.vtf`) to `materials/<prefix>/...` and updates the VMTs that use them. Materials and models are named inside compiled BSPs and models, so they are listed for you to rename in the VMFs and QCs, and then recompile.
- **strip_unused**: leaves out files that no audited map uses.
- **drop_blocked_files**: leaves out file types the target refuses. Chapter, menu and caption files are always left out.
- **metadata**: writes `addoninfo.txt` (L4D2) or `addon.json` (Garry's Mod).
- **thumbnails**: makes a placeholder preview image at the target's size. Replace it before you publish.
- **size_check**: reports the final size.

## Checklist

Save the checklist to a JSON file, for example in the staging folder. Run the audit again after each change. Automatic checks tick themselves when they are no longer reported, and your own ticks are kept. The progress is counted per map, and **Export as markdown** writes the report with its ticks.

## MCP

| Tool | Does |
| --- | --- |
| `workshop_targets` | The rule table and its sources. |
| `workshop_audit` | Runs the audit (read only). |
| `workshop_report` | The items, JSON or markdown. |
| `workshop_decide` | Answers a decision. |
| `workshop_apply_fixes` | Writes the staging copy. `dry_run` is on by default. |
| `workshop_checklist` | Reads, ticks, syncs and exports the checklist. |
| `workshop_ticks` | The tick suggestions with reasons and the files left out; `apply` writes them into the open map's Map assets ticks. |
| `open_release_window` with `tab: "workshop"` | Opens the Release window on the Prep for Workshop tab. |
| `show_workshop` | The old name of that call. It still works and answers with `renamed_to`. |

`workshop_audit` takes `vmf_dirs` (where the VMFs are, for the ticks). `workshop_checklist` also returns the open map's release checklist rows (`include_release`, on by default), so one call shows both lists.