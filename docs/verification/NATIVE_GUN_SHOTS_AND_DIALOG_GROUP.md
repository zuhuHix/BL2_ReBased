# Multi-pellet weapon shots, firing-mode damage types, impact behaviors, and TriggerGroupEvent (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane ANALYST-GUN-SHOTS-AND-DIALOG-GROUP, decision
`docs/decisions/2026-12/2026-12-04-23-record-gun-shots-and-dialog-group.md`. Read from the game executable with Ghidra
(`tools/ghidra/run.ps1 -ReadOnly` and local read-only scripts under the machine lock). Field names and UnrealScript
bytecode come from the cooked packages (`tools/ghidra/class_layout.py` and `research/script_disasm.py`). Written in our
own words: no raw listings, pseudo-code, addresses, offsets, or listing structure is reproduced here, and raw
output stays under ignored `local/analysis/`. **Every rule is UNVERIFIED in the running game.** Section 7 gives the
bl-sdk checks that would confirm them.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules from this note
alone.

## 1. Summary

This note supplies clean-room contracts for four bounded gaps from `crates/ow-combat/src/hit/shot.rs` (lines 29, 46,
51, 54 to 57) and `NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (PR #833); runtime refusals remain on main until
implemented:

| Item | Area | Key finding | Confidence | Status |
|---|---|---|---|---|
| 1 | Multi-pellet shots (`shot.rs:51`) | `SharedFireAmmunition` spends `ShotCost` ONCE per trigger pull before `InstantFire` loops `0..ProjectilesPerShot`; in `WillowLightProjectileManager.AddProj`, the previously unidentified shooter check is `Pawn.IsPlayerPawn()` (`WillowPlayerPawn`: always true; other pawns: `Controller != None` and `Controller.bIsPlayer`). Player multi-pellet `Bullet` shots store `GetMultiProjectileDamage()` (splitting ONLY `MT_PreAdd`/`MT_PostAdd` bonus damage by `ProjectilesPerShot`, NOT base weapon damage); AI, single-pellet, and `HitScan` shots store full `InstantHitDamage` | high | UNVERIFIED |
| 2 | Firing-mode selection and `DamageTypeDefinition` (`shot.rs:29,46,57`) | Settles `shot.rs:46`: `InstantFire` returns immediately when `GetFiringModeDefinition()` is None (ammo already spent), while `FiringModeDefinitionFire` defensively treats None as HitScan only if invoked directly. Matches `GetFiringModeDefinition` priority (barrel, else elemental, else type). `GetDamageTypeDefinitionForFiringMode` is a **pure override**: `FiringModeDef.DamageTypeDefinition` if non-None, else `InstantHitDamageTypeDefinitions[0]`, else None | high | UNVERIFIED |
| 3 | `ImpactResponses` and `RunBehaviorsForImpact` (`shot.rs:54-56`) | `GetDamageSurfaceTypeFromImpact` queries `WillowGame.IDamageSurface.GetDamageSurfaceTypeFromHit(Impact.HitInfo)` on `HitActor` (else 0). `GetImpactResponseIndex` scans `ImpactResponses` for the first matching `DamageSurfaceType` (-1 if none). `ProcessInstantHitBullet` skips `TakeDamage` when `bDisableRegularBulletDamage` is true, then always calls `RunBehaviorsForImpact`, which packs `"ImpactData"` into `Engine.BehaviorBase.BehaviorParameters` (`Parameters` entries of `BehaviorParameterUnion` using fields `ParameterName` and `ImpactInfoData`), brackets `WillowGame.Behavior_Explode` entries with `FiringModeDef.ExplosionOverrideDefinition` (target field is not a cooked property on `Behavior_Explode`; non-None override stays `NotRead` in Off), and runs `OnAnyImpact` then `ImpactResponses[idx].Behaviors` via `BehaviorBase.RunBehaviors` (gameplay-capable, not presentation-only) | high | UNVERIFIED |
| 4 | `WillowDialogManager.TriggerGroupEvent` (PR #833) | `WillowDialogManager` inherits `GearboxDialogManager.TriggerGroupEvent` unchanged (no override). Mutates `EventDataPool` (`UseCount`, `EventInfo`, `Instigator`, `Other`, `ObjectParameter`, `LastTalker = None`) and synchronously calls `EventNode.ActivateOutput(0)`. Hub ruling (2026-12-04, decision `2026-12-04-23`, extending `2026-12-04-05`, Off only) keeps general `TriggerGroupEvent` strict while approving a logged Off headless presentation stand-in specifically for void fire-and-forget `TriggerTemplateEvent` / `StaticTriggerTemplateEvent` chatter | high | UNVERIFIED |

## 2. Multi-pellet weapon shots (`shot.rs:51`)

### 2.1 Trigger pull, ammo consumption, and pellet loop

- **Inputs:** receiver `WillowWeapon` (`CurrentFireMode`, `ShotCost`, `ProjectilesPerShot`, `InstantHitDamage`,
  `Spread`, `AutomaticBurstCount`, `CurrentBurstShotCount`, `NextFiringPatternIndex`, `Instigator`, `InvManager`),
  resolved `FiringModeDefinition` (`FireType`, `bSuppressWeaponSpread`), and `WillowLightProjectileManager`.
- **Observable results:**
  - **Ammo consumption:** `SharedFireAmmunition` invokes `ConsumeAmmo(CurrentFireMode)` (calling `AddAmmo(-ShotCost)`
    unless `InvManager.bInfiniteAmmo` is true) **once per trigger pull**, never inside the pellet loop.
  - **`FiringModeDefinitionFire` (`Bullet` (`0`), `Beam` (`1`), `HitScan` (`3`)):** calls `UpdateFiredStats(1)` and
    `IncrementFlashCount()` once, computes `StartTrace = InstantFireStartTrace()` and
    `AimAdjustment = GetAdjustedAim(StartTrace)`, and executes `ProjectilesPerShot` iterations (`0 .. ProjectilesPerShot - 1`):
    - Each iteration resolves `FiringModeDefinition.GetFiringPatternAdjustments(...)` and applies `AddSpread(...)`
      unless `FiringModeDefinition.bSuppressWeaponSpread` is true.
    - **`HitScan` (`3`):** traces each pellet into `ImpactList`; after all pellets trace, invokes
      `ProcessInstantHitBullet` for each collected impact passing full **`InstantHitDamage`** (never calls
      `GetMultiProjectileDamage`).
    - **`Bullet` (`0`):** calls `WillowLightProjectileManager.AddProj(StartTrace, HitLocation, Instigator,
      FiringModeDefinition, true, IsOvercharged(), ShouldBulletRicochetTowardsEnemy())` once per pellet.
    - After the loop finishes, calls `NotifyFiringPatternWhenShotComplete(NextFiringPatternIndex)` when
      `AutomaticBurstCount == 0` or `CurrentBurstShotCount >= AutomaticBurstCount`.
  - **`ProjectileDefinitionFire` (`Rocket` (`2`)):** calls `UpdateFiredStats(1)` and `IncrementFlashCount()` once,
    then runs `ProjectilesPerShot` iterations with the same pattern/spread adjustment, spawning one
    `ProjectileDefinition.ProjectileClass` actor per pellet (initialized via `InitializeFromDefinition`,
    `WeaponTypeDefinition.ProjectileBaseValues`, `InitWithWaveMotion`, and `InitStats`).
- **Side effects and observable ordering constraints:** `ConsumeAmmo` commits before `InstantFire()` runs (so ammo is
  already spent even if `GetFiringModeDefinition()` is `None`); for `HitScan`, all pellet traces collect into
  `ImpactList` before any `ProcessInstantHitBullet` damage call fires.

### 2.2 Per-pellet damage in `AddProj` and `GetMultiProjectileDamage`

In `WillowLightProjectileManager.AddProj`, the shooter check on the `Shooter` (`Instigator`) pawn is
**`Pawn.IsPlayerPawn()`** (`WillowPlayerPawn` always returns `true`; `Pawn`, `GearboxPawn`, `WillowPawn`, and
`WillowAIPawn` return `true` iff `Controller != None` and `Controller.bIsPlayer` is true):

- **Inputs:** `Weapon` (`ProjectilesPerShot`, `InstantHitDamage`, `InstantHitDamageBaseValue`,
  `InstantHitDamageModifierStack`) and `Shooter` (`Instigator`).
- **Observable results:**
  - When `Weapon.ProjectilesPerShot == 1`, `Shooter == None`, or `Shooter.IsPlayerPawn()` is false: `AddProj` stores
    full **`Weapon.InstantHitDamage`**.
  - When `Weapon.ProjectilesPerShot > 1` and `Shooter.IsPlayerPawn()` is true: `AddProj` stores
    **`Weapon.GetMultiProjectileDamage()`**, which aggregates `Weapon.InstantHitDamageModifierStack` into
    `scale_pos` (`MT_Scale` (`0`) values `> 0.0`), `scale_neg` (`MT_Scale` values `<= 0.0`),
    `scale_factor = (1.0 + scale_pos) / (1.0 - scale_neg)`, `pre_add` (`MT_PreAdd` (`1`)), and `post_add`
    (`MT_PostAdd` (`2`), such as amp shield bonuses), returning:

    `per_pellet = (pre_add * scale_factor + post_add) / ProjectilesPerShot + InstantHitDamageBaseValue * scale_factor`

- **Side effects and observable ordering constraints:** read-only damage calculation. Base weapon damage
  (`InstantHitDamageBaseValue * scale_factor`) is **never** divided by `ProjectilesPerShot`; only `MT_PreAdd` and
  `MT_PostAdd` bonus damage splits across pellets. When `pre_add == 0.0` and `post_add == 0.0`,
  `GetMultiProjectileDamage()` equals `InstantHitDamage` exactly, matching the live bullymong shotgun observations in
  `PROJECTILE_FIRING_PATTERNS_LIVE.md`.

## 3. Firing-mode selection and `DamageTypeDefinition` (`shot.rs:29,46,57`)

### 3.1 Resolving the no-firing-mode disagreement (`shot.rs:46`)

Disassembling both script functions resolves the apparent conflict between `NATIVE_WEAPON_TRIGGER_AMMO.md` section 3
and `NATIVE_WEAPON_FIRING.md` section 1.2 step 4:

- **`WillowWeapon.InstantFire`:** calls `GetFiringModeDefinition()` and immediately checks whether the returned
  `FiringMode` is non-None; when `FiringMode` is None, `InstantFire` **returns immediately without firing anything**
  (and `SharedFireAmmunition` has already spent `ShotCost` via `ConsumeAmmo`). When non-None, it dispatches on
  `FiringMode.FireType`: `Bullet` (0), `Beam` (1), and `HitScan` (3) call `FiringModeDefinitionFire(FiringMode)`;
  `Rocket` (2) calls `ProjectileDefinitionFire(FiringMode)`; any other value returns.
- **`WillowWeapon.FiringModeDefinitionFire`:** defensively sets `bIsHitScan = (FiringModeDefinition == None) or
  (FiringModeDefinition.FireType == 3)`. That fallback is unreachable from `InstantFire`, and would only apply if a
  caller invoked `FiringModeDefinitionFire(None)` directly (which would then hit `ProcessInstantHitBullet`'s early
  return on `FiringModeDef == None`).

Therefore, for a normal weapon trigger pull with no firing mode, **no shot fires** (ammo is spent, zero pellets or
hits are produced).

### 3.2 Elemental part `FiringMode` priority (`shot.rs:29`)

Static inspection of `WillowWeapon.GetFiringModeDefinition` matches `NATIVE_WEAPON_GET_FIRING_MODE.md` section 2
unchanged (`UNVERIFIED` in game): selects `DefinitionData.BarrelPartDefinition.CustomFiringModeDefinition` if non-None,
else `DefinitionData.ElementalPartDefinition.CustomFiringModeDefinition` if non-None, else
`DefinitionData.WeaponTypeDefinition.DefaultFiringModeDefinition` if non-None, else `None`.

### 3.3 Firing-mode `DamageTypeDefinition` override (`shot.rs:57`)

- `WillowWeapon.StaticGetWeaponDamageType(DefinitionData)` returns
  `ElementalPartDefinition.CustomDamageTypeDefinition` when set, else
  `WeaponTypeDefinition.DefaultDamageTypeDefinition`. `ClientInitializeFromWeaponTypeDefinition` stores that result in
  `InstantHitDamageTypeDefinitions[0]`.
- `WillowWeapon.GetDamageTypeDefinitionForFiringMode(FiringModeDef)` (called by `ProcessInstantHitBullet` when
  configuring the damage pipeline) is a **pure override**, not a merge: returns `FiringModeDef.DamageTypeDefinition`
  when `FiringModeDef` and its field are non-None, else `InstantHitDamageTypeDefinitions[0]` when
  `InstantHitDamageTypeDefinitions.Length > 0`, else `None`. *(Always indexes element `0` of
  `InstantHitDamageTypeDefinitions`, not `CurrentFireMode`.)*

## 4. `ImpactResponses` and `RunBehaviorsForImpact` (`shot.rs:54-56`)

### 4.1 Surface lookup, response selection, and `ProcessInstantHitBullet` / `RunBehaviorsForImpact` contract

- **Inputs:** direct-hit `Impact` (`HitActor`, `HitInfo`, `HitLocation`), non-None `FiringModeDef` (`ImpactResponses`,
  `OnAnyImpact`, `bSuppressImpactEffects`, `ExplosionOverrideDefinition`), `FireMode`, `Damage`, `Momentum`,
  `InstigatorController`, `InstantHitDamageTypes`, and `InstantHitImpactDefinitions`.
- **Observable results:**
  - **Surface lookup (`WillowWeapon.GetDamageSurfaceTypeFromImpact`):** queries `Impact.HitActor` for
    `WillowGame.IDamageSurface` (declared in cooked `WillowGame.upk`) and returns
    `GetDamageSurfaceTypeFromHit(Impact.HitInfo)`; returns `0` (`SURFACE_Default`) if `HitActor` is `None` or does not
    implement `WillowGame.IDamageSurface`.
  - **Response index (`FiringModeDefinition.GetImpactResponseIndex`):** returns the first index (`0..`) in
    `FiringModeDef.ImpactResponses` (`BulletImpactEventData`: `DamageSurfaceType`, `bDisableRegularBulletDamage`,
    `Behaviors`) whose `DamageSurfaceType` equals `surface`, or `-1` if none matches.
  - **Damage dispatch:** if `0 <= idx < ImpactResponses.Length` and
    `ImpactResponses[idx].bDisableRegularBulletDamage` is true, **skips `TakeDamage` entirely**. Otherwise configures
    `DamagePipeline` with `DamageTypeDef = GetDamageTypeDefinitionForFiringMode(FiringModeDef)` and
    `ImpactDef = InstantHitImpactDefinitions[FireMode]` (unless `FiringModeDef.bSuppressImpactEffects` is true), and
    invokes `HitActor.TakeDamage(Damage, InstigatorController, HitLocation, Momentum, InstantHitDamageTypes[FireMode],
    HitInfo, Self, Pipeline)`.
  - **Impact behaviors (`FiringModeDef.RunBehaviorsForImpact`):** runs unconditionally (even when `TakeDamage` was
    skipped):
    - Packs `Impact` into cooked `Engine.BehaviorBase.BehaviorParameters` (`Parameters` array of `BehaviorParameterUnion`
      with `ParameterName = 'ImpactData'` and `ImpactInfoData = Impact`) appended to the caller's parameter list.
    - Runs `FiringModeDef.OnAnyImpact` via `BehaviorBase.RunBehaviors`, then (if `0 <= idx < ImpactResponses.Length`)
      runs `FiringModeDef.ImpactResponses[idx].Behaviors` via `BehaviorBase.RunBehaviors`.
    - Each `BehaviorBase.RunBehaviors` call is bracketed by an override helper that temporarily applies
      `FiringModeDef.ExplosionOverrideDefinition` to any `WillowGame.Behavior_Explode` entries in the array and clears
      it back to `None` afterward. *(Cooked UPK check: `WillowGame.Behavior_Explode` declares `Definition`, `SelfActor`,
      `OverrideActor`, `OverrideName`, and `OverrideContext`, and has no cooked property named
      `ExplosionOverrideDefinition`; whether the helper writes a native override member or `Definition` is unconfirmed
      here, so Off leaves a non-None `ExplosionOverrideDefinition` on a `Behavior_Explode` entry as write-free
      `NotRead`.)*
- **Side effects and observable ordering constraints:** hit-tracking notification runs before `TakeDamage`; `TakeDamage`
  (when not disabled) completes before `RunBehaviorsForImpact`; and `OnAnyImpact` executes before
  `ImpactResponses[idx].Behaviors`.

**Presentation vs gameplay separation in headless Off:** `RunBehaviorsForImpact` is a **gameplay-capable behavior
dispatcher** (explicitly supporting `Behavior_Explode` for explosive bullets, as well as status-effect or projectile
behaviors). It does **not** render decals, particles, or impact audio itself (those live separately on
`ImpactDefinition` / `PlayImpactEffects`). Therefore `RunBehaviorsForImpact` must **not** be skipped wholesale as a
presentation no-op in Off; instead, Off should execute `OnAnyImpact` and `ImpactResponses[idx].Behaviors` through
`BehaviorBase.RunBehaviors` (empty arrays are exact no-ops; any individual behavior inside them uses its own Off
contract or `NotRead`).

## 5. `WillowDialogManager.TriggerGroupEvent` (PR #833)

Static inspection shows that **`WillowDialogManager` inherits `GearboxDialogManager.TriggerGroupEvent` unchanged with
no override**, sharing the body documented in `NATIVE_DIALOG.md` (`UNVERIFIED` in game):

- **Inputs:** receiver dialog manager (`EventDataPool`), `Group`, `Tag` (`IsValid()`, `bSoundEffect`), `WorldInfo.NetMode`,
  `Instigator`, `Other`, `ObjectParameter`, and optional `Reuse` object.
- **Observable results:**
  - **No-op guards (return `None`, zero writes):** returns `None` when `this`, `Group`, or `Tag` is `None`; when
    `Tag.IsValid()` is false; when `Tag.bSoundEffect` is false and `WorldInfo.NetMode == NM_Client`; or when
    `Group.FindEvent(Tag)` finds no enabled `DialogEvents` entry matching `Tag`.
  - **Matched enabled event:** acquires a `GearboxDialogEventData` from `EventDataPool` (or binds `Reuse`), sets
    `EventInfo`, increments `UseCount` on pool reuse, writes `Instigator`, `Other`, `ObjectParameter`, clears
    `LastTalker = None`, synchronously triggers `EventNode.ActivateOutput(0)` (traversing the dialog graph and starting
    Wwise audio / talker live-line state), and returns the `GearboxDialogEventData`.
- **Side effects and observable ordering constraints:** `GearboxDialogEventData` fields are populated before
  `EventNode.ActivateOutput(0)` runs synchronously.

**Implications for `NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (PR #833:
`WillowDialogGlobalsDefinition.TriggerTemplateEvent` / `StaticTriggerTemplateEvent`):**

- Callers of `TriggerTemplateEvent` / `StaticTriggerTemplateEvent` (such as `AddKillStreakScore` in link 3 or ambient
  pain/respawn chatter) pass `DefaultTemplateGroup` and discard the void return value: no mission or gameplay script
  polls `EventData.IsActive()` on them, unlike `Behavior_TriggerDialogEvent` or `GearboxSeqAct_TriggerDialogName`.
- When `EventGroup.FindEvent(EventTag)` finds no matching enabled event (or `Group` / `Tag` is absent), both
  `TriggerGroupEvent` and `TriggerTemplateEvent` are exact C++ no-ops.
- When `TheDialogManager` is live and `DefaultTemplateGroup` contains a matching enabled event, running
  `TriggerGroupEvent` mutates `EventDataPool` and triggers the talker audio graph. **Hub ruling (2026-12-04, decision
  `2026-12-04-23`, extending `2026-12-04-05`, `ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in
  game):** general `TriggerGroupEvent` (such as `Behavior_TriggerDialogEvent`) stays strict (`NotRead` on live matches
  until the dialog graph is ported to Rust), while void fire-and-forget `TriggerTemplateEvent` /
  `StaticTriggerTemplateEvent` calls over a live `WillowDialogManager` and non-None `DefaultTemplateGroup` use a logged
  headless Off presentation stand-in (logged as harness input).

## 6. Off contracts and synthetic test cases (UNVERIFIED)

**`ParityMode::Reference` is unchanged** for every item in this note.

1. **Multi-pellet shots (`crates/ow-combat/src/hit/shot.rs`, Off):**
   - Lift the `ProjectilesPerShot > 1` `NotRead` guard for `Bullet` and `HitScan`:
     - `HitScan`: each of `ProjectilesPerShot` pellets carries `Weapon.InstantHitDamage`.
     - `Bullet`: when `ProjectilesPerShot == 1`, `Shooter` is None, or `Shooter.IsPlayerPawn()` is false (AI), each
       pellet carries `Weapon.InstantHitDamage`; when `ProjectilesPerShot > 1` and `Shooter.IsPlayerPawn()` is true,
       each pellet carries `GetMultiProjectileDamage()` = `(pre_add * S + post_add) / ProjectilesPerShot +
       InstantHitDamageBaseValue * S`.
     - Ammo (`ShotCost`) is spent once per shot, not per pellet; `ProjectilesPerShot <= 0` produces zero pellets.
     - **Preflight and partial-write safety:** check declared weapon properties (`ProjectilesPerShot`,
       `InstantHitDamage`, `InstantHitDamageBaseValue`, `InstantHitDamageModifierStack`) and residency of `Shooter`
       (and `Shooter.Controller` when `Shooter` is a non-`WillowPlayerPawn` `Pawn`) before mutating ammo or applying
       damage. If a later pellet's `TakeDamage` or `RunBehaviorsForImpact` refuses after `ConsumeAmmo` or an earlier
       pellet has already mutated state, surface the refusal with `after_partial_writes`.
   - **Synthetic tests:** (a) player 6-pellet shotgun with `pre_add = 0, post_add = 0` yields full `InstantHitDamage`
     per pellet; (b) player 6-pellet shotgun with `post_add = 60` (Amp bonus) adds `+10` per pellet while keeping base
     damage unsplit; (c) AI 6-pellet shotgun with `post_add = 60` keeps full `InstantHitDamage` per pellet;
     (d) `HitScan` multi-pellet keeps full `InstantHitDamage` per pellet; (e) `ConsumeAmmo` deducts `ShotCost` once for
     a 6-pellet shot; (f) refusal on a later pellet after an earlier pellet mutated state carries
     `after_partial_writes`.
2. **No firing mode and firing-mode `DamageTypeDefinition` (`shot.rs`, Off):**
   - Weapon with `GetFiringModeDefinition() == None`: treat as a zero-pellet no-op on the shot path (zero `TakeDamage`
     calls and zero hits; `SharedFireAmmunition`, where modelled, still spends `ShotCost` before calling `InstantFire`).
   - `DamageTypeDefinition` resolution: `FiringModeDef.DamageTypeDefinition` when non-None, else
     `InstantHitDamageTypeDefinitions[0]`, else `None` (lifting `shot.rs:57`'s `NotRead`), validating declared fields
     write-free before damage dispatch.
   - **Synthetic tests:** (a) no firing mode produces zero hits; (b) firing mode with `DamageTypeDefinition = X`
     overrides `InstantHitDamageTypeDefinitions[0] = Y` to `X`; (c) firing mode with `DamageTypeDefinition = None`
     falls back to `InstantHitDamageTypeDefinitions[0] = Y`.
3. **`ImpactResponses` and `RunBehaviorsForImpact` (`shot.rs`, Off):**
   - Resolve `surface` via `WillowGame.IDamageSurface.GetDamageSurfaceTypeFromHit` (or `0` when no `IDamageSurface`),
     scan `ImpactResponses` for first matching `DamageSurfaceType`, skip `TakeDamage` when
     `bDisableRegularBulletDamage` is true, and run `OnAnyImpact` and `ImpactResponses[idx].Behaviors` via
     `BehaviorBase.RunBehaviors` packing `"ImpactData"` into cooked `Engine.BehaviorBase.BehaviorParameters.Parameters`
     (`BehaviorParameterUnion` fields `ParameterName` and `ImpactInfoData`).
   - **Preflight and partial-write safety:** before invoking `TakeDamage` or any impact behavior, preflight
     `FiringModeDef`, `ExplosionOverrideDefinition`, `OnAnyImpact`, `ImpactResponses`, and `HitActor` so that a
     non-None `FiringModeDef.ExplosionOverrideDefinition` targeting a `WillowGame.Behavior_Explode` element (no cooked
     override property) or an unmodelled `IDamageSurface` hit-info read refuses write-free `NotRead`. If a behavior
     inside `OnAnyImpact` or `ImpactResponses[idx].Behaviors` refuses *after* `TakeDamage` (or an earlier impact
     behavior) has already mutated state, surface the refusal with `after_partial_writes`.
   - **Synthetic tests:** (a) non-empty `ImpactResponses` with no matching surface runs `TakeDamage` normally and runs
     empty `OnAnyImpact`; (b) matching surface with `bDisableRegularBulletDamage = true` skips `TakeDamage`; (c)
     matching surface with non-empty `Behaviors` or non-empty `OnAnyImpact` invokes `BehaviorBase.RunBehaviors` with
     `BehaviorParameters.Parameters` carrying `ParameterName = 'ImpactData'` and `ImpactInfoData`; (d) non-None
     `ExplosionOverrideDefinition` with `WillowGame.Behavior_Explode` refuses write-free `NotRead` before `TakeDamage`;
     (e) an unported impact behavior refusing after `TakeDamage` committed carries `after_partial_writes`.
4. **`WillowDialogManager.TriggerGroupEvent` / `TriggerTemplateEvent` (Off):**
   - Check load-free residency of `Group`, `Tag`, and `DefaultTemplateGroup` (refusing write-free `NotRead` if a
     non-None referenced object is unloaded) before taking either the no-op return or the stand-in path.
   - Exact C++ no-op returning `None` when `Group` or `Tag` is None, when `Tag.IsValid()` is false, when
     `Tag.bSoundEffect` is false on `NM_Client`, or when `Group.FindEvent(Tag)` finds no matching enabled event.
   - General `TriggerGroupEvent` with a matching enabled event: keep `NotRead` until Rust ports the dialog graph.
   - Void `TriggerTemplateEvent` / `StaticTriggerTemplateEvent` over a live `WillowDialogManager` + non-None
     `DefaultTemplateGroup`: under the approved Hub ruling (decision `2026-12-04-23`, extending `2026-12-04-05`), log
     as a headless Off presentation stand-in (`ParityMode::Reference` unchanged, `UNVERIFIED` in game).

## 7. Live bl-sdk confirmation checks (not yet run)

1. **Multi-pellet amp split:** equip a multi-pellet shotgun and an Amp shield on Maya, hook `AddProj` / `TakeDamage`
   on a Bullymong, and confirm each pellet carries `Base * S + Amp / ProjectilesPerShot` (and compare against an AI
   shotgunner to confirm `IsPlayerPawn()` returning false keeps full `InstantHitDamage`).
2. **Firing-mode `DamageTypeDefinition` override:** fire a weapon whose `FiringModeDefinition.DamageTypeDefinition` is
   non-None and confirm `ProcessInstantHitBullet` supplies the firing mode's definition rather than
   `InstantHitDamageTypeDefinitions[0]`.
3. **Impact responses:** fire a weapon with `ImpactResponses` (`bDisableRegularBulletDamage` or `Behavior_Explode` in
   `OnAnyImpact`) and confirm `TakeDamage` skipping and `ExplosionOverrideDefinition` application.
4. **Template dialog:** hook `WillowDialogManager.TriggerGroupEvent` during a kill streak (`AddKillStreakScore`) to
   confirm `DefaultTemplateGroup` matching and `EventDataPool` reuse.

## 8. Hub ruling and out-of-scope items

1. **Hub ruling (settled 2026-12-04, decision `2026-12-04-23`, extending `2026-12-04-05`, `ParityMode::Off` only,
   `ParityMode::Reference` unchanged, UNVERIFIED in game):** because `WillowDialogManager.TriggerGroupEvent` inherits
   `GearboxDialogManager`'s body unchanged and `TriggerTemplateEvent` / `StaticTriggerTemplateEvent` are void
   fire-and-forget ambient chatter triggers over `DefaultTemplateGroup` (never polled by missions), approved a logged
   headless Off presentation stand-in specifically for `TriggerTemplateEvent` / `StaticTriggerTemplateEvent` over a live
   `WillowDialogManager` + non-None `DefaultTemplateGroup`, while keeping general `TriggerGroupEvent` (such as
   `Behavior_TriggerDialogEvent`) as typed `NotRead` on live event matches.
2. **Unread items left out of scope:** `Beam` and `Rocket` projectile flight/collision beyond `ProjectileDefinitionFire`
   spawn setup; per-frame `WillowLightProjectileManager` tick physics (gravity, friction, ricochet bounce); and full
   Rust porting of the `GearboxDialog` node graph.
