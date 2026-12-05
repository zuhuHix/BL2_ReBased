# Link 3 (`kill_enemy`) and Link 5 (`loot_drop_on_kill`) Tail Natives, plus Uninitialized `PlayerSkillTree` Iterators (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane `ANALYST-L3-L5-TAIL-NATIVES` (decision
`docs/decisions/2026-12/2026-12-05-NNN-native-l3-l5-tail.md`, number pending). Analyst only: zero code edits, zero Rust
builds, and no real-game session. A separate clean-room lane implements any `ParityMode::Off` bindings from this note
alone.

**Sources:**
- `Borderlands2.exe`, inspected locally via read-only Ghidra 12.1.4 queries under the machine run lock (`tools/ue_lock.ps1`);
  raw output remains under ignored `local/analysis/l3_l5_tail/`.
- Cooked UnrealScript packages (`Core.upk`, `Engine.upk`, `GearboxFramework.upk`, `WillowGame.upk`) via
  `research/script_disasm.py` and reflected property layouts via `tools/ghidra/class_layout.py`.
- Existing repository verification records and `origin/main` bindings (`ef0b55b3e`), including
  `crates/ow-combat/src/combat_music.rs`, `crates/ow-combat/src/l3_death_tail.rs`,
  `crates/ow-combat/src/l5_pickup_spawn.rs`, `NATIVE_ACTOR_DESTROY_CONTROLLER.md`,
  `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md`, `NATIVE_COMBAT_MUSIC_AND_AFTER.md`, `NATIVE_SKILLS.md`,
  `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md`, `NATIVE_PICKUP_RB_MINIMAL.md`, `NATIVE_LOOT.md`, and
  `NATIVE_LINK1_TAIL_SETTERS.md`.

**Verification status:** **Every rule in this document is UNVERIFIED in the running game.** No `bl-sdk` session was run
for this note. Every field whose in-memory placement required matching a native class shift against reflected property
metadata is additionally tagged `UNVERIFIED (fitted)`.

---

## 1. End-to-End L3 (`kill_enemy`) and L5 (`loot_drop_on_kill`) Script Tail Audit

Following `Actor.Destroy` clearing on L3 (`#826` + `#880` / `#882`), we traced the entire remaining UnrealScript tail
across `WillowAIPawn.Died` -> `WillowPawn.Died` -> `WillowPawn.DropLootOnDeath` -> `GearboxPawn.Died` -> `Pawn.Died` ->
`WillowGameInfo.Killed` -> `GameInfo.Killed` -> `WillowAIPawn.PlayDying` -> `WillowPawn.PlayDying` ->
`WillowPawn.Dying.BeginState` -> `WillowMind.PawnDied` -> `GearboxMind.PawnDied` -> `Controller.PawnDied` ->
`WillowMind.Destroyed` -> `WillowInventory.DropFrom` -> `WillowInventory.CreatePickup` -> `WillowPickup` (`PostBeginPlay`,
`InventoryAssociated`, `InitializePickupForRBPhysics`, `InitializeDropLifespan`, `SetPickupability`,
`SetInteractParticles`).

### Summary Matrix

| Area / Native | Status on `origin/main` (`ef0b55b3e`) | Documentation Source |
|---|---|---|
| **`CombatMusicManager.EnemyTargetChanged`** | **Unbound (active L3 stop in `WillowMind.PawnDied`)** | **Section 2 below** (pure reflected state; zero audio calls) |
| **`PlayerSkillTree.AllSkillsOfType`, `AllSkills`, `HasTrainedASkillOfType`** (uninitialized tree) | **Refuses with `NotRead` on L13 `go_down`** | **Section 3 below** + cross-note in `NATIVE_SKILLS.md` |
| `WillowRadarManager.RemoveDynamicIcon`, `HitRegionHelper.GetHitRegionFromBoneName`, `WillowObstacleUtility.UnRegisterObstacle`, `WillowDamageTypeDefinition` momentum getters, `WillowAIPawn.SetVehicleRBActorEnabled`, `PrimitiveComponent`/`SkeletalMeshComponent.AddImpulse`, `WillowPawn.Uncharm`, `WillowAIDefinition.OnRevivedPlayerMaster`, `AIDefinition.OnKilledPawn`, `GearboxEngineGlobals`/`WillowGlobals.NotifyActorDied`, `SeqAct_Latent.AbortFor`, `Actor.SetNetUpdateTime`, `WillowPlayerController.GetWillowPlayerPawn` | Unbound / unread on `origin/main` | **Section 4 below** |
| `PrimitiveComponent.SetRBChannel`, `SetBlockRigidBody`, `SetTraceBlocking`, `SetActorCollision`, `SetRBCollidesWithChannel` | Documented (not yet wired for L3 `PlayDying` / `Dying.BeginState`) | `NATIVE_LINK1_TAIL_SETTERS.md` §§2.D–2.G, `NATIVE_L14_BLEED_OUT_RESPAWN.md` §3.3 |
| `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier`, `WillowPickup.InitializePickupForRBPhysics` / `InitializeRBPhysics`, `WillowWeapon.OnUnequip`, `FindBestHolsteredWeapon` / `ReplaceHolsteredWeapon`, `MissionTracker.RegisterMissionDirector` | Documented (awaiting wiring where reached on L5) | `NATIVE_LOOT.md`, `NATIVE_PICKUP_RB_MINIMAL.md`, `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md`, `NATIVE_INVENTORY_EQUIP*`, `NATIVE_USE_INTERACTION.md` |
| `Actor.SpawnForMap`, `DetachComponent`, `DetachFromAny`, `GetSocketWorldLocationAndRotation`, `SetCylinderSize`, `NotifyWeaponBoneControl`, `RecentDropList.Add`/`Contains`, `WillowInventory.GetUniqueID`, `IsCharmed`, `IsChampion`, `PlayTechDeath`, `ActivateEventRule`, `AIComponent.SetTarget`, `ClearState`, `GetTechDeathIndexForDamageType`, `ResetAI`, `ClearDenStats` | Bound on `origin/main` (`l5_pickup_spawn.rs`, `l3_death_tail.rs`, `reset_ai.rs`) | Existing records |

---

## 2. `WillowGame.CombatMusicManager.EnemyTargetChanged(WillowMind Enemy, optional bool bForceRemove)` (L3 Unblocker)

- **Signature:** `native function EnemyTargetChanged(WillowMind Enemy, optional bool bForceRemove)` (`bForceRemove`
  defaults to `false`).
- **L3 caller:** `WillowMind.PawnDied` calls `WillowGameInfo.GetCombatMusicManager().EnemyTargetChanged(Self)` with
  `bForceRemove` omitted (`false`), immediately after `AIComponent.SetTarget(None)`.
- **Native behavior (`UNVERIFIED`):** Pure reflected threat-tracker bookkeeping; **makes no Wwise or audio calls**.
  1. Checks `CombatMusicManager.CombatMusicParams`. If `None`, returns immediately with no side effects.
  2. Checks `Enemy`. If `None`, returns immediately with no side effects.
  3. Walks `CombatMusicManager.TargetedPlayerStates` from the first entry onward:
     - Whenever an entry's `Enemy` reference is `None`, removes that stale entry from `TargetedPlayerStates` in place
       and continues at the same position.
     - When an entry's `Enemy` matches the `Enemy` argument:
       1. Clears the entry's `Player` reference to `None`.
       2. Writes the entry's `StoppedTargetingPlayerTime` to `WorldInfo.TimeSeconds`.
       3. Checks whether the entry should be retained for timeout decay rather than immediately removed: retention
          occurs only when `bForceRemove` is `false`, `Enemy` is **not** in UnrealScript state `'Dead'`, and either
          `Enemy.AIComponent` is `None` or `Enemy.AIComponent.CurrentTarget` is non-`None`. If retained, returns
          immediately (leaving the updated entry in `TargetedPlayerStates`).
       4. Otherwise (either `bForceRemove` is `true`, `Enemy` is in state `'Dead'`, or `Enemy.AIComponent` is
          non-`None` with `CurrentTarget == None` — which holds on `WillowMind.PawnDied` right after `SetTarget(None)`):
          - Runs the manager's threat-adjustment routine with delta equal to `-entry.InitialThreat` (details below).
          - Removes the entry from `TargetedPlayerStates` and returns.
     - If no entry matches `Enemy`, returns after pruning any `None`-`Enemy` entries encountered.
- **Internal threat-adjustment routine (`ModifyThreat`, called with negative `-InitialThreat` here, `UNVERIFIED`):**
  1. Reads `WorldInfo.TimeSeconds` and the current `CombatMusicManager.CurrentThreatValue`.
  2. If `CurrentThreatValue` is `0.0` and the delta is strictly positive, writes `TimeOfNewCombatAction` to
     `WorldInfo.TimeSeconds`.
  3. If `(delta < 0.0 || bCombatMusicManagerEnabled)` and `(TimeSeconds - LastTimeMusicTimedOut) >
     MaxDurationOfThisMoratorium` (strictly greater than):
     - Computes the candidate threat as `min(CurrentThreatValue + delta, CombatMusicParams.HighestThreatAllowed)`.
     - If `TargetedPlayerStates` is currently non-empty (note: during `EnemyTargetChanged`, the matching entry is
       removed **after** this call, so `TargetedPlayerStates` is still non-empty here), clamps the candidate threat up
       to at least `CombatMusicParams.RequiredThreatValueIfTargeted`.
     - Writes `CurrentThreatValue` to the clamped value.
  4. If `CurrentThreatValue <= 0.0`, clamps `CurrentThreatValue` to `0.0` and clears `TimeOfNewCombatAction` to `0.0`.
  5. If `CurrentThreatValue` strictly increased above its value at entry, adds that increase to `UpdateThreatDelta`.
- **Off contract (no headless stand-in or `ThreatModelNoOp` required; `ParityMode::Reference` unchanged):**
  - Require resident `CombatMusicManager` receiver; validate `CombatMusicParams`, `TargetedPlayerStates` (and its
    `TargetedPlayerState` struct fields `Enemy`, `Player`, `InitialThreat`, `StoppedTargetingPlayerTime`), and the
    argument types (`Enemy` object or `None`, optional `bForceRemove` bool defaulting to `false`).
  - If `CombatMusicParams` is `None` or `Enemy` is `None`, return cleanly with zero writes.
  - Require resident `CombatMusicParams` (when threat adjustment is reached, validating `HighestThreatAllowed` and
    `RequiredThreatValueIfTargeted`), resident `WorldInfo` (when a matching entry is found, for `TimeSeconds`), and
    resident `Enemy` and `Enemy.AIComponent` (when a matching entry is found and `!bForceRemove`).
  - Note: when `TargetedPlayerStates` is empty (the common L3 case after `PlayerDamagedByEnemy` ran under
    `ThreatModelNoOp`), `EnemyTargetChanged` validates the receiver and `CombatMusicParams` and returns cleanly with
    zero writes.
  - When `TargetedPlayerStates` is non-empty, compute the full post-call `TargetedPlayerStates` array and threat scalar
    updates (`CurrentThreatValue`, `TimeOfNewCombatAction`, `UpdateThreatDelta`) during preflight, dry-run every write
    with `check_write_in`, and commit atomically.

---

## 3. `WillowGame.PlayerSkillTree.AllSkillsOfType`, `AllSkills`, and `HasTrainedASkillOfType` on an Uninitialized Tree (L13 `go_down` Unblocker)

- **Why L13 stopped:** `WillowPlayerController.InitPlayerSkillTree()` allocates a `PlayerSkillTree` object (with
  `bInitialized == false`, empty `Skills` array, and default zeroed `FirstSkillTypeIndex[5]`) and queues an async
  `SkillTreeDefinitionLoaded` request. In `combat-run`, before that async callback runs, L13 (`go_down`) reaches
  `PlayerSkillTree.AllSkillsOfType(SkillType, OutSkill)`, where the port previously refused with `NotRead` on an
  uninitialized tree.
- **Native behavior (`UNVERIFIED`, confirmed across all three natives):**
  1. **`PlayerSkillTree.AllSkillsOfType(ESkillType SkillType, out SkillDefinition OutSkill)`** (native iterator):
     - Does **not** check `bInitialized` and does **not** assert or error when uninitialized.
     - Reads the starting index from `FirstSkillTypeIndex[SkillType]`.
     - Checks whether that index is in bounds of `PlayerSkillTree.Skills` (non-negative and strictly less than
       `Skills.Num()`).
     - **On a freshly allocated, uninitialized `PlayerSkillTree`**, `Skills` is empty (`Skills.Num() == 0`). Therefore,
       whether `FirstSkillTypeIndex[SkillType]` holds its zero-initialized default `0` or `-1`, the bounds check
       `index < Skills.Num()` immediately fails for **every** `ESkillType` value (including `Proficiency` and all other
       skill types).
     - On bounds failure, the iterator writes `None` to `OutSkill`, advances past the loop body, and returns with
       **zero loop iterations**.
     - On an initialized tree (non-empty `Skills`), it walks the per-type linked index chain stored in each
       `PlayerSkillTreeSkillData` entry until the next index is out of bounds (`< 0` or `>= Skills.Num()`), yielding
       each entry's `SkillDefinition` and writing `None` on termination.
  2. **`PlayerSkillTree.AllSkills(out SkillDefinition OutSkill)`** (native iterator):
     - Iterates `PlayerSkillTree.Skills` sequentially from index `0` while index is strictly less than `Skills.Num()`,
       stopping early if an entry's `SkillDefinition` is `None`.
     - On a freshly allocated, uninitialized `PlayerSkillTree` (`Skills.Num() == 0`), immediately writes `None` to
       `OutSkill` and exits with **zero loop iterations**.
  3. **`PlayerSkillTree.HasTrainedASkillOfType(ESkillType SkillType)`**:
     - Walks the same `FirstSkillTypeIndex[SkillType]` chain bounded by `Skills.Num()`; returns `true` if any reachable
       entry has a positive grade and (when its tier index is in range of `Tiers`) an unlocked tier, else `false`.
     - On a freshly allocated, uninitialized `PlayerSkillTree` (`Skills.Num() == 0`), immediately returns **`false`**
       for every `ESkillType` (including `Proficiency`) with zero writes.
- **Off contract (`ParityMode::Reference` unchanged):**
  - Require resident `PlayerSkillTree` receiver; validate `Skills` (array) and `FirstSkillTypeIndex` (fixed array of
    ints; validate `SkillType` byte is within the array bounds, else `VmError::Script`).
  - For `AllSkillsOfType` and `AllSkills`: preflight `check_out` on `OutSkill` before executing. When `Skills` is empty
    (including when `bInitialized == false`), write `None` to `OutSkill` and execute zero loop iterations (no refusal).
  - For `HasTrainedASkillOfType`: when `Skills` is empty (including when `bInitialized == false`), return `false` with
    zero writes.
  - Note: this applies equally to all `ESkillType` values (including `Proficiency`), because proficiency skills are
    appended to `Skills` only inside `PlayerSkillTree.Initialize` (`NATIVE_SKILLS.md` §3).

---

## 4. Remaining L3 (`kill_enemy`) Tail Natives

Every `ParityMode::Off` contract below requires resident receivers and referenced objects without loading (`NotRead` on
unloaded objects), validates reflected declarations and argument types (`VmError::Script` on mismatch), and dry-runs
all writes via `check_write_in` before committing. `ParityMode::Reference` stays unchanged.

### 4.1 `WillowGame.WillowRadarManager.RemoveDynamicIcon(Object Source)`
- **Signature:** `native function RemoveDynamicIcon(Object Source)`.
- **L3 caller:** `WillowMind.PawnDied` when `bPawnAddedToRadar` is `true`.
- **Native behavior (`UNVERIFIED`):** Runs only when `Actor.Role` equals `ROLE_Authority` and `Source` is non-`None`.
  Scans all fixed slots of `ServerDynamicIcons` (18 slots) and corresponding slots of `RemoteDynamicIcons` (18 slots):
  for every slot whose `ServerDynamicIcons[slot].SourceObject` equals `Source`, clears `SourceObject` to `None`, clears
  `RemoteDynamicIcons[slot].bActive` to `false`, and sets `Actor.bNetDirty` to `true`.
- **Off contract:** Require resident `WillowRadarManager`; check `Role` by enum name `ROLE_Authority`; if not authority
  or `Source` is `None`, return cleanly with zero writes. Otherwise scan all declared `ServerDynamicIcons` /
  `RemoteDynamicIcons` slots, preflight every affected slot write and `bNetDirty = true`, and commit.

### 4.2 `WillowGame.HitRegionHelper.GetHitRegionFromBoneName(name BoneName, BodyHitRegionDefinition DefaultRegion, array<BodyHitRegionDefinition> HitRegionList)`
- **Signature:** `native function BodyHitRegionDefinition GetHitRegionFromBoneName(name BoneName,
  BodyHitRegionDefinition DefaultRegion, out array<BodyHitRegionDefinition> HitRegionList)`.
- **L3 callers:** `WillowPawn.Died` and `WillowPawn.PlayDying` (on `WillowPawn.MyHitRegionHelper`).
- **Native behavior (`UNVERIFIED`):** Scans `HitRegionList` in order. For each non-`None` `BodyHitRegionDefinition`,
  searches its `RegionBoneNames` array for an exact name match with `BoneName`. Returns the first matching
  `BodyHitRegionDefinition`, or `DefaultRegion` if `HitRegionList` is empty or no entry contains `BoneName`. Never
  mutates `HitRegionList` or any object.
- **Off contract:** Require resident `HitRegionHelper` and resident non-`None` entries in `HitRegionList` (before
  reading `RegionBoneNames`); validate `BoneName` as a name and `DefaultRegion` as an object; return the first match or
  `DefaultRegion` with zero writes.

### 4.3 `WillowGame.WillowObstacleUtility.UnRegisterObstacle(Object Obstacle)`
- **Signature:** `native function UnRegisterObstacle(Object Obstacle)`.
- **L3 caller:** `WillowPawn.Died` (on `WillowGlobals.TheObstacleUtility`).
- **Native behavior (`UNVERIFIED`):** Queries `Obstacle` for the `IDynamicObstacle` interface. If `Obstacle` is `None`
  or does not implement `IDynamicObstacle`, does nothing. Otherwise scans `WillowObstacleUtility.Obstacles` in reverse
  index order (from last element to first) and removes every `ObstacleData` entry whose `IDO` interface matches
  `Obstacle`'s `IDynamicObstacle` interface (or whose `Actor` / interface object matches `Obstacle`).
- **Off contract:** Require resident `WillowObstacleUtility` and resident `Obstacle` if non-`None`; validate
  `Obstacles` array and `ObstacleData.IDO` / `Actor` fields. If `Obstacle` is `None` or does not implement
  `IDynamicObstacle`, return cleanly with zero writes. Otherwise preflight the filtered `Obstacles` array write and
  commit.

### 4.4 `WillowGame.WillowDamageTypeDefinition` Ragdoll Momentum Getters
- **Signatures:**
  - `native function bool ApplyUpwardMomentum()`
  - `native function float GetUpwardMomentumScale()`
  - `native function float GetRigidBodyMomentumScale()`
- **L3 caller:** `WillowPawn.PlayDying` when `TearOffMomentum` is non-zero and `HitInfo.BoneName` is non-`None`.
- **Native behavior (`UNVERIFIED`):** Pure reflected property getters on `WillowDamageTypeDefinition` returning
  `bApplyUpwardMomentum`, `UpwardMomentumScale`, and `RigidBodyMomentumScale` respectively. Zero side effects.
- **Off contract:** Require resident `WillowDamageTypeDefinition` receiver; validate each scalar property declaration
  and return its value.

### 4.5 `WillowGame.WillowAIPawn.SetVehicleRBActorEnabled(bool NewValue)`
- **Signature:** `native function SetVehicleRBActorEnabled(bool NewValue)`.
- **L3 caller:** `WillowAIPawn.PlayDying` calls `SetVehicleRBActorEnabled(false)` as its very first statement.
- **Native behavior (`UNVERIFIED`):**
  - When `NewValue` is `false`: checks `WillowAIPawn.PhysicsVehicleCollisionBody` (`UNVERIFIED (fitted)` across a
    subclass shift). If `PhysicsVehicleCollisionBody` is `None`, returns immediately with **zero writes and zero side
    effects**. Otherwise updates collision via `SetCollision(bCollideActors, bBlockActors, false)`, tears down the
    PhysX rigid-body instance, clears `PhysicsVehicleCollisionBody` to `None`, and clears `Actor.bPushedByEncroachers`
    to `false`.
  - When `NewValue` is `true`: if `PhysicsVehicleCollisionBody` is already non-`None`, returns immediately. Otherwise,
    when the pawn's `CylinderComponent` is non-`None` and attached and a live PhysX scene exists, creates and attaches
    the vehicle collision `RB_BodyInstance` / `RB_BodySetup`, sets rigid-body collision flags on the cylinder, and
    clears `Actor.bPushedByEncroachers` to `false` (and clears `bPushedByEncroachers` on exit even if no PhysX scene
    exists).
- **Off contract:**
  - Require resident `WillowAIPawn` receiver; validate `NewValue` as a bool and `PhysicsVehicleCollisionBody` as an
    object property.
  - When `NewValue` is `false` and `PhysicsVehicleCollisionBody` is `None` (the normal L3 `PlayDying` path), return
    cleanly with zero writes and no stand-in needed.
  - When `NewValue` is `true` and `PhysicsVehicleCollisionBody` is already non-`None`, return cleanly with zero writes.
  - Otherwise (active PhysX vehicle-body creation or teardown), refuse with typed `LayerAbsent` (layer: PhysX rigid-body
    physics scene) before any write.

### 4.6 `Engine.PrimitiveComponent.AddImpulse` and `SkeletalMeshComponent.AddImpulse`
- **Signature:** `native function AddImpulse(vector Impulse, optional vector Position, optional name BoneName, optional
  bool bVelChange)` (`Position` defaults to zero; `BoneName` defaults to `None`; `bVelChange` defaults to `false`).
- **L3 caller:** `WillowPawn.PlayDying` applies `DeathRagDollMomentum` to `Pawn.Mesh` after ragdoll setup.
- **Native behavior (`UNVERIFIED`):**
  - `PrimitiveComponent.AddImpulse` looks up the component's PhysX rigid-body actor for `BoneName`. If no live dynamic
    non-kinematic PhysX actor exists, returns immediately with **zero writes and zero side effects**. Otherwise applies
    the impulse (or velocity change when `bVelChange` is `true`) at `Position` (or center of mass when `Position` is
    zero) and wakes the physics actor.
  - `SkeletalMeshComponent.AddImpulse` runs `PrimitiveComponent.AddImpulse` first; then, if `Position` is non-zero and
    the component holds an active PhysX cloth simulation with cloth impulses enabled, raycasts into the cloth and
    applies a scaled impulse. Without a live PhysX body or cloth, does nothing.
- **Off contract:** Require resident `PrimitiveComponent` receiver and validate argument types (`Impulse` and optional
  `Position` as `Core.Object.Vector`, optional `BoneName` as a name, optional `bVelChange` as a bool). When no live
  PhysX rigid-body or cloth instance is modelled on the component (always true in the headless port), return cleanly as
  an exact native no-op with zero writes and no stand-in needed.

### 4.7 `WillowGame.WillowPawn.Uncharm()`
- **Signature:** `native function Uncharm()`.
- **L3 caller:** `WillowPawn.Died` (only when `IsCharmed()` is `true` or `CharmedChild` is non-`None`).
- **Native behavior (`UNVERIFIED`):** Checks `WillowPawn.CharmedParent` (`UNVERIFIED (fitted)` across a subclass shift).
  If `CharmedParent` is `None`, returns immediately with zero writes. Otherwise detaches the pawn from `CharmedParent`'s
  allegiance/controller, restores its original allegiance (when present), clears `CharmedParent.CharmedChild` to `None`,
  sets `Actor.bNetDirty` to `true`, and clears `CharmedParent` to `None`.
- **Off contract:** Require resident `WillowPawn` receiver and validate `CharmedParent`. If `CharmedParent` is `None`,
  return cleanly with zero writes. If `CharmedParent` is non-`None` (an active Thoughtlock/charm link), refuse with
  typed `NotRead` (allegiance/controller detach virtuals on `CharmedParent` were not read in full) before any write.

### 4.8 `WillowGame.WillowAIDefinition.OnRevivedPlayerMaster` and `GearboxFramework.AIDefinition.OnKilledPawn`
- **Signatures:**
  - `native function OnRevivedPlayerMaster(out BehaviorConsumerHandle ConsumerHandle)`
  - `native function OnKilledPawn(out BehaviorConsumerHandle ConsumerHandle, Pawn Killed)`
- **L3 callers:** `WillowAIPawn.Died` (minion revives downed `PlayerMaster`) and `WillowGameInfo.Killed` (AI pawn kills
  a pawn).
- **Native behavior (`UNVERIFIED`):** Both follow the standard `BehaviorProviderDefinition` event-dispatch pattern
  (`NATIVE_DAMAGE_DEATH.md`, `NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md`):
  - `WillowAIDefinition.OnRevivedPlayerMaster`: invokes the behavior kernel on `ConsumerHandle` for event name
    `'OnRevivedPlayerMaster'` with zero event payload arguments.
  - `AIDefinition.OnKilledPawn`: packages `Killed` as a single object payload argument and invokes the behavior kernel on
    `ConsumerHandle` for event name `'OnKilledPawn'`.
- **Off contract:** Delegate to the existing `BehaviorKernel` provider-event dispatch helper with event names
  `'OnRevivedPlayerMaster'` (0 args) and `'OnKilledPawn'` (1 object arg `Killed`), using the same load-free preflight
  and `ConsumerHandle` validation as `BodyClassDeathDefinition.OnKilledBy` and `AIDefinition.OnReset`.

### 4.9 `Engine.GearboxEngineGlobals.NotifyActorDied` and `WillowGame.WillowGlobals.NotifyActorDied`
- **Signature:** `native function NotifyActorDied(Actor TheActor, bool bKeepBody)`.
- **L3 caller:** `WillowPawn.PlayDying` -> `WillowPawn.TellOpportunityPawnIsDead` -> `Pawn.TellOpportunityPawnIsDead`
  (only on the `bDestroyOnDeath` / failed-`InitRagdoll` branch).
- **Native behavior (`UNVERIFIED`):**
  - `WillowGlobals.NotifyActorDied` (inherited from `GearboxGlobals`): if `GearboxGlobals.ThePopulationMaster` is
    non-`None`, invokes `ThePopulationMaster`'s actor-died notification virtual with `(TheActor, bKeepBody, true)`; then
    calls `GearboxEngineGlobals.NotifyActorDied(TheActor, bKeepBody)`.
  - `GearboxEngineGlobals.NotifyActorDied`: if `GearboxEngineGlobals.TheTargetableList` is non-`None`, queries
    `TheActor` for `ITargetable` and, if implemented, removes it from `TheTargetableList` (the exact same unregister
    helper read in `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §1.4).
- **Off contract:**
  - Require resident globals receiver and validate `TheActor` (object or `None`) and `bKeepBody` (bool).
  - Check `ThePopulationMaster` (if declared on receiver): if non-`None`, refuse with typed `NotRead` unless its
    actor-died virtual is ported (consistent with `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §1.2; `None` is an
    exact no-op).
  - Check `TheTargetableList`: if `None`, return cleanly; if non-`None` and `TheActor` is a resident `ITargetable`,
    unregister it using the existing `TargetableList` unregister path (load-free preflight before any write).

### 4.10 `Engine.SeqAct_Latent.AbortFor` and `Engine.Actor.SetNetUpdateTime`
- **`SeqAct_Latent.AbortFor(Actor latentActor)` (`UNVERIFIED`):**
  - Called in `Controller.PawnDied` for each non-`None` entry in `Actor.LatentActions`.
  - If `SeqAct_Latent.bAborted` is already `true`, does nothing. Otherwise scans `SeqAct_Latent.LatentActors`; if
    `latentActor` appears in `LatentActors`, sets `bAborted` to `true`.
  - **Off contract:** Require resident `SeqAct_Latent`; validate `bAborted` and `LatentActors`; if `!bAborted` and
    `LatentActors` contains `latentActor`, preflight and write `bAborted = true`.
- **`Actor.SetNetUpdateTime(float NewUpdateTime)` (`UNVERIFIED`):**
  - Called in `GameInfo.Killed` on a player's `PlayerReplicationInfo`.
  - Writes `Actor.NetUpdateTime` to `NewUpdateTime`.
  - **Off contract:** Require resident `Actor`; validate finite float `NewUpdateTime` and scalar float `NetUpdateTime`;
    preflight and write `NetUpdateTime`.

### 4.11 `WillowGame.WillowPlayerController.GetWillowPlayerPawn()`
- **Signature:** `native function WillowPlayerPawn GetWillowPlayerPawn()`.
- **L3 caller:** `WillowAIPawn.Died` (only when an AI minion with a `PlayerMaster` kills another enemy).
- **Native behavior (`UNVERIFIED`):** Resolves the controller's pawn through a `WillowGame` interface query on the
  pawn/controller to unwrap a `WillowPlayerPawn` (including when seated in a vehicle or controlled proxy).
- **Off contract:** Require resident `WillowPlayerController` and read `Controller.Pawn`. If `Pawn` is `None`, return
  `None`. If `Pawn` is resident and is a `WillowPlayerPawn`, return it. If `Pawn` is a non-`WillowPlayerPawn` (e.g. a
  `Vehicle`), refuse with typed `NotRead` (the vehicle-unwrapping interface method was not read).

---

## 5. L5 (`loot_drop_on_kill`) Tail Audit Summary

Auditing the full L5 chain (`WillowPawn.DropLootOnDeath` -> `ItemPool.SpawnBalancedInventoryFromPool` ->
`WillowInventory.DropFrom` / `WillowWeapon.DropFrom` / `WillowItem.DropFrom` -> `WillowInventory.CreatePickup` ->
`WillowPickup.PostBeginPlay` -> `InventoryAssociated` -> `InitializePickupForRBPhysics` -> `InitializeDropLifespan` ->
`SetPickupability` -> `SetInteractParticles`) confirmed **zero new unread natives** beyond what is already on
`origin/main` or documented in existing verification records:

1. **Already bound on `origin/main` (`ef0b55b3e`):** `GetGameStageForSpawnedInventory`, `GetAwesomeLevel`,
   `EvaluateInitializationData`, `SpawnBalancedInventoryFromPool`, `RecordItemSpawnedEventForAllPlayers`,
   `GetItemTossVelocity`, `GetUniqueID`, `RecentDropList.Add`/`Contains`, `Actor.SpawnForMap`,
   `GetSocketWorldLocationAndRotation`, `SetCylinderSize`, `DetachComponent`, `DetachFromAny`,
   `NotifyWeaponBoneControl`, `WillowWeapon.PreRemoveNotify`, `SetViewDistanceScaleWeaponZoomFactor`,
   `WillowPickup.DestroyPickupParticles`, `WillowGlobals.AddPickup`, `LocalPlayerControllers`, `GetGlobalsDefinition`,
   `GetDropLifeSpanType`, `GetInventoryDefinition`, `SpawnPickupParticles`, `SetLightEnvironment`.
2. **Documented and awaiting wiring only if reached on L5:**
   - `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier` (`NATIVE_LOOT.md`, reached only when a pool's
     `PoolProbability.InitializationDefinition` is named `'AmmoDrops_PerPlayer'`).
   - `WillowPickup.InitializePickupForRBPhysics` / `InitializeRBPhysics` (`NATIVE_PICKUP_RB_MINIMAL.md` +
     `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` §4.8, approved Hub ruling R3 in `2026-12-04-32`).
   - `WillowWeapon.OnUnequip`, `FindBestHolsteredWeapon`, `ReplaceHolsteredWeapon` (`NATIVE_INVENTORY_EQUIP*`, reached
     only when dropping a weapon out of an active `WillowInventoryManager` slot).
   - `MissionTracker.RegisterMissionDirector` (`NATIVE_USE_INTERACTION.md`, reached only when a dropped pickup's
     inventory definition is a `MissionItemDefinition` with a non-`None` `MissionDirective`).
   - `WillowItem.OnPickupAssociated` (`NATIVE_INVENTORY_EQUIP*`, reached from `WillowItem.PickupAssociated`).

---

## 6. Hub Rulings Needed

**No new headless presentation or audio Hub rulings are required for any native in this note:**
- `CombatMusicManager.EnemyTargetChanged` and its `ModifyThreat` helper operate strictly on reflected properties with
  zero audio or Wwise calls — it can be implemented directly as pure `ParityMode::Off` state bookkeeping.
- `PlayerSkillTree.AllSkillsOfType`, `AllSkills`, and `HasTrainedASkillOfType` return 0 iterations / `None` / `false`
  natively on an empty `Skills` array without requiring any stand-in.
- `WillowAIPawn.SetVehicleRBActorEnabled(false)` (with `PhysicsVehicleCollisionBody == None`) and
  `PrimitiveComponent`/`SkeletalMeshComponent.AddImpulse` (with no live PhysX actor/cloth) are exact native no-ops.
- `WillowGlobals.NotifyActorDied` keeps `ThePopulationMaster != None` as `NotRead` (consistent with
  `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §1.2) and unregisters `ITargetable` from `TheTargetableList` when
  present.

---

## 7. Synthetic Test Plan and Real-Game `bl-sdk` Verification Plan

### 7.1 Synthetic Test Plan (`AGENTS.md` rule 9)
1. **`CombatMusicManager.EnemyTargetChanged`:**
   - `CombatMusicParams == None` or `Enemy == None` -> clean no-op with zero writes.
   - Empty `TargetedPlayerStates` -> clean no-op with zero writes (the L3 `WillowMind.PawnDied` path).
   - Stale `Enemy == None` entries in `TargetedPlayerStates` are pruned in place.
   - Matching entry with `bForceRemove == false`, `Enemy` not in `'Dead'`, and `Enemy.AIComponent.CurrentTarget !=
     None`: clears `Player`, writes `StoppedTargetingPlayerTime = TimeSeconds`, keeps the entry, and does not change
     `CurrentThreatValue`.
   - Matching entry with `Enemy.AIComponent.CurrentTarget == None` (or `bForceRemove == true`, or `Enemy` in `'Dead'`):
     subtracts `InitialThreat` via `ModifyThreat` (respecting `LastTimeMusicTimedOut` / `MaxDurationOfThisMoratorium`,
     `HighestThreatAllowed`, `RequiredThreatValueIfTargeted`, and clamping `<= 0.0` to `0.0` + clearing
     `TimeOfNewCombatAction`), and removes the entry from `TargetedPlayerStates`.
   - Unloaded receiver, `CombatMusicParams`, `Enemy`, or `AIComponent` -> `NotRead` with zero writes.
2. **`PlayerSkillTree.AllSkillsOfType`, `AllSkills`, `HasTrainedASkillOfType`:**
   - Freshly allocated uninitialized `PlayerSkillTree` (`bInitialized == false`, `Skills` empty, `FirstSkillTypeIndex`
     zeroed): `AllSkillsOfType` executes 0 iterations and writes `None` to `OutSkill` for every `ESkillType` including
     `Proficiency`; `AllSkills` executes 0 iterations and writes `None`; `HasTrainedASkillOfType` returns `false`.
   - Out-of-bounds `SkillType` byte -> `VmError::Script` before writing `OutSkill`.
   - Unloaded `PlayerSkillTree` -> `NotRead` before writing `OutSkill`.
3. **L3 tail bookkeeping natives:**
   - `WillowRadarManager.RemoveDynamicIcon`: clears matching `SourceObject` and `RemoteDynamicIcons[i].bActive` and sets
     `bNetDirty` on `ROLE_Authority`; no-op on non-authority or `Source == None`.
   - `HitRegionHelper.GetHitRegionFromBoneName`: returns first matching region containing `BoneName` in
     `RegionBoneNames`, else `DefaultRegion`; unloaded list element -> `NotRead`.
   - `WillowObstacleUtility.UnRegisterObstacle`: removes all matching `IDynamicObstacle` entries from `Obstacles`;
     non-obstacle or `None` -> no-op.
   - `WillowDamageTypeDefinition` momentum getters: return exact `bApplyUpwardMomentum`, `UpwardMomentumScale`,
     `RigidBodyMomentumScale`.
   - `WillowAIPawn.SetVehicleRBActorEnabled`: `false` with `PhysicsVehicleCollisionBody == None` -> no-op; `true` with
     `PhysicsVehicleCollisionBody == None` -> `LayerAbsent`.
   - `PrimitiveComponent.AddImpulse` / `SkeletalMeshComponent.AddImpulse`: validates arguments and returns clean no-op
     with no live PhysX body.
   - `WillowPawn.Uncharm`: `CharmedParent == None` -> no-op; non-`None` -> `NotRead` with zero writes.
   - `OnRevivedPlayerMaster` / `OnKilledPawn`: dispatch `'OnRevivedPlayerMaster'` (0 args) and `'OnKilledPawn'` (1
     object arg) through `BehaviorKernel`.
   - `GearboxEngineGlobals.NotifyActorDied` / `WillowGlobals.NotifyActorDied`: unregisters `ITargetable` from
     `TheTargetableList`; refuses with `NotRead` if `ThePopulationMaster != None`.
   - `SeqAct_Latent.AbortFor` sets `bAborted = true` only when `latentActor` is in `LatentActors`; `Actor.SetNetUpdateTime`
     writes `NetUpdateTime`; `WillowPlayerController.GetWillowPlayerPawn` returns `None` or resident `WillowPlayerPawn`
     and `NotRead` on vehicle pawns.

### 7.2 Real-Game `bl-sdk` Verification Plan (Not Yet Run)
In a future authorized real-game session (with save backup and restore per `AGENTS.md`):
1. Kill a Bullymong in Southern Shelf and hook `WillowMind.PawnDied` -> `CombatMusicManager.EnemyTargetChanged`: record
   `TargetedPlayerStates.len()`, `CurrentThreatValue`, and `TimeOfNewCombatAction` immediately before and after the call.
2. Verify `HitRegionHelper.GetHitRegionFromBoneName` resolves the Bullymong's head/body bone names to the matching
   `BodyHitRegionDefinition` during `WillowPawn.Died` and `PlayDying`.
3. Verify `WillowAIPawn.SetVehicleRBActorEnabled(false)` and `PrimitiveComponent.AddImpulse` run without error on death.
4. Allocate a fresh `PlayerSkillTree` before `Initialize` runs (or observe `AllSkillsOfType` during early initialization)
   and confirm 0 iterations / `None` output for all `ESkillType` values including `Proficiency`.
