## 2026-12-08: Accurate Wwise bank-v62 SwitchCntr filtering and per-weapon audio attribution

AI-assisted (Antigravity / Gemini 4 Neon). Lane `F3` (`lane/f3-accurate-wwise-audio-attribution`).

### Scope and file boundary

Fixes Wwise sound attribution bugs discovered after lanes `A1`–`A3` (`2026-12-08-12-audio-crates-and-wwise-engine.md`,
`2026-12-08-14-live-play-audio-cues.md`) strictly inside the audio module boundary:
- `crates/ow-assets/src/wwise.rs` and `crates/ow-assets/src/wwise/tests.rs`
- `crates/ow-host/src/audio.rs` and `crates/ow-host/src/audio/tests.rs`
- `crates/ow-host/src/audio/cues.rs` and `crates/ow-host/src/audio/cues/tests.rs`
- this decision file

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, `src/`, or any gameplay/rendering module outside audio.

### Root causes fixed

1. **Unfiltered `SwitchCntr` (`0x06`) flattening in `ow-assets::wwise`**:
   - Previously `extract_container_children` ignored Wwise bank-v62 `SwitchCntr` switch tables and flattened every
     switch branch into one list.
   - As a result, `Play_Fs_Walk` returned **147** mixed sources across 14 surfaces (water, snow, ice, mud, dirt,
     grass, sand, wood, glass, metal, rock, carapace, concrete) in both `FirstPerson` and `ThirdPerson`, while
     weapon shots, Phaselock, and pickups mixed `ThirdPerson` with `FirstPerson` branches.
   - Some events (e.g. `Play_UI_Vending_Open`, `Play_UI_Generic_InGame_Close`, `Play_FX_Player_Phaselock_Collapse`)
     carry non-Play HIRC actions (`0x1204`, `0x0103`) alongside `HIRC_ACTION_PLAY` (`0x0403`), and movement events
     (`Play_Fs_Walk`, `Play_Fs_Run`, `Play_Fs_Jump`, `Play_Fs_Land`) carry two simultaneous `HIRC_ACTION_PLAY` actions
     (Action 0 = surface footstep, Action 1 = first-person armor/cloth foley matching `Play_Foley_Armor*`).
2. **Hardcoded generic weapon events in `ow-host::audio::cues`**:
   - Previously `WeaponFirePistol` always played `Ak_Play_Wep_Pistol_Maliwan_Shot` (ignoring Maya's rolled
     Starter `[1]` Vladof E-Tech `"Resolute Dart"` pistol), `WeaponReload` always played
     `Ak_Play_Wep_Pistol_Maliwan_Clip_Out` across every weapon family, and `WeaponEquip` always played
     `Ak_Play_Obj_Pickup_Equip_Pistol` across every weapon family.

### What changed

#### 1. Wwise bank-v62 `SwitchCntr` (`0x06`) parser and switch-aware HIRC resolution (`crates/ow-assets/src/wwise.rs`)

- Implemented strict forward parser `parse_switch_container_v62(body: &[u8]) -> Option<HircSwitchContainer>` with
  checked bounds and exact end-of-body verification (`pos == body.len()`).
- **Verified bank-v62 `SwitchCntr` binary layout** (empirically confirmed on **995/995** `SwitchCntr` objects across
  all 100 base-game BL2 sound banks in `Audio_Banks.pck` and `English(US)/Audio_Banks.pck`, 0 parse failures, 0
  trailing bytes):
  - `ulID: u32`
  - `NodeBaseParams`:
    - `NodeInitialFxParams`: `bIsOverrideParentFX: u8`, `uNumFx: u8`, if `uNumFx > 0`: `bitsFXBypass: u8` + `uNumFx * 7` bytes
    - `OverrideBusId: u32`, `DirectParentID: u32`, priority flags (`2` bytes)
    - `NodeInitialParams`: `cProps: u8` + `cProps * 5`, `cRanged: u8` + `cRanged * 9`
    - `PositioningParams`: `bOverride: u8`; if non-zero: `bIs3D: u8`; if `0`: `bPanner: u8`; else `e3DPosType: u32`,
      `uAttenuationID: u32`, `bIsSpatialized: u8`, and if `e3DPosType == 3` (GameDefined): `bIsDynamic: u8`, else
      (UserDefined): 10-byte path header + `nVerts * 16` + `nPlayList * 20`
    - `AdvSettingsParams`: `9` bytes
    - `StateChunk`: `ulNumStates: u32` (`0` across all 995 base-game `SwitchCntr` objects; non-zero bails out cleanly
      to `None` rather than inventing an unobserved layout)
    - `InitialRTPC`: `uNumRTPC: u16`, per RTPC `13` bytes + `uSize: u16` + `uSize * 12`
  - `SwitchCntr` fields:
    - `eGroupType: u32` (`0` = Switch, `1` = State; 4-byte `u32` in v62, verified on both `0` and `1` entries)
    - `ulGroupID: u32`, `ulDefaultSwitch: u32`, `bIsContinuousValidation: u8`
    - `Children`: `ulNumChilds: u32` + `[u32; ulNumChilds]`
    - `SwitchList`: `ulNumSwitchGroups: u32` + per group: `ulSwitchID: u32`, `ulNumItems: u32`, `[u32; ulNumItems]`
    - `SwitchParams`: `ulNumSwitchParams: u32` + `ulNumSwitchParams * 18`
- **Verified BL2 Wwise switch & switch-group table** (cracked against `WillowGame.upk`, `Startup.upk`,
  `Sanctuary_P.upk` NameTables and `Audio_Banks.pck` HIRC bodies):

| Role | Name | FNV-1 32-bit ID | Notes |
|---|---|---|---|
| Switch group | `FirstOrThirdPerson` | `0x336a_82e2` | Perspective switch on weapons, footsteps, jump, land, Phaselock, pickups (422 containers in `Audio_Banks.pck`) |
| Switch | `FirstPerson` | `0x47c7_8432` | First-person player branch |
| Switch | `ThirdPerson` | `0xa4b0_480f` | `ulDefaultSwitch` on player cues |
| Switch group | `Ground_Textures` | `0x2114_eb9f` | Nested surface switch under `Play_Fs_Walk` (`849476988`), `Play_Fs_Run`, `Play_Fs_Jump`, `Play_Fs_Land` (23 branches) |
| Surface (non-empty) | `PM_Concrete` | `0x5ca8_4ed2` | Sanctuary pavement (`PhysMat_Concrete` in `Sanctuary_P.upk`); 12 walk steps, 3 jump, 3 land |
| Surface (non-empty) | `PM_Metal_Solid` | `0x77e1_9110` | Solid metal |
| Surface (non-empty) | `PM_Rock` | `0x3ae7_4c64` | Rock |
| Surface (non-empty) | `PM_Carapace` | `0x78bb_4a2d` | Shares node with `PM_Rock` |
| Surface (non-empty) | `PM_Gravel` | `0x3bca_d936` | Gravel |
| Surface (non-empty) | `PM_Dirt` | `0x69b2_bc78` | Dirt |
| Surface (non-empty) | `PM_Grass` | `0x2d65_85a7` | Grass |
| Surface (non-empty) | `PM_Mud` | `0x7465_1f7b` | Mud |
| Surface (non-empty) | `PM_Wood` | `0xfdc3_7ae0` | Wood |
| Surface (non-empty) | `PM_Glass` | `0x0d58_57f1` | Shares node with `PM_Wood` |
| Surface (non-empty) | `PM_Water` | `0x845e_88c8` | Water |
| Surface (non-empty) | `PM_Snow` | `0xb20c_f04e` | Snow |
| Surface (non-empty) | `PM_Ice` | `0x9a6e_5528` | Ice |
| Surface (non-empty) | `PM_Sand` | `0xd31e_6d29` | Sand |
| Surface (empty) | `PM_Armor`, `PM_Moss`, `PM_Flesh`, `PM_Lava`, `PM_Plastic`, `PM_Shield` | `0x49a5_add4`, `0xa771_1e29`, `0xaaba_ff37`, `0xfe91_85b1`, `0x29bc_8de9`, `0xeace_1d48` | Empty branches (`0` child nodes); 3 additional empty hashes (`0x587f_866b`, `0x808a_54ae`, `0x254b_5fac`) remain uncracked |

- Added `resolve_event_sources_with_switches`, `resolve_event_action_layers_with_switches`, and
  `resolve_event_trace_with_switches` on `WwiseAudioStore`:
  - Strictly follow ONLY `HIRC_ACTION_PLAY` (`0x0403`) actions.
  - On parsed `SwitchCntr`s, select the first switch ID in `preferred_switches` (priority order) with non-empty
    children, else fall back to `ulDefaultSwitch` if non-empty, else fall back to all `children`.
  - Default `resolve_event_sources` uses `&[SWITCH_FIRST_PERSON]` (preserving synthetic unparsed-container fallback).

#### 2. Switch-aware layered playback (`crates/ow-host/src/audio.rs`)

- Keyed `AudioEngine`'s event cache by `(event_name, switches)` storing per-`HIRC_ACTION_PLAY` source layers.
- Added `play_event_with_switches`, `play_event_panned_with_switches`, `play_looping_event_with_switches`,
  `prewarm_event_max_with_switches`, and `has_event_with_switches`.
- Multi-action events (such as `Play_Fs_Walk`, `Play_Fs_Jump`, `Play_Fs_Land`) trigger one variation per Play layer
  simultaneously with equal-power scaling (`gain / sqrt(layers)`), deduplicating identical `.wem` sources within a
  single trigger so dual-action dialog events never double-play.

#### 3. Accurate per-weapon and per-action routing (`crates/ow-host/src/audio/cues.rs`)

- Added `PlayAudioCue::PhaselockMiss` (`Ak_Play_FX_Player_Phaselock_Miss`, fallback
  `Ak_Play_FX_Maya_Phaselock_False_Start`), bringing `PlayAudioCue::ALL` to 28 variants.
- Added `cue_switches(cue)`:
  - `Footstep`, `Jump`, `Land` pass `&[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE]`, dropping `Play_Fs_Walk` from
    **147** mixed sources to **24** (`12` concrete footsteps + `12` first-person armor foley), `Play_Fs_Jump` from
    **40** to **8** (`3` + `5`), and `Play_Fs_Land` from **43** to **8** (`3` + `5`).
  - All other cues pass `&[SWITCH_FIRST_PERSON]`.
- Added `WeaponManufacturerAudio`, `WeaponAudioProfile`, `is_etech_weapon`, `weapon_fire_candidates`,
  `weapon_reload_candidates`, and `weapon_equip_candidates` covering all 6 `WeaponFamily` archetypes and all 8 BL2
  manufacturers plus E-Tech (`Alien`) variants (106 distinct verified weapon events in `Startup_SFX`).
- Updated `PlayAudioBridge::sync_snapshot` to route Fire, Reload, and Equip from `Snapshot.loadout_hud`, so Maya's
  4 rolled starter slots resolve accurately:
  - `[1]` `"Resolute Dart"` (Vladof E-Tech Pistol): `Ak_Play_Wep_Pistol_Alien_Shot`, `Ak_Play_Wep_Pistol_Vladof_Clip_In`, `Ak_Play_Obj_Pickup_Equip_Pistol`
  - `[2]` `"Smooth SMG"` (Dahl SMG): `Ak_Play_Wep_SMG_Dahl_Shot_Short`, `Ak_Play_Wep_SMG_Dahl_Reload_Insert`, `Ak_Play_Obj_Pickup_Equip_SMG`
  - `[3]` `"Filled Scarab"` (Jakobs Assault Rifle): `Ak_Play_Wep_Rifle_Jakobs_Shot`, `Ak_Play_Wep_Rifle_Jakobs_Reload_Clip_In`, `Ak_Play_Obj_Pickup_Equip_Rifle`
  - `[4]` `"Top-notch Octo"` (Tediore Shotgun): `Ak_Play_Wep_Shotgun_Tediore_Shot`, `Ak_Play_Wep_Shotgun_Tediore_Reload_Throw`, `Ak_Play_Obj_Pickup_Equip_Shotgun`

### Verification

- **Static rules & clean-room checks**:
  - `python tests/crate_edges_test.py`: **21/21 OK**.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: **0 errors, 0 warnings**.
  - `python tools/decisions_index.py --check --baseline origin/main`: **OK**.
- **Synthetic unit tests (`cargo test -p ow-assets -p ow-host --locked -j 8`)**:
  - `ow-assets::wwise`: **5 passed / 0 failed** (including v62 `SwitchCntr` parsing, `FirstPerson`/`ThirdPerson`,
    nested `Ground_Textures` surface switching, `ulDefaultSwitch` fallback, and Play-only `0x0403` filtering).
  - `ow-host::audio` + `ow-host::audio::cues`: **17 passed / 0 failed** (including switch-filtered layered mixing,
    E-Tech whole-word detection, per-weapon `(family, manufacturer, is_etech)` routing, and `PhaselockMiss`).
- **Real BL2 install audit (`-- --ignored --nocapture`)**:
  - `ow-assets::wwise`: **995/995** `SwitchCntr` objects parsed across all 100 base-game banks in `152 ms`;
    `Ak_Play_Fs_Walk` reduced from `147` to `24` (`[12, 12]` layers: `FirstPerson+PM_Concrete`).
  - `ow-host::audio::cues`: `PlayAudioBridge::new_headless("Sanctuary_P")` initialized in `854 ms` (`40` clips
    prewarmed, first prewarmed gunshot latency `32 us`), **28/28** `PlayAudioCue` variants (`86` cue candidates +
    `106` distinct per-weapon Fire/Reload/Equip events) and all **4/4** rolled starter weapons resolved to
    `FirstPerson` (never `ThirdPerson`) and decoded cleanly to finite, non-silent PCM.

### UNVERIFIED items

- Live in-game perceptual / `bl-sdk` audio capture comparison was not run on this lane.
- Sanctuary movement cues default to `PM_Concrete`; dynamic per-triangle `PhysicalMaterial` surface switching is not
  yet wired (**UNVERIFIED**).
- E-Tech detection from `LoadoutHudView` (`title`/`weapon_type`/`rarity_name`) is a clean-room host heuristic until
  weapon barrel audio properties are read directly from `.upk` weapon definitions (**UNVERIFIED**).
- Per-cue linear gains, Wwise bus/RTPC/attenuation curves, and random-container variation selection rules remain
  host stand-ins (**UNVERIFIED**).
- Three empty `Ground_Textures` switch hashes (`0x587f_866b`, `0x808a_54ae`, `0x254b_5fac`) and the non-zero
  `StateChunk` layout (0 occurrences in base-game BL2 `SwitchCntr` objects) remain **UNVERIFIED**.
