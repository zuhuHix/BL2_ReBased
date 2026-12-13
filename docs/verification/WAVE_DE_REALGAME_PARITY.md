AI-assisted (Antigravity / Gemini 4 Neon).

# Wave D & Wave E Real-Game Ground Truth (`bl-sdk`, 2026-12-13)

Own-words behavioural notes, confirmed constants, and formulas observed in the running original Borderlands 2
(`Borderlands2.exe` via `bl-sdk` / `tools/real_game/realgame.ps1`, cloaked off-display with `block_saves()` active
from frame 1 and all save/config/SDK roots restored byte-identically afterward). Raw captures remain strictly under
ignored `local/realgame/wave_de_realgame_parity/`.

## 1. Front-End `Menumap` Camera & Podium (`PlayerStandIn_2`)

Observed on `menumap` both before and after loading a Maya save (`Save0008.sav`, read-only):

- **Active `ViewTarget` / `WillowPlayerCamera` (`CameraActor_2`)**:
  - Live `CameraCache.POV.Location`: `[27269.742, 3572.062, 24280.83]` (`184.4 UU` horizontal from `PlayerStandIn_2`,
    `Z = stand_in.z + 8.0`). Note that `Menumap.upk`'s static pre-Matinee `CameraActor_2` sits closer (`~114 UU`);
    live `Menumap` Matinee pulls it out to `184.4 UU`.
  - Live `CameraCache.POV.Rotation`: `Pitch = +11.25°` (`2048`), `Yaw = +112.5°` (`20480`), `Roll = 0°`.
  - Live `CameraCache.POV.FOV`: `90.0°` horizontal (`pc.CachedFOVAngle = 58.7155°` vertical at 16:9).
- **Primary Stand-In (`PlayerStandIn_2`, Siren)**:
  - `Location = [27197.645, 3741.776, 24272.836]`, `Rotation.Yaw = -84.199°` (`-15328`).
  - `SkeletalMeshComponent.Translation = [0.0, 0.0, -86.0]` (`feet_z_from_bounds = 24187.246`,
    `head_z_from_bounds = 24357.45`).
  - Active `AnimNodeSequence`: `"Idle_Inventory"` (`weight = 1.0`, `rate = 1.0`).

## 2. Aim Down Sights (ADS), `ZoomTime`, `ZoomedEndFOV`, and Sight `bScoped`

Observed in `Sanctuary_P` across 25+ loaded `WeaponTypeDefinition`s, 40 loaded `WeaponPartDefinition` sight parts,
and a live `WillowWeapon.StartZoom()` transition on an unscoped shotgun (`SG_Sight_None`):

- **Zoom duration (`WillowWeapon.GetZoomTime()`, `WeaponTypeDefinition.ZoomTime`)**: `0.20 s` across every loaded
  weapon family (`ZoomedRate = 1.0`).
- **Base `WeaponTypeDefinition.ZoomedEndFOV` per family**:
  - Shotgun: `60.0°`
  - Pistol: `50.0°`
  - Assault Rifle / SMG / Launcher: `45.0°`
  - Sniper Rifle: `30.0°–34.0°` (Hyperion `30.0°`, Jakobs `32.0°`, Maliwan `34.0°`)
  - First-person foreground FOV (`pc.GetFOVAngleForeground()`): `45.0°` (unchanged between hip and unscoped ADS).
- **Live `WeaponPartDefinition.bScoped` split (40 loaded sight parts)**:
  - `bScoped = true`: `AR_Sight_{Bandit,Dahl,Jakobs}`, `RL_Sight_{Bandit,Maliwan,Tediore,Vladof}`,
    `Pistol_Sight_{Bandit,Hyperion,Tediore,Vladof}`, `SG_Sight_{Bandit,Hyperion,Jakobs,Tediore}`,
    `SMG_Sight_{Bandit,Tedior}`, and all `Sniper_Sight_*` parts.
  - `bScoped = false`: `AR_Sight_{Torgue,Vladof}`, `RL_Sight_Torgue`, `Pistol_Sight_{Dahl,Jakobs,Maliwan,Torgue}`,
    `SG_Sight_Torgue`, `SMG_Sight_Dahl`, and `*_Sight_None`.
- **Unscoped ADS (`StartZoom()` on `SG_Sight_None`)**:
  - `ZoomState` transitions `0 -> 2`, `pc.CachedFOVAngle` narrows `77.5521° -> 67.0395°`, `ZoomedFOV` settles at
    `60.0°`, `FirstPersonMesh.HiddenGame = false`, `Arms.HiddenGame = false`.
  - Note: on unscoped iron-sight ADS, `p1.crosshairs._visible` stayed `true` under programmatic `StartZoom()`.
    Scoped full-screen reticle hiding and input-driven crosshair fade remain `UNVERIFIED` live.

## 3. Melee, Grenades, Badass Rank, Movement, HUD, and Containers

Observed on Level 8 Maya in `Sanctuary_P`:

- **Melee base damage (`D_Attributes.Weapon.WeaponMeleeDamage`)**:
  - Observed at Level 8: `53.16888`, matching `20.0 * 1.13^level` (`20.0 * 1.13^8 = 53.16888`) to 5 decimal places.
  - Melee critical hit bonus (`pc.CurrentMeleeCriticalHitBonus`): `2.0`.
- **Grenades (`Ammo_Grenade_Protean_Pool` & `WillowGrenadeMod`)**:
  - Base un-upgraded grenade pool capacity: `MaxValue = 3.0`.
  - Level 7–8 grenade mod ranges: `BlastRadius` `506–1100 UU`, `FuseTime` `1.6–3.0 s`.
- **Badass Rank (`GD_Challenges.BadassSkill`)**:
  - `Att_BadassBonusBase = 1.0`, `Att_BadassBonusDiminisher = 0.75` (`bonus_pct = tokens^0.75`, confirming `ow-host`).
- **Movement & Interact (`WillowPlayerPawn` / `WillowPlayerController`)**:
  - `GroundSpeed = 440.0 UU/s`, `CrouchedPct = 0.5`, `JumpZ = 630.0`, `BaseEyeHeight = 70.0 UU`,
    `pc.InteractDistance = 512.0 UU`, `ActiveSkillCooldownPool_Siren.MaxValue = 13.0 s`.
- **Native HUD (`UI_HUD.HUD`)**:
  - Maya `p1.character._currentframe = 6` (`"aa"`, `12` frames total), `p1.character.cooldown._currentframe = 100`,
    icon URL `UI_HUD_AAIcons/AA-Siren`, `p1.activeAbility._currentframe = 1`, `p1.shielddown._currentframe = 1`,
    inactive `p1.triggeredSkills.rush1..=rush5._currentframe = 3`, `p1.tools._currentframe = 1`,
    `p1.minimapEcho` at `(979.75, 73.75)`.
- **Sanctuary interactive objects**:
  - `162` total live `WillowInteractiveObject` actors in `Sanctuary_P` (including streaming sublevels), of which `62`
    are loot-container definitions (`31` CardboardBox, `15` StorageLocker, `14` StrongBox, `1` Golden Chest, plus
    LaundryMachines and town stations).

## 4. `ow-host` Calibrations Applied

1. `crates/ow-host/src/weapon.rs`:
   - `ADS_IN_DURATION_S` / `ADS_OUT_DURATION_S`: `0.14 / 0.12` -> `0.20 / 0.20`.
   - `AdsState::default_zoom_fov` / `scoped_zoom_fov`: calibrated to confirmed live `ZoomedEndFOV` (`32°` Sniper,
     `45°` AR/SMG/Launcher, `50°` Pistol, `60°` Shotgun).
   - `infer_weapon_optic_kind`: calibrated per-family manufacturer sight table to live `WeaponPartDefinition.bScoped`.
   - `melee_base_damage`: fixed exponent `1.13^(level - 1)` -> `1.13^level` (`53.16888` at Level 8).
2. `crates/ow-host/src/play.rs`:
   - Added `vertical_fov_deg_for_render` (`MIN_RENDER_FOV_DEG = 10.0`) and `view_projection_fov_render` so ADS zoom
     FOVs below `60°` (Sniper `32°`, AR/SMG `45°`, Pistol `50°`) actually zoom the 3D camera instead of saturating at
     `MIN_FOV_DEG = 60.0`.
   - Added `maya_standin_feet_pos` (`-86.0 UU`) for `Menumap` `PlayerStandIn_2` matching live
     `SkeletalMeshComponent.Translation.Z = -86.0`.
3. `crates/ow-host/src/pause_movie.rs`:
   - Calibrated `MenuStageLayout::camera_for_front_end` pre-Matinee `CameraActor_2` framing to live `Menumap`
     (`184.4 UU` horizontal, `stand_in.z + 8.0`, preserved `+11.25°` pitch, `90.0°` horizontal FOV).
