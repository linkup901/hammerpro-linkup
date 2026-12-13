# Prep for Workshop

**Map > Map information > Prep for Workshop...** checks a mod, or a whole campaign, against the rules of a Steam Workshop and tells you what can ship, what must change and which release shape fits. It works offline from a built-in rule table. It only reads the mod folder. Automatic fixes go to a staging copy, and CSEET never uploads or publishes anything.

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
| `show_workshop` | Opens the window. |