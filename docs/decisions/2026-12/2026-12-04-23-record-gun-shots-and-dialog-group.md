## 2026-12-04: Record multi-pellet weapon shots, firing-mode damage types, impact behaviors, and TriggerGroupEvent

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-GUN-SHOTS-AND-DIALOG-GROUP` (docs only, clean room).
Record: [NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md](../../verification/NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md). Status:
UNVERIFIED in the running game (static Ghidra and cooked-package analysis only).

## Context

Four focused gaps blocked Phase 4 multi-gun shots (`crates/ow-combat/src/hit/shot.rs:29,46,51,54-57`) and live
`WillowDialogManager` template events (`NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md`, PR #833):

1. `shot.rs:51` refused `ProjectilesPerShot > 1` because the shooter check in `WillowLightProjectileManager.AddProj`
   selecting between `InstantHitDamage` and `GetMultiProjectileDamage` was unidentified.
2. `shot.rs:29,46,57` left open the record disagreement on no-firing-mode shots, elemental-part firing mode priority,
   and how `FiringModeDefinition.DamageTypeDefinition` interacts with the weapon's `DamageTypeDefinition`.
3. `shot.rs:54-56` refused firing modes with `ImpactResponses` or `OnAnyImpact` because
   `GetDamageSurfaceTypeFromImpact` and `RunBehaviorsForImpact` were unread.
4. `NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (PR #833) left
   `WillowDialogManager.TriggerGroupEvent` unread when called over a live `WillowDialogManager` and non-None
   `DefaultTemplateGroup`.

## Decision

Record the clean-room analysis and `ParityMode::Off` implementer contracts in
[NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md](../../verification/NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md), with
`ParityMode::Reference` unchanged and no production code modified in this lane:

1. **Multi-pellet shots:** `SharedFireAmmunition` spends `ShotCost` once per trigger pull before `InstantFire` loops
   `0..ProjectilesPerShot`. In `WillowLightProjectileManager.AddProj`, the shooter check is `Pawn.IsPlayerPawn()`
   (`WillowPlayerPawn`: always true; other pawns: `Controller != None` and `Controller.bIsPlayer`). Player multi-pellet
   `Bullet` shots store `GetMultiProjectileDamage()` = `(pre_add * S + post_add) / ProjectilesPerShot +
   InstantHitDamageBaseValue * S` (splitting only `MT_PreAdd`/`MT_PostAdd` bonus damage, never base damage); AI,
   single-pellet, and `HitScan` shots store full `InstantHitDamage`.
2. **Firing-mode selection and `DamageTypeDefinition`:** `InstantFire` returns immediately when
   `GetFiringModeDefinition()` is None (ammo already spent), reconciling the two earlier notes.
   `GetFiringModeDefinition` priority is barrel, else elemental, else type. `GetDamageTypeDefinitionForFiringMode` is a
   pure override: `FiringModeDef.DamageTypeDefinition` when non-None, else `InstantHitDamageTypeDefinitions[0]`, else
   None.
3. **`ImpactResponses` and `RunBehaviorsForImpact`:** `GetDamageSurfaceTypeFromImpact` queries
   `WillowGame.IDamageSurface.GetDamageSurfaceTypeFromHit` (else 0); `GetImpactResponseIndex` matches the first
   `ImpactResponses` entry by `DamageSurfaceType`; `ProcessInstantHitBullet` skips `TakeDamage` when
   `bDisableRegularBulletDamage` is true, then always calls `RunBehaviorsForImpact`, which packs `"ImpactData"` into
   cooked `Engine.BehaviorBase.BehaviorParameters.Parameters` (`BehaviorParameterUnion` fields `ParameterName` and
   `ImpactInfoData`), brackets `WillowGame.Behavior_Explode` entries with `FiringModeDef.ExplosionOverrideDefinition`
   (kept write-free `NotRead` in Off when non-None since cooked `Behavior_Explode` declares no override UProperty), and
   runs `OnAnyImpact` then `ImpactResponses[idx].Behaviors` via `BehaviorBase.RunBehaviors` (gameplay-capable, not
   presentation-only).
4. **`WillowDialogManager.TriggerGroupEvent`:** inherits `GearboxDialogManager.TriggerGroupEvent` unchanged (no
   override); mutates `EventDataPool` and synchronously calls `EventNode.ActivateOutput(0)` when an enabled event
   matches.

## Verification and open items

- **Verified:** nothing in the running game; every rule stays `UNVERIFIED` until confirmed via bl-sdk (section 7 of the
  verification note).
- **Hub ruling recorded (2026-12-04, `ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game):**
  approved a logged headless Off presentation stand-in under `2026-12-04-05` specifically for void fire-and-forget
  `WillowDialogGlobalsDefinition.TriggerTemplateEvent` / `StaticTriggerTemplateEvent` chatter over a live
  `WillowDialogManager` + non-None `DefaultTemplateGroup`, while keeping general `TriggerGroupEvent` (such as
  `Behavior_TriggerDialogEvent`) as typed `NotRead` on live event matches.
- **No code changed**, so no runtime test or measured gate baseline moved.
- **Pre-review hygiene (#845):** rebased onto `origin/main` (`ef0b55b3e3`), settled the approved Hub ruling directly in
  `NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md`, `NATIVE_INDEX.md`, `NATIVE_DIALOG.md`, and `GATES.md`, removed low-level
  implementation and draft wording across all touched notes, aligned cooked UPK names (`WillowGame.IDamageSurface`,
  `Engine.BehaviorBase.BehaviorParameters.Parameters` (`BehaviorParameterUnion` fields `ParameterName` and
  `ImpactInfoData`), `WillowGame.Behavior_Explode` non-UProperty override note, `WillowWeapon.ShotCost`), and tightened
  static-read phrasing so every rule remains explicitly `UNVERIFIED` in game.
