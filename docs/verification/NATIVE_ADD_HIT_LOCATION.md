# `WillowAIPawn.AddHitLocation` and `WillowAIPawn.TakeDamage` post-kill tail (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-ADD-HIT-LOCATION`, analyst only (placeholder decision
`2026-12-05-NNN-native-add-hit-location.md`).

- **Scope.** Link 3 (`kill_enemy`, `hit:0:9999::Bullet`) cleared `TryFullBodyGib` cleanly and hit one remaining
  unbound native near the end of `WillowAIPawn.TakeDamage`: `WillowGame.WillowAIPawn.AddHitLocation(vector)`. Link 14
  (`bleed_out_respawn`, `bleed:50`) cleared re-entrant `Actor.Destroy` cleanly and hit
  `WillowGame.PlayerSkillTree.GetActionSkill()` on Maya's uninitialized `PlayerSkillTree` during respawn. This note
  records:
  1. `WillowAIPawn.AddHitLocation(vector)` (and its companion body-chain helper `WillowAIPawn.GetHitLocationBody`);
  2. the post-kill tail audit of `WillowAIPawn.TakeDamage` (including `WillowAIPawn.PlayHardFlinch` early-exit gates);
  3. `PlayerSkillTree.GetActionSkill()` on an uninitialized tree and the remaining Link 14 respawn tail audit (including
     `AIComponent.ForceRemoveTarget(Actor)` reached by `WillowPawn.ClearEnemyTargetQueues` at the end of
     `WillowPlayerPawn.ResurrectAtLocation`).
- **Method.** Local read-only headless Ghidra 12.1.4 readings of `AWillowAIPawn::execAddHitLocation`,
  `AWillowAIPawn::execGetHitLocationBody`, `AWillowAIPawn::execPlayHardFlinch`, `UPlayerSkillTree::execGetActionSkill`
  (and `UPlayerSkillTree::GetActionSkill`), and `UAIComponent::execForceRemoveTarget` (with `FindTargetInfo`,
  `GetParentComponent`, and `AIComponent` / `WillowAIComponent` `OnTargetRemoved`) in `Borderlands2.exe` under
  `tools/ue_lock.ps1`, paired with cooked class and struct layouts (`WillowGame.WillowAIPawn`,
  `WillowGame.WillowAIPawn.DamageLocationData`, `WillowGame.BodyClassDefinition`, `WillowGame.PlayerSkillTree`,
  `GearboxFramework.AIComponent`, `GearboxFramework.MindTargetInfo`) via `tools/ghidra/class_layout.py` and read-only
  UnrealScript inspection of `WillowGame.upk` (`WillowAIPawn.TakeDamage`, `WillowAIPawn.DamageCanCauseHardFlinch`,
  `WillowAIPawn.ReplicatedEvent`, `WillowMind.PawnDied`, `WillowPlayerController.ResetActionSkill`,
  `WillowPlayerController.ResetSkillCooldown`, `SkillEffectManager.DeactivateSkill`,
  `WillowPlayerPawn.ResurrectPlayer`, `WillowPlayerPawn.ResurrectAtLocation`, `WillowPawn.GoFromInjuredToHealthy`,
  `WillowPawn.ClearEnemyTargetQueues`) via `research/script_disasm.py`. All raw analysis files stay under ignored
  `local/analysis/add_hit_loc/`.
- **Clean room.** Docs only; zero production code edits. Own-words behavioral descriptions only: no decompiler output,
  pseudocode, addresses, offsets, storage widths, alignment, listing structure, or pasted script bodies appear here.
- **Verification status.** No real-game session was run. **Every rule in this note is UNVERIFIED in the running game.**

---

## 1. `WillowGame.WillowAIPawn.AddHitLocation(vector HitLocation)` and `GetHitLocationBody()` (UNVERIFIED)

### 1.1 Exact read behavior

- **Signature:** `native function AddHitLocation(vector HitLocation)` on `WillowGame.WillowAIPawn` (void return).
- **Root body-class walk (shared with `WillowAIPawn.GetHitLocationBody()`):**
  1. Reads `WillowPawn.BodyClass` (`BodyClassDefinition`).
  2. If `BodyClass` is non-`None`, follows `BodyClassDefinition.AnimationParentBody` repeatedly until an ancestor has
     `AnimationParentBody == None`, selecting that root `BodyClassDefinition`.
  3. Notably, neither `AddHitLocation` nor `GetHitLocationBody` checks `BodyClassDefinition.bUseDamageLocationParent` —
     both walk `AnimationParentBody` unconditionally to the root ancestor.
- **Guards (any failing condition returns immediately with zero writes):**
  1. A live game world (`WorldInfo`) must be present.
  2. The resolved root `BodyClassDefinition` must be non-`None`.
  3. `rootBody.bShowDamageLocations` must be `true`.
- **Throttle and writes:**
  1. Reads the current world time `now = WorldInfo.TimeSeconds`.
  2. Compares `now - self.DamageLocationInfo.Time` against `rootBody.DamageLocationTime`:
     - If `now - self.DamageLocationInfo.Time >= rootBody.DamageLocationTime` (strictly:
       `rootBody.DamageLocationTime <= now - self.DamageLocationInfo.Time`):
       - Writes `self.DamageLocationInfo.Location = HitLocation - self.Location` (component-wise `X`, `Y`, `Z` — stored
         as a pawn-local offset relative to `Actor.Location`).
       - Sets `self.bNetDirty = true`.
       - Writes `self.DamageLocationInfo.Time = now`.
     - Otherwise: returns with zero writes.

**Cooked struct verification (`WillowGame.upk`):**

- `WillowAIPawn.DamageLocationInfo` is of struct type `WillowAIPawn.DamageLocationData`, declaring two fields:
  - `Time` (`FloatProperty`) — also updated with `WorldInfo.TimeSeconds` on clients in `WillowAIPawn.ReplicatedEvent`
    when `VarName == 'DamageLocationInfo'`.
  - `Location` (`Object.Vector`).
- `BodyClassDefinition` declares `AnimationParentBody` (`ObjectProperty` of `BodyClassDefinition`),
  `bShowDamageLocations` (`BoolProperty`), and `DamageLocationTime` (`FloatProperty`).

### 1.2 `ParityMode::Off` contract (for `crates/ow-combat/src/l3_death_tail.rs`)

Match `l3_death_tail.rs`'s existing load-free residency and cycle-guard conventions:

1. Validate `this` (`WillowAIPawn`) is resident (`require_resident`), and unpack the single `HitLocation` vector
   argument (`X`, `Y`, `Z` finite floats).
2. Read `WillowPawn.BodyClass`. If `None`, return `Ok(Value::None)` with zero writes.
3. Walk `BodyClassDefinition.AnimationParentBody` to the root ancestor with a visited-set / `BODY_CHAIN_LIMIT` cycle
   guard (returning `VmError::Script` on a cycle or depth overflow, and refusing write-free with typed `NotRead` if any
   visited `BodyClassDefinition` along the chain is an unloaded store handle).
4. Read `bShowDamageLocations` on the root `BodyClassDefinition`. If `false`, return `Ok(Value::None)` with zero
   writes.
5. Read `WorldInfo` from the receiver (`Actor.WorldInfo`); if `None`, return `Ok(Value::None)` with zero writes. Require
   `WorldInfo` to be resident (`NotRead` if unloaded) and read `WorldInfo.TimeSeconds` (`now`).
6. Read `rootBody.DamageLocationTime`, `self.DamageLocationInfo.Time`, and `self.Location`.
7. If `now - self.DamageLocationInfo.Time >= rootBody.DamageLocationTime`:
   - Write `self.DamageLocationInfo.Location = (HitLocation.X - Location.X, HitLocation.Y - Location.Y, HitLocation.Z - Location.Z)`.
   - Write `self.DamageLocationInfo.Time = now`.
   - Write `self.bNetDirty = true`.
8. Return `Ok(Value::None)`.

**No Hub ruling needed:** pure reflected state, zero presentation or engine-layer dependencies.

---

## 2. Audit of `WillowAIPawn.TakeDamage` after `AddHitLocation` on a lethal kill (UNVERIFIED)

In cooked `WillowGame.upk`, after `WillowPawn.TakeDamage(...)` (which runs `Died` -> `WillowMind.PawnDied` ->
`WillowMind.Destroy()` on a lethal kill), `WillowAIPawn.TakeDamage` executes the following sequence when
`Damage > 0.0` and `DType != 6`:

1. `StartCringe(DType, bIsStatusEffect)` — already bound in `crates/ow-combat/src/hit.rs`.
2. **`WillowAIPawn.AddHitLocation(HitLocation)`** — covered by §1 above.
3. `GetHitRegionForTakenDamage(InstigatedBy, HitInfo)` — already bound in `crates/ow-combat/src/hit.rs`.
4. `WillowAIPawn.CheckInjured(HitLocation, HitRegion, bIsStatusEffect, InstigatedBy)` — already bound in
   `crates/ow-combat/src/l3_death_tail.rs` (exits immediately with zero writes when `bDeleteMe || bIsDead`).
5. **`WillowAIPawn.PlayHardFlinch(HitLocation, HitRegion, InstigatedBy)`** — reached only if
   `DmgDef != None && DmgDef.bCauseHardFlinch && (Damage / GetMaxHealth()) > DmgDef.HardFlinchPercent &&
   DamageCanCauseHardFlinch()` (where `DamageCanCauseHardFlinch` walks `BodyClass` via `bInjuredUseParent` /
   `AnimationParentBody` and returns `!bOnlyHardFlinchWhenInjured`). Currently **unbound** in `crates/ow-combat/`.
6. `if (MyWillowMind != None) MyWillowMind.NotifyAttackedBy(Attacker, true)` — **not reached on a lethal kill**,
   because `WillowPawn.TakeDamage` -> `Died` -> `PawnDied` already destroyed `MyWillowMind` (destroyed actor references
   evaluate as `None` in UnrealScript).

### 2.1 `WillowGame.WillowAIPawn.PlayHardFlinch(vector HitLocation, BodyHitRegionDefinition HitRegion, Controller InstigatedBy)` — early-exit gates (UNVERIFIED)

So a lethal hit from any damage type with `bCauseHardFlinch == true` cannot hit an unbound native right after
`CheckInjured`, we also read `AWillowAIPawn::execPlayHardFlinch`:

- **Early-exit gates (in exact order; any hit returns immediately with zero writes):**
  1. `BodyClass == None` (`WillowPawn.BodyClass`) -> return.
  2. `SMComponent == None` (`GearboxPawn.SMComponent`, type `SpecialMoveComponent`, on the receiver pawn itself) ->
     return.
  3. `MyWillowMind == None` (`WillowAIPawn.MyWillowMind`) -> return.
  4. `MyWillowMind.AIComponent == None` (`GearboxMind.AIComponent`) -> return.
  5. `IsDead()` (`bDeleteMe || bIsDead`) -> return.
  6. Friendly-fire / allegiance check against `InstigatedBy` (via `ITargetable`) -> return when blocked.
  7. `MyWillowMind.AIComponent` hard-flinch / hold gate -> return when blocked.
  8. Active special-move / AI-class hard-flinch allow check (via `SMComponent`) -> return when disallowed.
- **Live flinch body (when all gates pass):** resolves the hit-flinch body via `bInjuredUseParent` /
  `AnimationParentBody`, picks a random animation from `AIClass` override or `BodyClass` directional/crit/generic
  hard-flinch animation arrays (using `rand()`), plays it on `GearboxPawn.SMComponent`, and registers
  `'HardFlinchFinished'` when duration > 0.
- **`ParityMode::Off` contract (in `crates/ow-combat/src/l3_death_tail.rs`):**
  - Bind `WillowGame.WillowAIPawn.PlayHardFlinch`: check `BodyClass == None`, `SMComponent == None`
    (`GearboxPawn.SMComponent` on the receiver pawn), `MyWillowMind == None`, `MyWillowMind.AIComponent == None`
    (`GearboxMind.AIComponent`), and `bDeleteMe || bIsDead` (requiring `this` and any inspected `MyWillowMind` to be
    resident); if any early-exit gate triggers (always true on a lethal kill), return `Ok(Value::None)` with zero
    writes. Otherwise refuse cleanly with typed `NotRead`
    (`"WillowAIPawn.PlayHardFlinch: live hard-flinch animation selection and special move"`).

---

## 3. `PlayerSkillTree.GetActionSkill()` on an uninitialized tree and Link 14 respawn tail audit (UNVERIFIED)

### 3.1 `WillowGame.PlayerSkillTree.GetActionSkill()` (exact read behavior)

- **Signature:** `native function SkillDefinition GetActionSkill()` on `WillowGame.PlayerSkillTree`.
- **Call site in Link 14 (`bleed_out_respawn`, `bleed:50`):** `WillowPlayerController.ResetActionSkill()` calls
  `ResetSkillCooldown()`, then invokes
  `WillowGameInfo(WorldInfo.Game).GetSkillManager().DeactivateSkill(Self, PlayerSkillTree.GetActionSkill())`.
- **Exact read behavior (`UPlayerSkillTree::GetActionSkill`):**
  1. Reads `FirstSkillTypeIndex[SKILL_TYPE_Action (1)]` (`IntProperty` index into `Skills`).
  2. Bounds-checks `0 <= idx && idx < Skills.Num()`.
  3. If in bounds, returns `Skills[idx].Definition` (the `SkillDefinition` pointer of that entry).
  4. Otherwise (including on any uninitialized `PlayerSkillTree`, where `Skills` is empty so `Skills.Num() == 0`,
     regardless of whether `FirstSkillTypeIndex[1]` is `0` or `-1`), returns **`None`** immediately with **zero
     writes**.
- **`ParityMode::Off` contract (for `crates/ow-skills/src/tree.rs`):**
  - Match the uninitialized-tree rule already settled for `AllSkillsOfType`, `AllSkills`, and `HasTrainedASkillOfType`
    (`NATIVE_L3_L5_TAIL.md` §5): when `this` is a resident `PlayerSkillTree` that has no entry in `ow_skills::tree::Trees`
    (never initialized, `bInitialized == false` and empty `Skills`), return `Ok(Value::Object(None))` immediately with
    zero writes and zero loads instead of `NotYet { NotRead }`.
  - When `this` is initialized in `Trees`, keep the existing `SkillTree::action_skill` behavior unchanged.
  - Following `GetActionSkill()` returning `None`, `SkillEffectManager.DeactivateSkill(Self, None)` is pure UnrealScript
    that loops `ActiveSkills` and exits cleanly with no native calls needed.

### 3.2 Remaining Link 14 (`bleed:50`) respawn tail audit (`AIComponent.ForceRemoveTarget`)

Auditing `WillowPlayerPawn.ResurrectPlayer` -> `WillowPlayerPawn.ResurrectAtLocation` ->
`WillowPawn.GoFromInjuredToHealthy` -> `WillowPlayerPawn.NotifyTeleported` -> `WillowPawn.ClearEnemyTargetQueues`
after `GetActionSkill()`:

- Already covered in `NATIVE_L14_BLEED_OUT_RESPAWN.md` / existing crates: `ResetSkillCooldown` (`IsResourcePoolValid` +
  `ResourcePool.SetCurrentValue`), `WillowGameInfo.ResetAI`, `WillowPlayerController.NoFailSetPawnLocation`,
  `Actor.SetLocation`, `Actor.SetRotation`, `Actor.SetPhysics`, `Pawn.SetAnchor` (`NATIVE_L14_BLEED_OUT_RESPAWN.md`
  §2.7), `WillowPlayerController.UpdateInputContext`, `WillowPlayerController.SetBehindView`, and
  `WillowPlayerPawn.ForceNetRelevant` (pure UnrealScript).
- **One remaining unbound native at the very end of `WillowPlayerPawn.ResurrectAtLocation`:**
  `WillowPawn.ClearEnemyTargetQueues()` iterates all live `WillowMind` actors (`DynamicActors(WillowMind)`) and calls
  **`GearboxFramework.AIComponent.ForceRemoveTarget(Actor Target)`** on each mind's `AIComponent` (which is reachable
  in Link 14 whenever the skag's `WillowMind` is still alive during Maya's respawn).
- **Exact read behavior (`UAIComponent::ForceRemoveTarget(Actor Target)`, shared unchanged by `WillowAIComponent`):**
  1. Calls `GetParentComponent()` (for an AI component owned by a child AI linked to a parent AI; `None` on standalone
     `WillowMind` instances); if non-`None`, recurses `ForceRemoveTarget(Target)` on the parent component first.
  2. Searches `this.Targets` (`ArrayProperty` of `GearboxFramework.MindTargetInfo`) in order for the first non-`None`
     entry whose `MindTargetInfo.Target == Target` (`FindTargetInfo(Target, bRecurseParent = false)`).
  3. **Exact no-op condition:** if `Target == None`, or `this.Targets` is empty, or no entry in `this.Targets` has
     `MindTargetInfo.Target == Target` -> returns immediately with **zero writes**.
  4. When a matching `MindTargetInfo` entry IS found:
     - Invokes `OnTargetRemoved(Info)` (no-op on base `AIComponent`; on `WillowAIComponent`, transfers target/threat
       state to a vehicle/driver/summon owner only when `Info` is a `WillowMindTargetInfo` whose target is a vehicle,
       mounted occupant, or owned minion — exact no-op when the target is an unmounted `WillowPlayerPawn` with no
       vehicle/owner transfer target);
     - Removes `Info` from `this.Targets`;
     - Returns `Info` to `GearboxGlobals.TheAIFactory`'s `MindTargetInfo` pool if `TheAIFactory` is present.
- **`ParityMode::Off` contract (`GearboxFramework.AIComponent.ForceRemoveTarget`):**
  - Validate `this` is resident. If `Target == None`, return `Ok(Value::None)` immediately.
  - Check `this.Targets` (requiring resident `MindTargetInfo` entries):
    - If `this.Targets` is empty or contains no entry with `MindTargetInfo.Target == Target`: exact no-op returning
      `Ok(Value::None)` with zero writes.
    - If a matching entry exists and `this` is a standalone AI component (no parent AI component) whose removed target
      is an unmounted `WillowPlayerPawn` (no vehicle/summon owner transfer) and `TheAIFactory` is absent: remove the
      matching entry from `this.Targets` and return `Ok(Value::None)` (otherwise refuse with typed `NotRead` for parent
      component delegation, vehicle/minion threat transfer, or `TheAIFactory` pooling).

---

## 4. Synthetic test plan for the implementer (AGENTS.md rule 9)

All tests use invented synthetic classes and objects, zero game payloads:

1. **`WillowAIPawn.AddHitLocation`:**
   - `BodyClass == None` or root `BodyClass.bShowDamageLocations == false` or `WorldInfo == None` -> exact no-op
     (`DamageLocationInfo` and `bNetDirty` unchanged).
   - `BodyClass` chains through `AnimationParentBody` (even with `bUseDamageLocationParent == false`) to a root whose
     `bShowDamageLocations == true` and `DamageLocationTime == 0.5`:
     - First hit at `WorldInfo.TimeSeconds = 1.0`, `Location = (10, 20, 30)`, `HitLocation = (15, 18, 42)` with initial
       `DamageLocationInfo.Time = 0.0` -> writes `DamageLocationInfo.Location = (5, -2, 12)`,
       `DamageLocationInfo.Time = 1.0`, and `bNetDirty = true`.
     - Second hit at `WorldInfo.TimeSeconds = 1.2` (`1.2 - 1.0 < 0.5`) -> throttled no-op (`DamageLocationInfo` and
       `bNetDirty` unchanged).
     - Third hit at `WorldInfo.TimeSeconds = 1.5` (`1.5 - 1.0 >= 0.5`) -> updates `DamageLocationInfo.Location`,
       `DamageLocationInfo.Time = 1.5`, and sets `bNetDirty = true`.
   - Cyclic `AnimationParentBody` -> returns `VmError::Script`; unloaded `BodyClass` or `AnimationParentBody` -> returns
     typed `NotRead` with zero writes.
2. **`WillowAIPawn.PlayHardFlinch`:**
   - Dead pawn (`bIsDead == true` or `bDeleteMe == true`), or `BodyClass == None`, or `SMComponent == None`
     (`GearboxPawn.SMComponent`), or `MyWillowMind == None`, or `MyWillowMind.AIComponent == None` -> exact no-op
     returning `Ok(Value::None)`.
   - Live pawn with all five present -> refuses with typed `NotRead` and zero writes.
3. **`PlayerSkillTree.GetActionSkill()` on uninitialized tree:**
   - Resident `PlayerSkillTree` never registered in `ow_skills::tree::Trees` (`bInitialized == false`, empty `Skills`)
     -> returns `Ok(Value::Object(None))` with zero writes and zero loads.
   - Initialized `PlayerSkillTree` -> keeps returning its configured action `SkillDefinition`.
4. **`AIComponent.ForceRemoveTarget(Actor)`:**
   - `Target == None` or empty `Targets` or `Targets` containing only other actors -> exact no-op.
   - `Targets` containing a `MindTargetInfo` whose `Target` matches an unmounted `WillowPlayerPawn` (no parent AI, no
     `TheAIFactory`) -> removes that entry from `Targets`.

---

## 5. Real-game `bl-sdk` live-check plan (not run yet)

Follow `docs/verification/REALGAME_GROUND_TRUTH.md` (back up saves first, restore byte-identical saves/config/SDK
settings afterwards, run only in an explicit maintainer-approved real-game session):

1. Shoot an AI pawn whose root `BodyClassDefinition.bShowDamageLocations` is `true` and read `DamageLocationInfo.Time`
   and `DamageLocationInfo.Location` immediately before and after `TakeDamage`: verify `DamageLocationInfo.Location`
   equals `HitLocation - Pawn.Location` and `DamageLocationInfo.Time` updates to `WorldInfo.TimeSeconds` only when the
   elapsed interval is at least `DamageLocationTime`.
2. Kill a baby skag (`WillowAIPawn`) with lethal bullet damage and confirm `WillowAIPawn.TakeDamage` finishes cleanly
   after `AddHitLocation` -> `CheckInjured` without triggering `PlayHardFlinch` or `NotifyAttackedBy`.
3. Call `GetActionSkill()` on a newly constructed, uninitialized `PlayerSkillTree` and confirm it returns `None`; during
   Maya's FFYL bleed-out respawn with a live skag nearby, confirm `ClearEnemyTargetQueues` -> `ForceRemoveTarget(Maya)`
   removes Maya from the skag's `AIComponent.Targets`.
