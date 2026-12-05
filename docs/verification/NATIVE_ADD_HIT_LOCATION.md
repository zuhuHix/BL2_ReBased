# `WillowAIPawn.AddHitLocation` and `WillowAIPawn.TakeDamage` post-kill tail (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-ADD-HIT-LOCATION`, analyst only (decision
`2026-12-05-32`).

- **Scope.** Exploratory probe runs for Link 3 (`kill_enemy`, `hit:0:9999::Bullet`) cleared `TryFullBodyGib` and hit
  `WillowGame.WillowAIPawn.AddHitLocation(vector)` near the end of `WillowAIPawn.TakeDamage`. Link 14
  (`bleed_out_respawn`, `bleed:50`) cleared re-entrant `Actor.Destroy` and hit
  `WillowGame.PlayerSkillTree.GetActionSkill()` on Maya's uninitialized `PlayerSkillTree` during respawn. This note
  records:
  1. `WillowAIPawn.AddHitLocation(vector)` (and its companion body-chain helper `WillowAIPawn.GetHitLocationBody`);
  2. the post-kill tail audit of `WillowAIPawn.TakeDamage` (including `WillowAIPawn.PlayHardFlinch` early-exit gates);
  3. `PlayerSkillTree.GetActionSkill()` on an uninitialized tree and the remaining Link 14 respawn tail audit (including
     `AIComponent.ForceRemoveTarget(Actor)`, which already has a partial binding on `origin/main` in
     `crates/ow-combat/src/l13_injured_tail.rs` from PR `#881`, decision `2026-12-05-08`).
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

### 1.1 Observable native behavior

- **Signature:** `native function AddHitLocation(vector HitLocation)` on `WillowGame.WillowAIPawn` (no return value).
- **Root body-class resolution (shared with `WillowAIPawn.GetHitLocationBody()`):** Starting from
  `WillowPawn.BodyClass`, whenever a `BodyClassDefinition` is present, native follows
  `BodyClassDefinition.AnimationParentBody` repeatedly until an ancestor has no `AnimationParentBody`, yielding that
  root `BodyClassDefinition`. Neither `AddHitLocation` nor `GetHitLocationBody` consults
  `BodyClassDefinition.bUseDamageLocationParent` — both unconditionally resolve the root along `AnimationParentBody`.
- **Eligibility preconditions:** The call has no side effects unless a live `WorldInfo` exists, the resolved root
  `BodyClassDefinition` is non-`None`, and `bShowDamageLocations` is true on that root definition.
- **Throttle and state update order:** Comparing elapsed time against the root definition's cooldown
  (`WorldInfo.TimeSeconds - DamageLocationInfo.Time >= rootBody.DamageLocationTime`), the call updates nothing when the
  elapsed interval is strictly less than `DamageLocationTime`. Whenever the elapsed interval meets or exceeds
  `DamageLocationTime`, native performs three mutations in this order:
  1. stores the pawn-local hit offset `HitLocation - Actor.Location` (component-wise `X`, `Y`, `Z`) in
     `DamageLocationInfo.Location`;
  2. sets `Actor.bNetDirty` to `true`;
  3. stores `WorldInfo.TimeSeconds` in `DamageLocationInfo.Time`.

**Cooked struct verification (`WillowGame.upk`):**

- `WillowAIPawn.DamageLocationInfo` has struct type `WillowAIPawn.DamageLocationData`, declaring two fields:
  - `Time` (float) — also updated with `WorldInfo.TimeSeconds` on clients in `WillowAIPawn.ReplicatedEvent` when
    `VarName` is `'DamageLocationInfo'`.
  - `Location` (`Core.Object.Vector`).
- `BodyClassDefinition` declares `AnimationParentBody` (`BodyClassDefinition` reference), `bShowDamageLocations`
  (boolean), and `DamageLocationTime` (float).

### 1.2 Proposed `ParityMode::Off` contract (`crates/ow-combat/src/l3_death_tail.rs`)

Following `l3_death_tail.rs`'s existing load-free residency and cycle-guard conventions:

- Require the `WillowAIPawn` receiver to be resident (`NotRead` if unloaded) and validate the single `HitLocation`
  vector argument (finite `X`, `Y`, `Z` floats).
- Read `WillowPawn.BodyClass`; when absent, return cleanly with zero writes. Otherwise traverse
  `BodyClassDefinition.AnimationParentBody` to the root ancestor using a visited-set / `BODY_CHAIN_LIMIT` cycle guard
  (failing with `VmError::Script` on cycles or depth overflow, and refusing write-free with typed `NotRead` if any
  visited `BodyClassDefinition` is an unloaded handle).
- When `bShowDamageLocations` on the root `BodyClassDefinition` is false, or when `Actor.WorldInfo` is absent, return
  cleanly with zero writes. When `WorldInfo` is present, require it to be resident (`NotRead` if unloaded) and read
  `WorldInfo.TimeSeconds`, `rootBody.DamageLocationTime`, `DamageLocationInfo.Time`, and `Actor.Location`.
- When `WorldInfo.TimeSeconds - DamageLocationInfo.Time >= rootBody.DamageLocationTime`, preflight all three writes
  before mutating anything and commit them atomically in native order: first `DamageLocationInfo.Location` set to
  `HitLocation - Actor.Location`, next `Actor.bNetDirty` set to `true`, and finally `DamageLocationInfo.Time` set to
  `WorldInfo.TimeSeconds`. (Because all three mutations are local property updates on the same receiver with no script
  callbacks between them, committing atomically after preflight is observationally identical while preserving native
  write order.)
- **No Hub ruling needed:** pure reflected state with zero presentation or engine-layer dependencies.

---

## 2. Audit of `WillowAIPawn.TakeDamage` after `AddHitLocation` on a lethal kill (UNVERIFIED)

In cooked `WillowGame.upk`, after `WillowPawn.TakeDamage` completes (which runs `Died` -> `WillowMind.PawnDied` ->
`WillowMind.Destroy()` on a lethal kill), `WillowAIPawn.TakeDamage` proceeds through the following post-damage tail
whenever `Damage` is strictly positive and `DType` is not `6`:

- `StartCringe` — already bound in `crates/ow-combat/src/hit.rs`.
- **`WillowAIPawn.AddHitLocation`** — specified in §1 above.
- `GetHitRegionForTakenDamage` — already bound in `crates/ow-combat/src/hit.rs`.
- `WillowAIPawn.CheckInjured` — already bound in `crates/ow-combat/src/l3_death_tail.rs` (returns immediately with zero
  writes when `bDeleteMe` or `bIsDead` is true).
- **`WillowAIPawn.PlayHardFlinch`** — reached only when a damage definition is present with `bCauseHardFlinch` enabled,
  the damage ratio `Damage / GetMaxHealth()` strictly exceeds `HardFlinchPercent`, and `DamageCanCauseHardFlinch()`
  returns true (walking `BodyClass` via `bInjuredUseParent` / `AnimationParentBody` and requiring
  `bOnlyHardFlinchWhenInjured` to be false). Currently unbound in `crates/ow-combat/`.
- `MyWillowMind.NotifyAttackedBy` — skipped on a lethal kill when `MyWillowMind` is absent or already destroyed
  (destroyed actor references evaluate as `None` in UnrealScript).

### 2.1 `WillowGame.WillowAIPawn.PlayHardFlinch` — early-exit gates (UNVERIFIED)

- **Signature:** `native function PlayHardFlinch(vector HitLocation, BodyHitRegionDefinition HitRegion, Controller InstigatedBy)`.
- **Early-exit gates (ordered):** Before allegiance, AI hold, or special-move checks, the native evaluates five exit
  conditions in order and returns immediately with zero writes as soon as it encounters any of them: first,
  `WillowPawn.BodyClass` is absent; second, `GearboxPawn.SMComponent` (the `SpecialMoveComponent` on the receiver pawn
  itself) is absent; third, `WillowAIPawn.MyWillowMind` is absent; fourth, `GearboxMind.AIComponent` on `MyWillowMind`
  is absent; and fifth, the pawn is dead (`bDeleteMe` or `bIsDead` is true). Following those five gates, native also
  returns without side effects if friendly-fire / allegiance checks against `InstigatedBy` block the flinch, if
  `MyWillowMind.AIComponent` holds disallow hard flinching, or if the active special-move / AI-class policy disallows
  it.
- **Live flinch body (when all gates pass):** Resolves the hit-flinch body via `bInjuredUseParent` /
  `AnimationParentBody`, selects a random animation from `AIClass` overrides or `BodyClass` directional/critical/generic
  hard-flinch animation arrays, plays it on `GearboxPawn.SMComponent`, and registers `'HardFlinchFinished'` when the
  duration is positive.
- **Proposed `ParityMode::Off` contract (`crates/ow-combat/src/l3_death_tail.rs`):** Require the pawn receiver (and
  `MyWillowMind` whenever inspected) to be resident. Return cleanly with zero writes whenever any of the five
  early-exit gates triggers (missing `BodyClass`, missing pawn `SMComponent`, missing `MyWillowMind`, missing
  `MyWillowMind.AIComponent`, or `bDeleteMe` / `bIsDead` true — which always holds on a lethal kill). When all five
  gates pass on a living pawn, refuse cleanly with typed `NotRead` (`"WillowAIPawn.PlayHardFlinch: live hard-flinch
  animation selection and special move"`) and zero writes.

---

## 3. `PlayerSkillTree.GetActionSkill()` on an uninitialized tree and Link 14 respawn tail audit (UNVERIFIED)

### 3.1 `WillowGame.PlayerSkillTree.GetActionSkill()`

- **Signature:** `native function SkillDefinition GetActionSkill()` on `WillowGame.PlayerSkillTree`.
- **Call site in Link 14 (`bleed_out_respawn`, `bleed:50`):** `WillowPlayerController.ResetActionSkill()` calls
  `ResetSkillCooldown()` and then passes `PlayerSkillTree.GetActionSkill()` to `SkillEffectManager.DeactivateSkill`.
- **Observable native behavior (`UPlayerSkillTree::GetActionSkill`):** Looks up the action-skill slot index from
  `FirstSkillTypeIndex[SKILL_TYPE_Action (1)]` and checks whether that index is non-negative and strictly less than
  `Skills.Num()`. When in bounds, it returns that entry's `SkillDefinition`; otherwise — including on any uninitialized
  `PlayerSkillTree` whose `Skills` array is empty, regardless of whether `FirstSkillTypeIndex[1]` holds `0` or `-1` — it
  returns a null `SkillDefinition` object reference (`Value::Object(None)`) immediately with zero writes.
- **Proposed `ParityMode::Off` contract (`crates/ow-skills/src/tree.rs`):** Align with the uninitialized-tree rule
  recorded for `AllSkillsOfType`, `AllSkills`, and `HasTrainedASkillOfType` (`NATIVE_L3_L5_TAIL.md` §3): when the
  resident `PlayerSkillTree` has never been initialized in `ow_skills::tree::Trees` (`bInitialized` is false and
  `Skills` is empty), return a null `SkillDefinition` object reference (`Value::Object(None)`) immediately with zero
  writes and zero loads rather than refusing with typed `NotRead`. Keep existing `SkillTree::action_skill` behavior
  unchanged on initialized trees. Once `GetActionSkill()` returns a null `SkillDefinition` object reference,
  `SkillEffectManager.DeactivateSkill` runs pure UnrealScript over `ActiveSkills` and completes cleanly.

### 3.2 Remaining Link 14 (`bleed:50`) respawn tail audit (`AIComponent.ForceRemoveTarget`)

Auditing `WillowPlayerPawn.ResurrectPlayer` -> `WillowPlayerPawn.ResurrectAtLocation` ->
`WillowPawn.GoFromInjuredToHealthy` -> `WillowPlayerPawn.NotifyTeleported` -> `WillowPawn.ClearEnemyTargetQueues`
after `GetActionSkill()`:

- `WillowPawn.ClearEnemyTargetQueues()` iterates live `WillowMind` actors (`DynamicActors(WillowMind)`) and invokes
  `GearboxFramework.AIComponent.ForceRemoveTarget(Actor Target)` on each mind's `AIComponent` (reachable in Link 14
  whenever an enemy `WillowMind` is alive during Maya's respawn).
- **Existing binding on `origin/main` (PR `#881`, decision `2026-12-05-08`):** `GearboxFramework.AIComponent.ForceRemoveTarget`
  is **already bound** in `crates/ow-combat/src/l13_injured_tail.rs` (referencing `NATIVE_AI_MELEE.md`). On
  `origin/main`, that handler already validates the receiver, `Target`, `CurrentTarget`, and `Targets`, returns cleanly
  with zero writes when `Target` is `None` or neither `CurrentTarget` nor any `Targets` entry matches `Target`, and
  deliberately refuses with typed `NotRead` (`TargetRemoved` and `Target_Lost` target-drop teardown) whenever
  `CurrentTarget` or a `Targets` entry matches `Target`.
- **Observable native behavior (`UAIComponent::ForceRemoveTarget(Actor Target)`, shared unchanged by `WillowAIComponent`):**
  - First checks `GetParentComponent()` (used when a child AI component is linked to a parent AI component; absent on
    standalone `WillowMind` instances); when a parent component exists, it delegates `ForceRemoveTarget(Target)` to the
    parent **before** searching locally (so the parent can still have work even when the child has no local match).
  - Then searches its own `Targets` (`MindTargetInfo` array) in order for the first non-`None` entry whose `Target`
    matches the argument (`FindTargetInfo` without parent recursion). On a standalone component with no parent (or for
    the local half after parent delegation), when `Target` is `None`, `Targets` is empty, or no entry matches, the local
    search performs no writes.
  - When a matching `MindTargetInfo` entry exists, native runs `OnTargetRemoved(Info)` (a no-op on base `AIComponent`;
    on `WillowAIComponent`, transfers target/threat state to a vehicle, mounted occupant, or summon owner only when
    applicable, and does nothing for an unmounted `WillowPlayerPawn` with no vehicle or owner transfer), removes `Info`
    from `Targets`, and returns `Info` to `GearboxGlobals.TheAIFactory`'s `MindTargetInfo` pool when `TheAIFactory` is
    present.
- **Reconciled `ParityMode::Off` contract (`crates/ow-combat/src/l13_injured_tail.rs`):**
  - **Parent delegation takes precedence over local no-match:** check `GetParentComponent()` first. Whenever a parent AI
    component is present, **refuse with typed `NotRead` and zero writes before evaluating any local no-match no-op**
    (even when the child's `CurrentTarget` does not match and its `Targets` has no match, because native delegates to
    the parent first and the parent may still have work).
  - Only on a **standalone** AI component (no parent component):
    - Preserve the write-free no-op when `Target` is `None`, or when neither `CurrentTarget` nor any `Targets` entry
      matches `Target`.
    - **Retain typed `NotRead`** with zero writes for:
      - active-target (`CurrentTarget` matching `Target`) teardown (`TargetRemoved` / `Target_Lost` reconciliation with
        `NATIVE_AI_MELEE.md` remains unread here — including when no `Targets` entry matches),
      - vehicle/occupant/minion threat transfer in `WillowAIComponent::OnTargetRemoved`, and
      - `GearboxGlobals.TheAIFactory` pooling when present.
    - Only when `CurrentTarget` does **not** match `Target`, `TheAIFactory` is absent, and a matching `MindTargetInfo`
      entry in `Targets` refers to an unmounted `WillowPlayerPawn` (no vehicle/minion transfer) may the follow-up
      implementation remove that matching entry from `Targets` cleanly.

---

## 4. Synthetic test plan for the implementer (`AGENTS.md` rule 9)

All tests use invented synthetic classes and objects, zero game payloads:

1. **`WillowAIPawn.AddHitLocation`:**
   - Absent `BodyClass`, root `BodyClass.bShowDamageLocations` false, or absent `WorldInfo` -> exact no-op
     (`DamageLocationInfo` and `bNetDirty` unchanged).
   - `BodyClass` chaining through `AnimationParentBody` (even with `bUseDamageLocationParent` false) to a root with
     `bShowDamageLocations` true and `DamageLocationTime = 0.5`:
     - First hit at `WorldInfo.TimeSeconds = 1.0`, `Location = (10, 20, 30)`, `HitLocation = (15, 18, 42)` with initial
       `DamageLocationInfo.Time = 0.0` writes `DamageLocationInfo.Location = (5, -2, 12)`, `bNetDirty = true`, and
       `DamageLocationInfo.Time = 1.0`.
     - Second hit at `WorldInfo.TimeSeconds = 1.2` (`1.2 - 1.0 < 0.5`) is throttled with zero writes.
     - Third hit at `WorldInfo.TimeSeconds = 1.5` (`1.5 - 1.0 >= 0.5`) updates `DamageLocationInfo.Location`, sets
       `bNetDirty = true`, and updates `DamageLocationInfo.Time = 1.5`.
   - Cyclic `AnimationParentBody` returns `VmError::Script`; unloaded `BodyClass` or `AnimationParentBody` refuses with
     typed `NotRead` and zero writes.
2. **`WillowAIPawn.PlayHardFlinch`:**
   - Dead pawn (`bIsDead` or `bDeleteMe` true), absent `BodyClass`, absent pawn `SMComponent` (`GearboxPawn.SMComponent`),
     absent `MyWillowMind`, or absent `MyWillowMind.AIComponent` -> exact no-op with zero writes.
   - Live pawn with all five present -> refuses with typed `NotRead` and zero writes.
3. **`PlayerSkillTree.GetActionSkill()` on uninitialized tree:**
   - Resident `PlayerSkillTree` never registered in `ow_skills::tree::Trees` (`bInitialized` false, empty `Skills`)
     returns a null `SkillDefinition` object reference (`Value::Object(None)`) with zero writes and zero loads.
   - Initialized `PlayerSkillTree` continues returning its configured action `SkillDefinition`.
4. **`AIComponent.ForceRemoveTarget(Actor)`:**
   - Standalone AI component (no parent) with absent `Target`, or with non-matching `CurrentTarget` and either empty
     `Targets` or `Targets` containing only other actors -> exact no-op with zero writes.
   - Standalone AI component with `CurrentTarget` matching `Target` and no matching `Targets` entry (as well as when a
     matching `Targets` entry also exists) -> retains typed `NotRead` with zero writes (active-target teardown).
   - Receiver with a parent AI component, **even when the child has no local match** (`CurrentTarget` does not match
     `Target` and `Targets` is empty or contains only other actors) -> retains typed `NotRead` with zero writes (parent
     delegation takes precedence over local no-match).
   - Standalone AI component with `CurrentTarget` not matching `Target`, `TheAIFactory` absent, and `Targets` containing
     a `MindTargetInfo` matching an unmounted `WillowPlayerPawn` -> removes that matching entry from `Targets`.

---

## 5. Real-game `bl-sdk` live-check plan (not run yet)

Follow `docs/verification/REALGAME_GROUND_TRUTH.md` (back up saves first, restore byte-identical saves/config/SDK
settings afterwards, run only in an explicit maintainer-approved real-game session):

1. Shoot an AI pawn whose root `BodyClassDefinition.bShowDamageLocations` is true and read `DamageLocationInfo.Time`
   and `DamageLocationInfo.Location` immediately before and after `TakeDamage`: verify `DamageLocationInfo.Location`
   equals `HitLocation - Pawn.Location` and `DamageLocationInfo.Time` updates to `WorldInfo.TimeSeconds` only when the
   elapsed interval is at least `DamageLocationTime`.
2. Kill a baby skag (`WillowAIPawn`) with lethal bullet damage and confirm `WillowAIPawn.TakeDamage` finishes cleanly
   after `AddHitLocation` -> `CheckInjured` without triggering `PlayHardFlinch` or `NotifyAttackedBy`.
3. Call `GetActionSkill()` on a newly constructed, uninitialized `PlayerSkillTree` and confirm it returns `None`; during
   Maya's FFYL bleed-out respawn with a live skag nearby, confirm `ClearEnemyTargetQueues` -> `ForceRemoveTarget(Maya)`
   removes Maya from the skag's `AIComponent.Targets` and observe whether `CurrentTarget` is cleared as well.
