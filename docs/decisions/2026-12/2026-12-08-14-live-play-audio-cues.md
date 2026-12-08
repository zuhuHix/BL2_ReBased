## 2026-12-08: Verified BL2 Wwise event catalog and live-play audio cue router

AI-assisted (Antigravity / Gemini 4 Neon). Lane `A2` (`lane/a2-live-play-audio`).

### Scope and strict file boundary

Builds the live-play gameplay audio cue router on top of Lane `A1`'s `ow_assets::wwise::WwiseAudioStore` and
`ow_host::audio::AudioEngine` (`docs/decisions/2026-12/2026-12-08-12-audio-crates-and-wwise-engine.md`) while keeping
strictly inside the audio module boundary (`crates/ow-host/src/audio.rs`, `crates/ow-host/src/audio/cues.rs`,
`crates/ow-host/src/audio/cues/tests.rs`, and this decision file) so parallel interactive-world work merges with zero
conflicts. No third-party crate, dependency, or sensitive core file was changed.

### What changed

- **`crates/ow-host/src/audio.rs`**:
  - Exported `pub mod cues;`.
  - Added two small helpers on `AudioEngine`: `prewarm_event_max(event_name, max_clips)` (used to warm a bounded
    slice of large Wwise switch containers such as footsteps without exhausting startup time or the 256-clip cache)
    and `has_event(event_name)`.
- **`crates/ow-host/src/audio/cues.rs`**:
  - Defined `PlayAudioCue` (27 variants covering weapon fire for all 6 `WeaponFamily` archetypes, reload, equip,
    Maya Phaselock cast and end/collapse, footsteps, jump, landing, door open/close, chest open, cash/ammo/health/
    weapon pickups, vendor open/buy/sell/denied/close, UI click, and Sanctuary ambience).
  - Provided `cue_candidates(PlayAudioCue)` containing 86 real Borderlands 2 `AkEvent` names (primary + fallbacks
    per cue) discovered from installed `.upk` packages (`Startup.upk`, `WillowGame.upk`, `Sanctuary_P.upk`,
    `Sanctuary_Dynamic.upk`, `Sanctuary_Audio.upk`, and `GD_Siren_Streaming_SF.upk`) and verified against
    `WwiseAudioStore` and `decode_wem_to_pcm`.
  - Provided `cue_default_gain(PlayAudioCue)` with relative linear mix levels (all **UNVERIFIED** host stand-ins:
    gunshots `0.50`–`0.62`, Phaselock `0.56`–`0.60`, doors `0.48`, chests `0.50`, pickups/vendor/UI `0.40`–`0.46`,
    footsteps `0.22`, jump `0.28`, land `0.34`, Sanctuary ambience `0.18`).
  - Implemented `PlayAudioBridge` (`new`, `new_headless`, `trigger`, `trigger_with_gain`, `sync_snapshot`,
    `stop_ambience`, `stats`, `resolved_event_name`, `last_frame_cues`, `engine`, `engine_mut`):
    - Prewarms 16 core frequent gameplay cues at startup (all 5 variations of starter weapon shots so the very
      first gunshot hits cache in microseconds, plus bounded slices of footsteps/jump/land/doors/pickups/UI) and
      starts the Sanctuary soft-wind ambient loop (`Ak_Play_map_Sanctuary_Wind_Soft_01_lp`) whenever `map_name`
      contains `"sanctuary"` (case-insensitive).
    - Caches the winning event name per `PlayAudioCue` so repeat triggers skip candidate scanning.
    - Routes `Snapshot` updates in `sync_snapshot(snap, dt)`: weapon shots on `snap.shot.this_frame` by active
      `WeaponFamily`, edge-detected `ArmsAction::Reload` / `Equip` / `PhaselockCast` (suppressing duplicate fires
      on held states while still supporting consecutive slot switches), `DoorAudioCue::Open` / `Close`, Phaselock
      collapse when `snap.phaselock_orb` disappears, and synthesized grounded footstep cadence (`0.42 s` stride at
      `>= 90 uu/s` while `!view.fly` and `|vz| < 40 uu/s`) plus jump/landing detection with teleport guarding.
- **`crates/ow-host/src/audio/cues/tests.rs`**:
  - Added 5 synthetic unit tests covering headless graceful degradation with `cooked_dir = None`, candidate/gain
    invariants and `WeaponFamily` mapping, `sync_snapshot` edge detection across shots/arms/doors/Phaselock,
    footstep stride + jump/land + fly/teleport suppression, and synthetic `.pck` playback + Sanctuary ambience loop
    producing non-zero mixed stereo PCM.
  - Added `#[ignore]` real-install test `real_install_verifies_every_play_audio_cue_decodes_cleanly` proving all
    27 `PlayAudioCue` variants (and all 86 primary + fallback candidates) against the local Borderlands 2 install.

### Verification

- **Crate-edge and static rule checks (`python tests/crate_edges_test.py`)**: `21/21 OK` (N2/N3/N6/N7/R3 and
  dependency closure clean).
- **Synthetic unit tests (`cargo test -p ow-host audio --locked -j 8`, debug info off)**: `12 passed / 0 failed / 2 ignored`
  (7 existing `audio` tests + 5 new `audio::cues` tests, 0 compiler warnings).
- **Real BL2 install proof (`cargo test -p ow-host audio::cues --locked -j 8 -- --ignored --nocapture`)**:
  - `PlayAudioBridge::new_headless("Sanctuary_P")` indexed base `.pck` archives, prewarmed 38 clips across 17
    cues, and started Sanctuary ambience in **781 ms** (`< 1,500 ms` target).
  - First prewarmed gunshot (`Ak_Play_Wep_Pistol_Maliwan_Shot`) triggered in **18 us** (`< 1,000 us` target).
  - **27/27 `PlayAudioCue` variants (100%)** resolved to real BL2 Wwise events and decoded cleanly to finite,
    non-silent PCM via `ww2ogg` (aoTuV 6.03) + `lewton` (86/86 primary + fallback candidates resolved); 100 ms
    mixed stereo buffer peaked at `1.0000` with all finite samples in `[-1.0, 1.0]`.
  - Verified winning events: `Ak_Play_Wep_Pistol_Maliwan_Shot` (0.900 s), `Ak_Play_Wep_SMG_Dahl_Shot_Short`
    (0.553 s), `Ak_Play_Wep_Rifle_Dahl_Shot` (1.471 s), `Ak_Play_Wep_Shotgun_Tediore_Shot` (1.281 s),
    `Ak_Play_wep_Sniper_Jakobs_shot` (2.326 s), `Ak_Play_Wep_Rocket_Launcher_Torgue_Shot` (1.475 s),
    `Ak_Play_Wep_Pistol_Maliwan_Clip_Out` (0.197 s), `Ak_Play_Obj_Pickup_Equip_Pistol` (0.395 s),
    `Ak_Play_FX_Player_Phaselock_Activate` (4.132 s), `Ak_Play_FX_Player_Phaselock_Collapse` (2.325 s),
    `Ak_Play_Fs_Walk` (147 srcs, 0.505 s), `Ak_Play_Fs_Jump` (40 srcs, 0.605 s), `Ak_Play_Fs_Land` (43 srcs,
    0.381 s), `Ak_Play_Door_Wood_Open` (1.003 s), `Ak_Play_Door_Wood_Close` (1.390 s), `Ak_Play_Chest_Open_01`
    (4.007 s), `Ak_Play_Obj_Pickup_Cash` (0.338 s), `Ak_Play_Obj_Pickup_Ammo` (0.384 s),
    `Ak_Play_Obj_Pickup_Health` (0.955 s), `Ak_Play_Obj_Pickup_Pistol` (0.384 s), `Ak_Play_UI_Vending_Open`
    (0.721 s), `Ak_Play_UI_Vending_Buy` (0.343 s), `Ak_Play_UI_Vending_Sell` (0.573 s),
    `Ak_Play_UI_Vending_No_Money` (0.297 s), `Ak_Play_UI_Generic_InGame_Close` (0.483 s),
    `Ak_Play_UI_Generic_InGame_Select` (0.072 s), and `Ak_Play_map_Sanctuary_Wind_Soft_01_lp` (14.165 s).

### UNVERIFIED items

- Relative linear mix gains (`cue_default_gain`), footstep stride interval (`0.42 s`), horizontal/vertical motion
  thresholds (`90 uu/s`, `40 uu/s`, `140 uu/s`, `120 uu/s`), and teleport guard (`3000 uu/s`) are clean-room host
  stand-ins and remain **UNVERIFIED** in the running game.
- Per-manufacturer weapon firing events, surface-material footstep switch values (`Ak_Play_Fs_Walk` has 147
  container sources), Wwise bus/RTPC/attenuation/ducking rules, and perceptual listening checks against real-game
  audio remain **UNVERIFIED** (no live `bl-sdk` audio capture was taken on this lane).
