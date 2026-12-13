AI-assisted (Antigravity / Gemini 4 Neon).

# Wave D & Wave E Real-Game Ground Truth (`bl-sdk`, 2026-12-13)

Own-words behavioural notes, confirmed constants, and formulas observed in the running original Borderlands 2
(`Borderlands2.exe` via `bl-sdk` / `tools/real_game/realgame.ps1`, cloaked off-display with `block_saves()` active
from frame 1 and all save/config/SDK roots restored byte-identically afterward) plus UnrealScript inspection via
`research/script_disasm.py`. Raw captures remain strictly under ignored `local/realgame/`.

## 1. Front-End `Menumap` Camera, Stand-In, and `FrontendGFxMovie` (`TitleMenusClik`)

Observed on `menumap` both before and after loading a Maya save (`Save0008.sav`, read-only) and advancing past
`WillowGFxMoviePressStart` (`ContinueToMenu()`) into the live Main Menu (`FrontendGFxMovie`):

- **Active `ViewTarget` / `WillowPlayerCamera` (`CameraActor_2`)**:
  - Live `CameraCache.POV.Location`: `[27269.742, 3572.062, 24280.83]` (`184.4 UU` horizontal from `PlayerStandIn_2`,
    `Z = stand_in.z + 8.0`). `Menumap.upk`'s static pre-Matinee `CameraActor_2` sits closer (`~114 UU`); live
    `Menumap` Matinee places it at `184.4 UU`.
  - Live `CameraCache.POV.Rotation`: `Pitch = +11.25°` (`2048`), `Yaw = +112.5°` (`20480`), `Roll = 0°`.
  - Live `CameraCache.POV.FOV`: `90.0°` horizontal (`pc.CachedFOVAngle = 58.7155°` vertical at 16:9).
- **Primary Stand-In (`PlayerStandIn_2`, Siren)**:
  - `Location = [27197.645, 3741.776, 24272.836]`, `Rotation.Yaw = -84.199°` (`-15328`), `bIsPrimary = true`.
  - `SkeletalMeshComponent.Translation = [0.0, 0.0, -86.0]` (`feet_z_from_bounds = 24187.246`,
    `head_z_from_bounds = 24357.45`).
  - Active `AnimNodeSequence`: `"Idle_Inventory"` (`weight = 1.0`, `rate = 1.0`).
- **Live `FrontendGFxMovie` (`UI_FrontEnd_TitleMenusClik.TitleMenusClik`)**:
  - `_root._currentframe = 7` (`"16x9"`), `menu._currentframe = 2`, `menu._x = 361.6`, `menu._y = 179.2`.
  - **`menu.lobbyMenuDeco._visible = false`**: on the live `Menumap` Main Menu, `lobbyMenuDeco` (including the splash
    Vault logo) is hidden so the 3D Pandora cliffside and center-stage Vault Hunter are completely unobstructed.
  - `menu.inner.menuHeader`: `(-264.6, -112.55)`, `_yrotation = 4.0°`, `menuHeaderText.htmlText = "MAIN MENU"`.
  - `menu.inner.list`: `(-265.1, -104.1)`, `_yrotation = 15.0°`.
  - `menu.inner.tooltips`: `(-264.95, 447.2)`, right-aligned `$WillowBody` `SIZE="15"` `COLOR="#A4E8F3"`, line 1
    `"[Enter] Select    [Escape] Back"`, line 2 `"[C] Select Character    [N] Network Mode"`.

## 2. Aim Down Sights (ADS), `ZoomTime`, Per-Sight `ZoomedEndFOV`, Crosshair & Scope Rules

Observed in `Sanctuary_P` across 25+ loaded `WeaponTypeDefinition`s, all 40 loaded `WeaponPartDefinition` sight parts,
live 16 ms `StartZoom()` time-series traces, and `WillowGame.upk` UnrealScript (`WillowWeapon.DisplayScope`,
`WillowWeapon.SetZoomState`, `WeaponScopeGFxMovie.InitializeFromWeapon`):

- **Zoom duration (`WillowWeapon.GetZoomTime()`, `WeaponTypeDefinition.ZoomTime`)**: `0.20 s` across all loaded
  weapon families (`ZoomedRate = 1.0`).
- **World-FOV raise curve (`ZoomedFOVLerpPct = 0.35`)**:
  - Confirmed in 16 ms live trace (`SG_Sight_None`): `ZoomedFOV` holds at hip FOV (`70.0°`) for the first `65%` of the
    `0.20 s` raise (`0.00..=0.13 s`), then narrows smoothly over the final `35%` (`0.13..=0.20 s`) to `ZoomedEndFOV`.
- **Base `WeaponTypeDefinition.ZoomedEndFOV` per family**:
  - Shotgun: `60.0°`, Pistol: `50.0°`, Assault Rifle / SMG / Launcher: `45.0°`, Sniper Rifle: `30.0°–34.0°`
    (Hyperion `30.0°`, Jakobs `32.0°`, Maliwan `34.0°`).
  - First-person foreground FOV (`pc.GetFOVAngleForeground()`): `45.0°` on Shotgun, `60.0°` on Pistol.
- **Exact per-sight `ZoomedEndFOV` formula (`AttributeSlotUpgrades.WeaponZoomFOV`)**:
  - Formula: `ZoomedEndFOV = WeaponType.ZoomedEndFOV / (1.0 + 0.13 * GradeIncrease)`.
  - Confirmed live to 4 decimal places:
    - `Pistol_Sight_None` (`grade = 0`): `50.0000°`
    - `Pistol_Sight_Dahl` (`grade = 7`): `50.0 / 1.91 = 26.1780°`
    - `Pistol_Sight_Hyperion` (`grade = 18`): `50.0 / 3.34 = 14.9701°`
    - `SG_Sight_Hyperion` (`grade = 18`): `60.0 / 3.34 = 17.9641°`
  - Confirmed `GradeIncrease` across all 40 loaded sight parts:
    - `None` (AR/Pistol/SG/SMG): `0`; `Bandit`: `3`; `Torgue`: `4`; `Tediore`/`Tedior`/`Buffalo`/`Longbow`: `6`;
      `Dahl`: `7`; `Vladof`: `8`; `Maliwan`: `11` (`12` on Launcher); `Jakobs`: `14`; `Hyperion`: `18`
      (`25` on `FremingtonsEdge`).
- **Complete 40/40 loaded `WeaponPartDefinition.bScoped` split**:
  - `bScoped = true`: `AR_Sight_{Bandit,Dahl,Jakobs}`, `RL_Sight_{Bandit,Maliwan,Tediore,Vladof}`,
    `Pistol_Sight_{Bandit,Hyperion,Tediore,Vladof}`, `SG_Sight_{Bandit,Hyperion,Jakobs,Tediore}`,
    `SMG_Sight_{Bandit,Tedior}`, and `Sniper_Sight_{Dahl,Hyperion,Jakobs,Maliwan,Vladof,Hyperion_FremingtonsEdge}`.
  - `bScoped = false`: `AR_Sight_{Torgue,Vladof}`, `RL_Sight_Torgue`, `Pistol_Sight_{Dahl,Jakobs,Maliwan,Torgue}`,
    `SG_Sight_Torgue`, `SMG_Sight_{Dahl,Hyperion,Maliwan}`, `Sniper_Sight_None_{Buffalo,Longbow}`, and `*_Sight_None`.
- **Crosshair hide rule (`UI_HUD.HUD`)**:
  - Confirmed in 16 ms live trace: `p1.crosshairs._visible` stays `true` throughout ADS, while
    `p1.crosshairs.outer._visible` flips `false` once full zoom settles (`ZST_Zoomed`, `t ≈ 0.21 s`).
- **Scoped viewmodel hiding & scope movie (`WillowWeapon.DisplayScope` & `WeaponScopeGFxMovie`)**:
  - Confirmed via `WillowGame.upk` script: when `IsScoped()` is true, `DisplayScope(bDisplay)` simultaneously sets
    `Weapon.FirstPersonMesh.SetHidden(bDisplay)` and `WillowPlayerPawn.Arms.SetHidden(bDisplay)` and calls
    `WeaponScopeGFxMovie.InitializeFromWeapon(self, bDisplay)` (`UI_Scopes.Scopes`) to enable or close the scope overlay.
- **ADS sight spread & foot-speed modifiers (`ZoomWeaponAttributeEffects` / `ZoomExternalAttributeEffects`)**:
  - Foot speed modifier during ADS: `-2.0` on standard sights (`-3.0` on `FremingtonsEdge`, `-1.0` on `Buffalo`/`Longbow`).
  - Spread modifiers: Jakobs `-0.5`, Hyperion `-0.4`, Dahl `-0.3`, Shotgun Bandit / `SG_Sight_None` `-0.25`,
    Maliwan / Torgue `-0.2`, Vladof `-0.15`.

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

1. `crates/ow-host/src/pause_movie.rs`:
   - Matched live `FrontendGFxMovie` on `Menumap`: `menu.lobbyMenuDeco._visible = false`, header `"MAIN MENU"`,
     tooltips `"[Enter] Select    [Escape] Back\n[C] Select Character    [N] Network Mode"`, and live `CameraActor_2`
     Matinee framing (`184.4 UU`, `stand_in.z + 8.0`, preserved `+11.25°` pitch, `90.0°` horizontal FOV).
2. `crates/ow-host/src/weapon.rs`:
   - Calibrated `ADS_IN_DURATION_S` / `ADS_OUT_DURATION_S` (`0.20 s`), `ADS_FOV_LERP_PCT = 0.35` world-FOV curve,
     `should_hide_hip_crosshair` threshold (`0.90`), exact 40/40 `bScoped` sight table (`SMG_Sight_{Hyperion,Maliwan}`
     and `Sniper_Sight_None_{Buffalo,Longbow}`), exact `sight_zoom_grade_increase` / `zoom_fov_for_sight`
     (`WeaponType.ZoomedEndFOV / (1.0 + 0.13 * GradeIncrease)`), and `melee_base_damage` (`20.0 * 1.13^level`).
3. `crates/ow-host/src/play.rs` & `crates/ow-host/src/play/ui_layer.rs`:
   - Wired `view_projection_fov_render` (`MIN_RENDER_FOV_DEG = 10.0`), `maya_standin_feet_pos` (`-86.0 UU`),
     per-sight `zoom_fov_for_sight` in `sync_ads_weapon_optic`, and `p1.crosshairs.outer._visible` ADS suppression.
