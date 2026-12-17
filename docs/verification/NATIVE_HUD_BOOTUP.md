# Native HUD bootup sequence and root digistruct burst clip (2026-12-17)

AI-assisted (Antigravity / Gemini 4 Neon). Read from the installed `Borderlands2.exe` with Ghidra (`tools/ghidra/`,
read-only) and from the installed `UI_HUD/HUD.swf` SWF asset via local structural inspection, written in our own words;
no decompiler output, pseudo-code, or listing structure is reproduced here. **Every native runtime rule is UNVERIFIED in
the running game** unless a line says how it was confirmed. Raw analysis artifacts stay under the ignored local analysis
directories.

Scope: how `WillowHUDGFxMovie::UpdateBootup` drives the `p1.init` bootup timeline in `UI_HUD/HUD.swf`, the six authored
module bootup labels inside `p1.init`, and why the unnamed `_root` Frame 3 (`16_9`) sibling clip produces frozen
dark-navy white-bordered rectangles over the center crosshair if its Scaleform `Tween` does not complete.

## Summary

| Native / SWF mechanism | Source | Confidence | Status |
|---|---|---|---|
| `WillowHUDGFxMovie::UpdateBootup` | Ghidra read-only analysis of `Borderlands2.exe` | high | UNVERIFIED |
| `WillowHUDGFxMovie::UpdateMainFrame` | Ghidra read-only analysis of `Borderlands2.exe` | medium | UNVERIFIED |
| `UI_HUD/HUD.swf` `p1.init` 6 module labels & frame spans | Installed `UI_HUD/HUD.swf` inspection | high (asset) | UNVERIFIED in live game |
| `UI_HUD/HUD.swf` `_root` Frame 3 (`16_9`) unnamed particle burst clip (`Sprite 935` -> `Sprite 934` -> 15x `Sprite 933` -> `Shape 930`) | Installed `UI_HUD/HUD.swf` inspection + host capture | high (asset + host visual repro) | UNVERIFIED in live game |

## 1. `WillowHUDGFxMovie::UpdateBootup` (own-words behavior)

On each HUD update tick, `WillowHUDGFxMovie::UpdateBootup` checks whether a pending bootup label is queued and whether
the current world time has advanced more than `0.2` seconds past the last bootup trigger timestamp:

1. If no pending bootup label is queued, or the `0.2` second cooldown has not elapsed yet, the function returns without
   touching the movie.
2. Otherwise it resolves the `p1.init` MovieClip on the HUD movie.
3. It checks whether the requested label is already present in the movie's `PlayedInitFrames` list (case-insensitive
   deduplication so a module bootup animation does not replay after it has already played for this HUD instance).
4. If the label has not been played yet, it records the label in `PlayedInitFrames`, updates the last bootup timestamp
   to the current world time, and invokes `gotoAndPlay(label)` on `p1.init`.
5. Finally, it clears the pending bootup label field.

## 2. `UI_HUD/HUD.swf` `p1.init` timeline (asset inspection)

Inside `UI_HUD/HUD.swf` (30 fps), `p1.init` (`Sprite 926`, 918 frames total) contains six labeled bootup module segments,
each beginning with an authored Scaleform init sequence and ending on a `stop()` frame:

| Label | Frame span (1-based) | Authored duration at 30 fps | Purpose (host mapping, UNVERIFIED) |
|---|---|---|---|
| `"health"` | `2..368` | ~12.27 s | Opening ECHO HUD initialization (`BOOT SEQUENCE INITIATED`, health / XP / minimap online) |
| `"weapon"` | `370..476` | ~3.55 s | Weapon & ammo module online when first looting a weapon (`Ep1_WeaponLocker`) |
| `"grenade"` | `483..596` | ~3.77 s | Grenade counter module online |
| `"skills"` | `599..700` | ~3.37 s | Action skill / skill tree module online |
| `"shield"` | `703..802` | ~3.30 s | Shield bar module online |
| `"objective"` | `806..918` | ~3.73 s | Mission objective tracker module online |

## 3. Root Frame 3 (`16_9`) unnamed digistruct burst clip

When `_root` transitions to Frame 3 (`"16_9"`), `UI_HUD/HUD.swf` places two MovieClips on `_root`:
- `p1` (the main single-player HUD container).
- An unnamed sibling clip (`Sprite 935`, placed at `depth = 664`, runtime instance name `instanceN`).

On its Frame 2, `Sprite 935` places `Sprite 934`, which contains 15 instances of `Sprite 933` (`particle1`..`particle6`).
Each particle sprite contains an `inner` -> `bob` -> `Shape 930` vector rectangle (solid dark navy `#081343` fill with a
crisp 1 px `#FFFFFF` outline). On frame entry, the particle script scatters `inner` randomly around the center crosshair
region (`x` in ~`550..655`, `y` in ~`350..450`), randomizes `_xscale`/`_yscale` (`50%..200%`) and `_alpha` (`0..100`),
and calls Scaleform's `gfx.motion.Tween` (`inner.tweenTo(0.3, { _z: 16000, _alpha: 0 })`). `Sprite 935` then stops on
Frame 16 without removing `Sprite 934`.

Because `ow-host`'s embedded Ruffle runtime does not implement Scaleform's proprietary `gfx.motion.Tween` `_z` perspective
tween and advances `HUD_PREWARM_FRAMES` synchronously faster than 300 ms wall clock, those 15 dark-navy white-bordered
rectangles never fade out and remain frozen around the center crosshair throughout gameplay.

Host fix (`crates/ow-host/src/hud_movie.rs`): immediately after `_root.gotoAndStop("16_9")` during `Bl2HudDriver::try_boot`,
enumerate `_root` keys and stop on Frame 1 + hide (`_visible = false`) any unnamed `_root` sibling (`instance*` other
than `p1`) before the prewarm frames run. This leaves `p1` and `p1.init` intact while preventing the stuck digistruct
burst boxes from ever spawning.
