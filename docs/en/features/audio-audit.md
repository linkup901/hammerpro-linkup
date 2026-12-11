# Audio audit

The audio audit checks a map's sounds the way the engine will play them: sound files and soundscripts that are
missing, soundscapes that are not loaded, sounds that will be heard through walls, rooms with the wrong reverb,
walkable materials with the wrong footsteps, and places where nothing plays. It is ported from the Map Audit
Tool's audio tools and made generic: it works with any Source game whose content is mounted, and knows no game,
mod or path of its own.

Open it with **Map > Audio audit...** (or **Map information > Audio**), then press **Analyze**. The audit runs in
the background; click a line to select what it is about.

Without mounted game content only the checks that need none run (empty sounds, soundscape triggers, radius
overlaps, probes and occlusion). Everything else reads the mounted content through the game's search paths and
VPKs.

## What it checks

**Audio QA**

- `ambient_generic` with no sound, a sound file that is missing, or a soundscript name that is not defined
  (`scripts/game_sounds_manifest.txt` and the files it lists, plus `maps/<map>_level_sounds.txt`).
- Looped sounds that cannot loop: an mp3, or a wav without a cue or smpl loop marker (they play once). Sounds set
  *Is NOT looped* whose wav has a loop marker (they never stop).
- *Start Silent* with no name (nothing can switch it on), stereo wavs on positional sounds, `SourceEntityName`
  naming no entity.
- `env_soundscape` and `env_soundscape_triggerable` naming a soundscape that is not loaded for this map (the map's
  `scripts/soundscapes_<map>.txt` and `scripts/soundscapes_manifest.txt`), missing waves and `playsoundscape`
  names of the soundscapes used, `env_soundscape_proxy` and `trigger_soundscape` with no valid target.
- `env_soundscape` radii overlapping with different soundscapes (which one plays depends on where the player
  comes from).
- Sound files at sample rates the engine resamples badly (wav not at 11025, 22050 or 44100 Hz; mp3 not at
  44.1 kHz).
- Soundscape gaps: areas of the probe grid where most probes hear no soundscape (the previous one keeps playing).

**Footsteps**: walkable faces (facing up, world and detail brushes, displacements) whose material has no
`$surfaceprop` (default footsteps) or one of another family than its name says, for example a grass texture with a
concrete surfaceprop. Grass and dirt, or concrete, rock and plaster, count as close enough.

**Acoustic probes**: a probe grid over the walkable space (256 units by default, at most 3000 probes), 26 rays per
probe. Each probe gets an enclosure, a roof, a room volume, the dominant surface, an RT60-like reverb time (Sabine)
and the best `dsp_room` preset: generic (1), metal (2-4), tunnel (5-7), chamber (8-10), bright (11-13), concrete
(17-19), outside (20-22) or cavern (23-25), small, medium or large. Neighbouring probes of one preset family with
a clear line form areas. Each area is compared with the dsp of the soundscape the engine would pick there (the
nearest enabled one in radius with a clear line): a **strong** mismatch is an outdoor dsp in a closed room or a
room dsp in the open.

**Sounds heard through walls (occlusion)**: Source 2013 hears an `ambient_generic` by distance only. For every
positional sound, the walls between it and each probe in its radius are summed as transmission loss by material
(concrete about 30 dB, rock 35, metal 22, plaster 18, wood 12, glass 8, fences 3, plus thickness). A probe leaks
when the sound is still loud there (above -12 dB by distance) behind at least 20 dB of wall. Each leaking sound
gets a fix: **lower the radius** (to the clear-line reach, when that removes most leaks), **split by area** (Start
Silent and a trigger that plays and stops it) or **use a soundscape** (an indoor room tone only plays with a clear
line).

**Zoning**: from the areas, where to add an `env_soundscape` (with the dsp preset the area sounds like and a
radius), where the soundscape heard uses the wrong dsp, and the doorways between indoor and outdoor areas with
different soundscapes, where an `info_target` used as a position of the indoor soundscape (with a
`playsoundscape` of the outdoor one) lets the outdoor ambience come through the door.

**Ambient suggestions**: what should make a sound and has no `ambient_generic` within its radius: water surfaces,
fires (`env_fire`, `env_firesource`, fire particles, fire props), machines and buzzing lights (props by model
name). Each gets a looping sound: the sounds set per kind in the settings, else a looping wav of the mounted
content whose name fits. Quiet areas (no soundscape, no ambient sound) are listed and get an `env_soundscape` of
the quiet-area soundscape when one is set. **Add ambient sounds** adds them in one undo step, tagged with the tag
key (`hp_ambient` by default, set to `1`, plus `<tag>_kind`) and put in the visgroup *Ambient sounds*; **Remove
added ambient sounds** removes everything carrying the tag.

**Loudness**: **Measure loudness** decodes the map's sound files (ambient sounds, their soundscript waves and the
waves of the soundscapes used) from the mounted WAV and MP3 data and measures peak and RMS in dBFS. Files are
compared with the median RMS of their group (music, ambient, ui, voice, sfx): **loud** or **quiet** more than
6 dB off, **clip** (peak above -0.5 dBFS), **silent** (peak below -60 dBFS).

All of these are estimates: Source 2013 has no material-aware occlusion and no traced reverb. Use them to find
what to listen to in game.

## Live checks

Two groups in **Settings > Checks and automation**:

- **Sounds and soundscapes** (`check_audio`, live): `ambient_no_sound`, `ambient_silent_unnamed`,
  `ambient_bad_source`, `ambient_loop_mp3`, `ambient_loop_no_marker`, `ambient_noloop_marker`,
  `ambient_stereo_positional`, `soundscape_no_name`, `soundscape_missing`, `soundscape_wave_missing`,
  `soundscape_nested_missing`, `soundscape_proxy_target`, `trigger_soundscape_target`, `sound_rate`,
  `soundscape_overlap`. Missing sound files and soundscript names stay with the asset check (`missing_sound`).
- **Footstep surfaceprops** (`check_footsteps`, live; each material is read once per content load): `footstep_no_surfaceprop` (note),
  `footstep_wrong_surfaceprop` (warning).

The probe-based reports (gaps, occlusion, zoning, acoustic probes) are not live checks: run them from the Audio
tab or MCP.

## Settings

Kept in the map (one undo step), shared by the Audio tab and MCP: ambient tag key and visgroup, probe spacing and
maximum probe count, leak threshold (dB of wall), sounds per ambient kind, kinds never suggested, and the
soundscape placed in quiet areas.

## MCP

| Tool | What it does |
| --- | --- |
| `audio_report` | Every count at once (the numbers of the Audio tab). |
| `audio_qa` | Audio QA problems, with soundscape gaps (`geometry`), filter by `codes`. |
| `footstep_check` | Materials with no or the wrong surfaceprop, with their faces. |
| `acoustic_probes` | Areas with dsp presets, reverb and mismatch; `include_probes` lists every probe. |
| `sound_occlusion` | Sounds heard through walls and their fix; `apply` (and `dry_run`, `indices`) lowers the radii in one undo step. |
| `sound_zoning` | Soundscape and dsp zoning suggestions and doorways. |
| `ambient_suggest` | Ambient suggestions and quiet areas; `apply`, `dry_run`, `strip`, `kinds`, `tag_key`, `visgroup`, `quiet_soundscape`. |
| `loudness_report` | Peak and RMS of the used (or all) sound files, with flags. |
| `audio_audit_settings` | Read, change or `reset` the settings. |

The action `audio_audit` opens the Audio tab.
