## 2026-12-09: Authentic Maya Phaselock miss (`FizzleOut`) animation, `ReleaseBufferTime` cooldown-pool lifecycle, and `OnLiftFailed` audio

AI-assisted (Antigravity / Gemini 4 Neon). Lane `F4` (`lane/f4-authentic-phaselock-miss-fizzle`).

### Scope

Replaces the unverified `"[F] Phaselock: NO TARGET"` prompt banner and `0.5 s` whiff lockout stand-in from Lane `F2` (`docs/decisions/2026-12/2026-12-08-18-play-fov-and-enemy-only-phaselock.md`) with Borderlands 2's documented Phaselock miss (`FizzleOut`) behaviour across `ow-host` without modifying `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, `src/`, or `ParityMode::Reference` behaviour.

References:
- `docs/verification/ACTION_SKILL_HUD.md` (lines 27–52, 81–96): live-confirmed 2026-10-22 miss behaviour (`p1.character.cooldown` pool set to `13.0 s` on key press, drains at `1.0 /s`, snaps back to `0.0` / green ready frame `100` after `~1.01 s`; `p1.activeAbility` stays on `"none"`).
- `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` (lines 18–25, 54–58, 117–138) & `docs/verification/PHASELOCK_STOCK_DATA.md` (lines 25–90, 181–198, 255–272): `Default__LiftActionSkill.ReleaseBufferTime = 1.0 s`, first-person miss animation `Phase_Lock_Fail` (`0.533 s`, `16` frames at `30 fps`) in `Anim_Siren.Siren_1st`, and `OnLiftFailed` sound behavior.

### Installed-Package Verification (`GD_Siren_Streaming_SF.upk` & `Audio_Banks.pck`)

1. **`OnLiftFailed` (`FizzleOut`) Wwise event:**
   - Inspected `GD_Siren_Skills.Phaselock.ActionSkill_Phaselock.BehaviorProviderDefinition_0` in `GD_Siren_Streaming_SF.upk`:
     - Event `OnLiftFailed` links at delay `0` to `Behavior_PlaySound_6` (`Engine.Behavior_PlaySound`), whose `Sound` property is **`Ake_FX_Player_Siren.Ak_Play_FX_Maya_Phaselock_False_Start`** (`bReplicateSound = true`).
     - By contrast, `Ake_FX_Player_Siren.Ak_Play_FX_Player_Phaselock_Miss` is wired to `GD_Impacts.Skill_Impacts.Phaselock_Impact.FallbackEffect.ImpactEvent` (blocked-target / world impact damage effect, not `OnLiftFailed`).
   - Direct `Audio_Banks.pck` comparison (`real_install_verifies_every_play_audio_cue_decodes_cleanly`):
     - `Ak_Play_FX_Maya_Phaselock_False_Start`: bank `GD_Siren_Streaming_SF_SFX`, `1` source, `32000 Hz`, `2` channels (stereo), `1594.5 ms`, peak `0.4606`.
     - `Ak_Play_FX_Player_Phaselock_Miss`: bank `GD_Siren_Streaming_SF_SFX`, `3` sources, `44100 Hz`, `1` channel (mono), `2629.1 ms`, peak `0.9933`.
2. **First-person fizzle clip (`Phase_Lock_Fail`):**
   - `Anim_Siren.Siren_1st.AnimSequence_34` (`Phase_Lock_Fail`, `16` frames, `30.0 fps`, `0.533 s`, referenced by `GD_Siren_Skills.Misc.Anim_Phaselock_Fizzle`) decodes and binds cleanly onto `Char_Siren.Hands_Siren` alongside `Phase_Lock_Lift` (`26` frames, `30.0 fps`, `0.867 s`) inside `ArmsLayer` (`real_install_loads_phaselock_fail_clip_in_arms_layer`).

### What Changed

- **Removed `"NO TARGET"` warning banner and stand-in text (`crates/ow-host/src/play.rs`, `crates/ow-host/src/loadout.rs`):**
  - Removed the `"[F] Phaselock: NO TARGET"` fallback from `PlayWorld::step`'s `interact_prompt`.
  - Removed `"Phaselock NO TARGET"` from `PhaselockPlayState::hud_label()` (fallback non-Scaleform `overlay.rs` now reflects `"Phaselock CD (..s)"` during the `1.0 s` fizzle window and snaps to `"Phaselock READY"` at `t >= 1.0 s`).
- **First-person fizzle arm animation (`crates/ow-host/src/anim/arms.rs`, `crates/ow-host/src/viewmodel.rs`):**
  - Added `ArmsAction::PhaselockMiss`, bound in `ArmsActionMap` to `["Phase_Lock_Fail"]` on `SlotTarget::Named("WeaponAction")` with blends `0.1 / 0.1 s` and `Ending::OnAnimEnd` (matching `PhaselockCast`).
  - Extended `NativeHandsClips` (`phaselock_miss`), `NativeArmsReport` (`has_phaselock_fail`), `build_native_hands_clips` (binding `"Phase_Lock_Fail"` from `Anim_Siren.Siren_1st`), startup logging (`Phase_Lock_Lift=true, Phase_Lock_Fail=true`), and `evaluate_procedural_arms_pose` fallback.
  - Wired `ArmsAction::PhaselockMiss` emission on miss in both `PlayWorld` and `GameplayWorld`.
- **Authentic `ReleaseBufferTime` (`1.0 s`) fizzle cooldown-pool lifecycle (`crates/ow-host/src/loadout.rs`, `crates/ow-host/src/play.rs`, `crates/ow-host/src/play/world_sync.rs`):**
  - Replaced `PHASELOCK_WHIFF_LOCKOUT_SECONDS` (`0.5 s`) and `PHASELOCK_NO_TARGET_FEEDBACK_SECONDS` (`1.0 s`) with `PHASELOCK_RELEASE_BUFFER_SECONDS = 1.0` (`PhaselockCastResult::Fizzling`).
  - On miss (`NoTarget` / `FizzleOut`): spawns no orb (`orb_position: None`), keeps `lifted: false`, blocks re-casts for `1.0 s`, and reports `state_name: Some("Fizzled")`, `on_cooldown: true`, `cooldown_max: Some(13.0)`, and `cooldown_remaining` draining at `1.0 /s` from `13.0` to `12.0` (driving Scaleform `p1.character.cooldown` through frames `2..=9` while keeping `p1.activeAbility` on `"none"`).
  - At `t >= 1.0 s` (`EndSkill`), snaps `cooldown_remaining` immediately to `0.0` (`on_cooldown: false`, `cooldown_remaining: None`, Scaleform icon immediately back to ready green frame `100`).
  - Kept `PhaselockPlayState` (`PlayWorld`) and `GameplayWorld` tick-aligned on this exact lifecycle while guarding active locks and real `13.0 s` cooldowns so pressing `F` into empty air never clobbers state or snaps a real cooldown to `0.0`.
- **`OnLiftFailed` audio prioritization & single-trigger deduplication (`crates/ow-host/src/audio/cues.rs`):**
  - Ordered `PlayAudioCue::PhaselockMiss` candidates as `["Ak_Play_FX_Maya_Phaselock_False_Start", "Ak_Play_FX_Player_Phaselock_Miss"]`.
  - Updated `PlayAudioBridge::sync_snapshot` so `ArmsAction::PhaselockMiss` + `WorldAudioCue::PhaselockMiss` on the same snapshot triggers `PlayAudioCue::PhaselockMiss` strictly once (never double-firing and never firing `PhaselockCast`), while still triggering once on edge-detected `ArmsAction::PhaselockMiss` when `WorldAudioCue::PhaselockMiss` is absent.

### Verification

- **Static & crate-edge checks:**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: `OK`.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: `0 errors, 0 warnings`.
- **Automated unit tests:**
  - `cargo test -p ow-host --locked -j 8`: `414 passed; 0 failed; 44 ignored` (0 compiler warnings).
- **Real-install asset & audio verification:**
  - `cargo test -p ow-host --locked -j 8 --lib -- --ignored --nocapture --test-threads=1 viewmodel::tests::real_install_loads_phaselock_fail_clip_in_arms_layer audio::cues::tests::real_install_verifies_every_play_audio_cue_decodes_cleanly`: `2 passed; 0 failed` (`9` Maya hands `AnimSet`s / `232` clips, `Phase_Lock_Lift=true` `26` frames / `0.867 s`, `Phase_Lock_Fail=true` `16` frames / `0.533 s`; `28/28` `PlayAudioCue` variants with `Ak_Play_FX_Maya_Phaselock_False_Start` selected first for `phaselock_miss`).
- **Installed-game slice gate (`--slice-gate`):**
  - `cargo run --release -p ow-host --locked -- --slice-gate --game "C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"` (under machine lock `tools/ue_lock.ps1`): `links ok 14/14 (notyet 0, error 0)`, `step share X = 14.000/14 = 100.0%`, `host ui: 1 movie(s) (synthetic=true), 14 headless frame(s) stepped, 14 HUD sync update(s)`.

### UNVERIFIED Items

- Live-confirmed in BL2 (`ACTION_SKILL_HUD.md`, 2026-10-22; `PHASELOCK_STOCK_DATA.md`, 2026-11-12): the `~1.0 s` `ReleaseBufferTime` fizzle pool drain (`13.0 -> ~12.0 -> 0.0`), `p1.character.cooldown` receding red veil and snap back to frame `100`, and `p1.activeAbility` staying off.
- Package-verified from `GD_Siren_Streaming_SF.upk` and `Audio_Banks.pck`, **UNVERIFIED** live in the running game on this lane (no new `bl-sdk` session run):
  - `AnimTree_PlayerHands` slot node (`WeaponAction`) and blend times (`0.1 / 0.1 s`) for `Phase_Lock_Fail`.
  - Whether any additional first-person hand particle (`Part_SirenASHandFizzle` at `0.05 s`) or miss-impact trace (`MissTraceDistance = 1024 uu`, `Part_PhaseLock_Miss_Impact`) is played alongside `Ak_Play_FX_Maya_Phaselock_False_Start` (not yet spawned in `ow-host`).
  - Relative linear gain (`0.56`) for `PlayAudioCue::PhaselockMiss` and procedural fallback arms gesture when native clips are unavailable.
