# Native rules closing all remaining NotRead stops in mission_list, balance_refresh, material_natives, and equip (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-MISSION-AND-EQUIP-GAPS` (clean room, `docs/LANE_BRIEF.md`, decision `2026-12-05-105`). This docs-only record supplies clean-room contracts (runtime refusals remain until implemented) for all 11 literal runtime `NotRead` stops across four files on `origin/main` (`67c36a1af`):

- `crates/ow-mission/src/mission_list.rs` (4 literal `NotRead` sites: lines 167, 341, 420, 441)
- `crates/ow-mission/src/balance_refresh.rs` (2 literal `NotRead` sites: lines 138, 141)
- `crates/ow-inventory/src/equip/material_natives.rs` (3 literal `NotRead` sites: line 88 invoked at lines 133, 242, 278; line 283; line 301; plus grown-array zeroing at line 160)
- `crates/ow-inventory/src/equip.rs` (2 literal `NotRead` sites: lines 505, 635; plus `AllParts` iterator order noted at line 38)

All binary rules were read locally from `Borderlands2.exe` with Ghidra 12.1.4 (headless, read-only, under `tools/ue_lock.ps1`), class hierarchies and layouts with `tools/ghidra/class_layout.py`, and UnrealScript bytecode with `research/script_disasm.py`. Raw outputs stay under ignored `local/analysis/`. Written in our own words as behaviour only: no decompiler or disassembler listings, addresses, offsets, vtable indices, or game-derived payloads are reproduced here. **Every binary-derived rule in this record is UNVERIFIED in the running game** until confirmed by live bl-sdk observations (section 6).

**Clean room.** This analyst lane edits documentation only and writes no production Rust code. A fresh implementer lane works from this record alone.

---

## Summary matrix of every NotRead site (`67c36a1af`)

| File and site (`67c36a1af`) | Current refusal | Native / host finding | Recommended Off replacement | Confidence | Status |
|---|---|---|---|---|---|
| `crates/ow-mission/src/mission_list.rs:420` (`SECOND_BUILD`) | `NotRead` | Build virtual is `Actor.Spawned`, called by `World.SpawnActor` once per spawned `MissionTracker` (after `InitExecution`, before `PreBeginPlay`); native `BuildMissionList` does not clear `MissionList`, so a second call resets defs and inserts duplicate records | Reclassify second-build guard as `VmError.Script` or `NotPorted` (lifecycle invariant, not `NotRead`) (section 1.1) | high | UNVERIFIED |
| `crates/ow-mission/src/mission_list.rs:167` (`NEEDS_LOAD`) | `NotRead` | Native `BuildMissionList` iterates resident `MissionDefinition` objects in memory with zero lazy package loads | Reclassify as `NotPorted` or `LayerAbsent` (host preload / residency boundary, not `NotRead`) (section 1.2) | high | UNVERIFIED |
| `crates/ow-mission/src/mission_list.rs:441` (`TIE`) | `NotRead` | Binary search compares Unreal name `(ComparisonIndex, Number)` and steps left on `<= 0`, inserting equal keys before existing ones (reverse resident-object-table visit order) | Reclassify equal-key refusal as `NotPorted` (resident-object-table visit order unmodelled) or apply deterministic reverse-visit insertion (not `NotRead`) (section 1.3) | high | UNVERIFIED |
| `crates/ow-mission/src/mission_list.rs:341` (`EDGE`) | `NotRead` | Exact step-6 loop verified: picks max candidate index `cand`, skips if `cand == target - 1`, else inserts `bucket[cand]` at `target` and removes unadjusted `cand`, then `target -= 1` (real native index-shift defect when `cand > target`) | Either reproduce exact native `insert(target) + remove(cand)` loop or reject the game-defect case as `VmError.Script` (not `NotRead`) (section 1.4) | high | UNVERIFIED |
| `crates/ow-mission/src/balance_refresh.rs:138` (`SUBCLASS`) | `NotRead` | Complete 9-package census: `WillowPlayerController` has only one subclass (`WillowPendingLevelPlayerController`), which is pure UnrealScript (zero native class, zero vtable) and inherits the exact same current-playthrough virtual | Remove the strict-subclass `NotRead` guard; allow all `WillowPlayerController` subclasses (section 2.1) | high | UNVERIFIED |
| `crates/ow-mission/src/balance_refresh.rs:141` (`NEGATIVE`) | `NotRead` | Native uses a signed `<` check (`playthrough < RegionBalanceData.Length`) and indexes directly into the dynamic array, tripping the fatal bounds assertion for any negative index | Reclassify negative playthrough index as `VmError.Script` (native fatal bounds check, not `NotRead`) (section 2.2) | high | UNVERIFIED |
| `crates/ow-inventory/src/equip/material_natives.rs:301` (`scalar_lookup_of`) | `NotRead` | Complete 6-class `MaterialInterface` census: `DecalMaterial` shares `Material`'s exact implementation; `MaterialInstanceTimeVarying` decoded in full (constant or time-evaluated `InterpCurveFloat` with `bLoop`/`bNormalizeTime`, else `Parent` recursion under `ReentrantFlag`); no other subclasses exist | Add `DecalMaterial` (same as `Material`) and `MaterialInstanceTimeVarying` (section 3.1); classify any synthetic unknown native material subclass as `NotPorted` / `VmError.Script` | high | UNVERIFIED |
| `crates/ow-inventory/src/equip/material_natives.rs:88, 283` (`SET_MATERIAL_NOT_LOADED`, `SCALAR_NOT_LOADED`, `expression_class_not_ready`) | `NotRead` | Verified zero lazy package loads in `MeshComponent.SetMaterial` and all 6 `MaterialInterface.GetScalarParameterValue` bodies (`MaterialExpressionScalarParameter` is a static C++ class pointer); also confirmed grown `Materials` entries are explicitly zeroed to `None` | Reclassify unloaded objects (`L88`) and unloaded `MaterialExpressionScalarParameter` (`L283`) as `NotPorted` / `LayerAbsent` (host residency boundary, not `NotRead`); upgrade `L160` grown-`None` from fitted to binary-confirmed (section 3.2) | high | UNVERIFIED |
| `crates/ow-inventory/src/equip.rs:505` (`external_slots`) | `NotRead` | Decoded `WillowInventory.ApplyExternalSlotEffectModifiers`: walks first `MaxSlotsActivated` `AttributeSlots` with `bActivated && bExternalSlot && !bRunEffectsAsSkill && AttributeToModify != None`, creates `Core.AttributeModifier`, resolves context (`OptionalOverrideContextSource` then `ContextSource`), adds with notifications on, appends to `out AttributeModifiers` | Implement `ApplyExternalSlotEffectModifiers` over the item's initialized `AttributeSlots` (matching `slots.rs` / `internal_slots.rs`), removing the `L505` `NotRead` (section 4.1) | high | UNVERIFIED |
| `crates/ow-inventory/src/equip.rs:635` (`weapon_type_of`) | `NotRead` | Disassembled `WillowWeapon.CalculateWeaponBaseValues` script + verified `EvaluateInitializationData` on zeroed `AttributeInitializationData` returns `0.0`: writes base `0` / `0.0` (via `CombineForm.Vm5F`) to all 22 non-overheat attributes in exact script order (including second `InstantHitMomentum = effective * 100.0`) and skips the 3 overheat attributes | Implement the `WeaponTypeDefinition == None` zero-base path directly (or let the installed script run), removing `L635` `NotRead` (section 4.2) | high | UNVERIFIED |
| `crates/ow-inventory/src/equip.rs:38` (`AllParts` note) | documented unread iterator | `WillowItem.AllParts` and `WillowWeapon.AllParts` share one native iterator over part indices 0..10 in exact declared struct field order (indices 0..8 = 9 parts including material; indices 9..10 = Prefix, Title; `bool` false stops at 9) | Confirms `WEAPON_PART_FIELDS` and `ITEM_PART_FIELDS` declared order and name-part exclusion (section 4.3) | high | UNVERIFIED |

---

## 1. Mission tracker list build and numbering (`crates/ow-mission/src/mission_list.rs`)

This closes `NATIVE_MISSION_LIST_BUILD.md` open questions 1 and 4 and all four `NotRead` stops in `crates/ow-mission/src/mission_list.rs`.

### 1.1 When the build runs and what a second build does (`mission_list.rs:420`, `SECOND_BUILD`) — UNVERIFIED

- **Exact hook:** `MissionTracker`'s build virtual overrides `Actor.Spawned` (the base `Actor` method that updates `CollisionType` from `bCollideActors`, `bBlockActors`, and `CollisionComponent`).
- **Exact caller:** `World.SpawnActor` invokes `Actor.InitExecution()` and then immediately `Actor.Spawned()` (when not running in editor mode), right before `PreBeginPlay()`. It runs **exactly once per spawned `MissionTracker` actor**; it is not called during `PostLoad` or `BeginPlay` of a placed actor.
- **Exact order inside `MissionTracker.Spawned`:**
  1. Calls `BuildMissionList(MissionList)` (section 1.2–1.3).
  2. Calls `NumberMissions(MissionList)` (section 1.4).
  3. Chains to base `Actor.Spawned` (`CollisionType` update).
- **What a second call does in native:** `BuildMissionList` does **not** empty `MissionList` before iterating `MissionDefinition` objects. Calling it a second time on a tracker whose `MissionList` is already populated resets `bGameStageLocked = false`, `MissionNumber = -1`, and `GameStage = 0` on every loaded `MissionDefinition`, binary-search-inserts a **second, duplicate zeroed record** immediately before each existing record, trims capacity, and then re-runs `NumberMissions`.
- **Off replacement:** Because `SpawnActor` invokes `Spawned` once per spawned tracker, preventing a second build in one world is a host lifecycle invariant (`VmError.Script` or `NotPorted`), not unread native behaviour (`NotRead`).

### 1.2 Zero lazy package loads (`mission_list.rs:167`, `NEEDS_LOAD`) — UNVERIFIED

- `BuildMissionList` enumerates `MissionDefinition` instances solely by iterating over the resident object table (objects already resident in memory). Neither `BuildMissionList` nor `NumberMissions` calls any package loader or lazy asset resolver.
- Therefore, encountering an unloaded `Dependencies`, `NextMissionInChain`, or `DlcExpansion` handle during `mission_list.rs` preflight is a **host residency / preload boundary (`NotPorted` or `LayerAbsent`)**, not `NotRead`.

### 1.3 Equal-key insertion order (`mission_list.rs:441`, `TIE`) — UNVERIFIED

- `BuildMissionList` sorts `MissionList` using Unreal name comparison: `a.ComparisonIndex - b.ComparisonIndex`, falling back to `a.Number - b.Number` when the indices are equal.
- The binary search starts with `[lo = 0, hi = MissionList.len - 1]`. At `mid = (lo + hi) / 2`, it compares `new_name` against `MissionList[mid].MissionDef.Name`:
  - if `cmp <= 0`: `hi = mid - 1` (search left);
  - if `cmp > 0`: `lo = mid + 1` (search right).
- It then inserts the new zeroed record at `lo`.
- Consequently, when two distinct `MissionDefinition` objects share the exact same `(ComparisonIndex, Number)`, the one visited **later** in resident-object-table order is inserted **immediately before** the one visited earlier (reverse resident-object-table order).
- **Off replacement:** The native tie-breaking rule is completely known; only resident-object-table slot ordering across separate packages is unmodelled in the host. Refusing equal keys is therefore a **host ordering boundary (`NotPorted`)** (or implementers may use deterministic reverse-visit-order insertion), not `NotRead`.

### 1.4 Step-6 bucket reorder pass edge (`mission_list.rs:341`, `EDGE`) — UNVERIFIED

This resolves `NATIVE_MISSION_LIST_BUILD.md` section 3 step 6 and open question 4 with exact instruction-level precision.

In `NumberMissions`, after all side missions of a group are placed into buckets, the second pass runs over each bucket in index order:

1. Snapshots `multi` = all missions currently in `bucket` with `Dependencies.len >= 2`, in current bucket order.
2. For each mission `m` in `multi`:
   - Builds `cand_indices` (an array of bucket indices) by scanning `m.Dependencies` in index order: for each dependency `dep` that currently appears in `bucket` at index `idx`, counts how many missions in `bucket` contain `dep` in their `Dependencies` array; if that count is strictly less than 2 (`< 2`, i.e., only `m` depends on `dep` within this bucket), appends `idx` to `cand_indices`.
   - Finds `target` = the current bucket index of `m`.
   - Loops while `cand_indices` is non-empty:
     1. Picks `cand` = the maximum index in `cand_indices`.
     2. Computes `prev_target = target - 1`.
     3. If `cand != prev_target`:
        - Reads `elem = bucket[cand]`.
        - Inserts `elem` into `bucket` at index `target` (shifting `bucket[target..]` right by 1).
        - Removes index `cand` from `bucket` **without adjusting `cand` for the insertion** (shifting `bucket[cand + 1..]` left by 1).
     4. Removes `cand` from `cand_indices`.
     5. Sets `target = prev_target`.
3. Numbers every mission in `bucket` from index 0 upwards, incrementing the group's counter.

**Confirmed behaviour of the `cand > target` edge (`mission_list.rs:341`):**
- When `cand < target`, inserting at `target` leaves index `cand` untouched, so `remove(cand)` removes the original and lands `elem` cleanly at `target - 1`.
- When **`cand > target`** (a candidate dependency sits *after* `m` in the bucket), `Borderlands2.exe` really executes the unadjusted-index defect: inserting at `target` shifts `m` to `target + 1` and shifts the original `elem` from `cand` to `cand + 1`, so `remove(cand)` deletes whatever mission previously sat at `cand - 1` (deleting `m` itself when `cand == target + 1`) and leaves two copies of `elem` in `bucket`!
- **Off replacement:** The native behaviour is now completely read and confirmed. An implementer lane can either reproduce the exact native `insert(target) + remove(cand)` loop verbatim or keep a defensive guard against this game defect as `VmError.Script` — in neither case is it `NotRead`.

---

## 2. Region balance refresh on mission completion (`crates/ow-mission/src/balance_refresh.rs`)

This closes `NATIVE_REFRESH_BALANCE_DATA_FROM_MISSION_COMPLETION.md` open question 2 and both `NotRead` stops in `crates/ow-mission/src/balance_refresh.rs`.

### 2.1 Complete `WillowPlayerController` subclass census (`balance_refresh.rs:138`, `SUBCLASS`) — UNVERIFIED

- Across all 9 cooked core and game packages (`Core`, `Engine`, `GameFramework`, `GearboxFramework`, `WillowGame`, and companion script packages), `WillowGame.WillowPlayerController` has **exactly one** subclass: **`WillowGame.WillowPendingLevelPlayerController`**.
- `WillowPendingLevelPlayerController` is a pure UnrealScript class (7 script functions: `PostBeginPlay`, `Destroyed`, `GenericPlayerInitialization`, `GetPlayerStandIn`, `ClearPlayerStandIn`, `GetLoginStatus`, `HandleSignInChange`). It has **no** native class registration and **no** vtable in `Borderlands2.exe`.
- Therefore, **zero** subclasses override `WillowPlayerController`'s current-playthrough virtual (which fetches `WorldInfo.GRI` cast to `WillowGameReplicationInfo` and calls its playthrough getter, returning `0` when world, `WorldInfo`, or `WillowGameReplicationInfo` is absent).
- **Off replacement:** Remove the strict-subclass `NotRead` refusal at `balance_refresh.rs:138`; every `WillowPlayerController` subclass inherits the exact same current-playthrough behaviour.

### 2.2 Negative playthrough index (`balance_refresh.rs:141`, `NEGATIVE`) — UNVERIFIED

- In `Borderlands2.exe`, `WillowPlayerController.RefreshBalanceDataFromMissionCompletion` compares the returned playthrough index `idx` against `RegionBalanceData.Length` using a **signed** less-than test (`idx < RegionBalanceData.Length`), then immediately indexes `RegionBalanceData[idx]`.
- When `idx < 0`, the signed check `idx < RegionBalanceData.Length` evaluates to **true** (for every non-negative array length), enters the loop body, and immediately trips the dynamic array's fatal bounds assertion (requiring `0 <= idx < Length`, or `idx == 0` on an empty array).
- **Off replacement:** Reclassify `playthrough < 0` at `balance_refresh.rs:141` from `NotRead` to `VmError.Script` (invalid negative playthrough index that triggers a fatal bounds check in native).

---

## 3. Material setters and scalar parameter lookup (`crates/ow-inventory/src/equip/material_natives.rs`)

This closes `NATIVE_INITMESHES_MATERIAL_GLOW.md` open question 1 and all `NotRead` stops in `crates/ow-inventory/src/equip/material_natives.rs`.

### 3.1 Complete 6-class `MaterialInterface.GetScalarParameterValue` census (`material_natives.rs:301`) — UNVERIFIED

Across all cooked packages and `Borderlands2.exe`, `Engine.MaterialInterface` has **exactly 6 classes**:

| Class | Native `GetScalarParameterValue` implementation |
|---|---|
| `Engine.MaterialInterface` | Always returns `false`; `OutValue` untouched |
| `Engine.MaterialInstance` | Shares `Engine.MaterialInterface` -> always returns `false`; `OutValue` untouched |
| `Engine.Material` | Walks `Expressions`; first non-null entry that `IsA(Engine.MaterialExpressionScalarParameter)` with matching `ParameterName` (full Unreal `Name`, number included) writes `OutValue = DefaultValue` and returns `true`; else `false` |
| `Engine.DecalMaterial` | **Shares `Engine.Material`'s exact implementation** (same virtual function) |
| `Engine.MaterialInstanceConstant` | Checks `ReentrantFlag` -> walks `ScalarParameterValues` for exact `ParameterName` -> recurses on `Parent` with `ReentrantFlag` set/cleared -> else `false` |
| `Engine.MaterialInstanceTimeVarying` | Time-varying scalar parameter lookup with `Parent` fallback (full rule below) |

**Exact rule for `Engine.MaterialInstanceTimeVarying.GetScalarParameterValue(name ParameterName, out float OutValue)`:**
1. **Re-entrancy guard:** If `ReentrantFlag` is set, return `false` immediately (`OutValue` untouched).
2. **Own parameter lookup:** Scan `ScalarParameterValues` (`Array` of `MaterialInstanceTimeVarying.ScalarParameterValueOverTime`) in index order for the first entry `e` whose `ParameterName` equals the requested name (full Unreal `Name` comparison including instance number).
3. **If a matching entry `e` is found:**
   - If `e.ParameterValueCurve.Points` is empty (`len < 1`): write `OutValue = e.ParameterValue` and return `true`.
   - Otherwise (`e.ParameterValueCurve.Points` is non-empty): check whether the entry is active: **`e.bAutoActivate` OR `this.bAutoActivateAll` OR `e.StartTime >= 0.0`**.
     - If active:
       1. Read current world `TimeSeconds` and compute `t = TimeSeconds - e.StartTime`.
       2. If `e.CycleTime > 0.0`:
          - If `e.bLoop`: `t = fmod(t, e.CycleTime)`; if `t < 0.0`, `t = t + e.CycleTime`.
          - If `e.bNormalizeTime`: `t = t / e.CycleTime`.
       3. Evaluate `e.ParameterValueCurve` (`Object.InterpCurveFloat`) at input `t` (default `0.0` if empty; clamped to `Points[0].OutVal` when `t <= Points[0].InVal` and `Points[last].OutVal` when `t >= Points[last].InVal`; between bracketing points `Points[i - 1]` and `Points[i]`, steps/interpolates according to `Points[i - 1].InterpMode` — constant, linear, or cubic Hermite using `LeaveTangent`/`ArriveTangent`).
       4. Write `OutValue` and return `true`.
     - If not active (curve has points, `StartTime < 0.0`, and neither `e.bAutoActivate` nor `this.bAutoActivateAll` is set): fall through to step 4 (`Parent`).
4. **Parent fallback:** If `this.Parent != None`, set `ReentrantFlag`, call `Parent.GetScalarParameterValue(ParameterName, out OutValue)`, clear `ReentrantFlag`, and return the parent's result (in read-only Off mode, track visited instances in `asking` without mutating `ReentrantFlag`, matching `MaterialInstanceConstant`).
5. Otherwise return `false` (`OutValue` untouched).

**Off replacement:** Add `Engine.DecalMaterial` (handled identically to `Engine.Material`) and `Engine.MaterialInstanceTimeVarying` (steps 1–5 above; if a curve entry with `InterpMode` cubic/auto requires world `TimeSeconds` when no world clock is present, that sub-case is `NotPorted`, not `NotRead`). Because no other `MaterialInterface` subclass exists in the game, classify any synthetic unknown native material subclass at `L301` as `NotPorted` or `VmError.Script`, not `NotRead`.

### 3.2 Zero lazy loads and binary-confirmed grown `Materials` zeroing (`material_natives.rs:88, 160, 283`) — UNVERIFIED

- **Zero lazy loads (`L88` `SET_MATERIAL_NOT_LOADED` / `SCALAR_NOT_LOADED`, `L283` `expression_class_not_ready`):**
  - Neither `MeshComponent.SetMaterial` nor any of the 6 `MaterialInterface.GetScalarParameterValue` implementations triggers any package or class load.
  - `Material.GetScalarParameterValue` tests each non-null `Expressions` entry using a standard `IsA` superclass-chain walk against the static C++ class pointer `MaterialExpressionScalarParameter` (confirming `material_natives.rs:288` is exact, not merely fitted).
  - Therefore, encountering an unloaded object handle (`L88`, called from `L133`, `L242`, `L278`) or an unready `Engine.MaterialExpressionScalarParameter` class (`L283`) is a **host residency / preload boundary (`NotPorted` or `LayerAbsent`)**, not `NotRead`.
- **Grown `Materials` entries confirmed zeroed to `None` (`material_natives.rs:160`):**
  - Confirmed in `MeshComponent.SetMaterial`'s array growth callee: when `ElementIndex >= Materials.len`, the array grows by `(ElementIndex - Materials.len) + 1` elements and explicitly zeroes the entire newly added pointer range to zero (`None`) before writing `Materials[ElementIndex] = Material`. This upgrades `NATIVE_INITMESHES_MATERIAL_GLOW.md` open question 1 from "fitted" to binary-confirmed (still UNVERIFIED in the running game).

---

## 4. Inventory equip external slots, base values, and `AllParts` (`crates/ow-inventory/src/equip.rs`)

### 4.1 `WillowInventory.ApplyExternalSlotEffectModifiers` (`equip.rs:505`) — UNVERIFIED

This closes `NATIVE_INVENTORY_EQUIP.md` ("Not read yet": `ApplyExternalSlotEffectModifiers`) and `equip.rs:505`. Note that `InitializeAttributeSlots` (`crates/ow-inventory/src/equip/slots.rs`) and `ApplyInternalSlotEffectModifiers` (`crates/ow-inventory/src/equip/internal_slots.rs`) are already implemented in the tree.

- **Signature:** `native function ApplyExternalSlotEffectModifiers(Object ContextSource, int MaxSlotsActivated, out array<AppliedAttributeEffect> AttributeModifiers, optional Object OptionalOverrideContextSource)`.
- **Rule (in exact order):**
  1. If `MaxSlotsActivated <= 0`: return immediately (no-op).
  2. Walk the first `MaxSlotsActivated` entries of the item's fixed `AttributeSlots` array (populated by `InitializeAttributeSlots`), in index order `0 .. MaxSlotsActivated` (clamped at the declared slot dimension in Off, matching `internal_slots.rs` B1).
  3. A slot qualifies iff **all four** conditions hold:
     - `bActivated == true`,
     - `bExternalSlot == true`,
     - `bRunEffectsAsSkill == false`, and
     - `AttributeToModify != None`.
  4. For each qualifying slot:
     - Construct a new `Core.AttributeModifier` (outer = transient package) with `Type = slot.ModifierType` and `Value = slot.ComputedModifierValue`.
     - Resolve the target context:
       - If `OptionalOverrideContextSource != None`, call `AttributeToModify.ResolveContext(OptionalOverrideContextSource)`.
       - If that returns `None` (or `OptionalOverrideContextSource == None`), fall back to `AttributeToModify.ResolveContext(ContextSource)`.
     - If a non-null target context was resolved:
       - Call `AttributeToModify.AddModifier(target_context, modifier, bSuppressNotification = false)` (change notifications **on**).
       - If `AddModifier` returns `true`, **append** `Engine.AttributeEffect.AppliedAttributeEffect { Context: target_context, Attribute: AttributeToModify, Modifier: modifier }` to `out AttributeModifiers`.
- **Differences from `ApplyInternalSlotEffectModifiers`:**
  - Checks `bExternalSlot == true` AND `bRunEffectsAsSkill == false` (whereas `ApplyInternalSlotEffectModifiers` checks `bExternalSlot == false` and ignores `bRunEffectsAsSkill`).
  - Does **not** read, remove from, clear, or append to `AppliedAttributeSlotEffects`.
  - Takes explicit `ContextSource` and `OptionalOverrideContextSource` parameters (rather than resolving directly from `this` item).
  - Never empties `out AttributeModifiers`; always appends new records after existing entries.
- **Off replacement:** Bind `WillowInventory.ApplyExternalSlotEffectModifiers` with this rule (and in `equip.rs:495–513` apply qualifying external slots from the item's `AttributeSlots` during `apply_item_external_effects` / `apply_weapon_external_effects`, or run the script path once bound), removing the `L505` `NotRead`.

### 4.2 `WillowWeapon.CalculateWeaponBaseValues` when `WeaponTypeDefinition == None` (`equip.rs:635`) — UNVERIFIED

- `WillowWeapon.CalculateWeaponBaseValues` is an UnrealScript function in `WillowGame.upk` (read with `research/script_disasm.py`). It reads `local WeaponTypeDefinition WTD = DefinitionData.WeaponTypeDefinition;` and accesses every field on `WTD` with no `None` guard.
- In UE3, a member read through a `None` object context (`Accessed None`) logs a script warning and evaluates to the property's zero value: `0` for ints, `0.0` for floats, `false` for bools (`bUseOverheatBehavior`), and an all-zero `AttributeInitializationData` struct (`BaseValueConstant = 0.0`, `BaseValueAttribute = None`, `InitializationDefinition = None`, `BaseValueScaleConstant = 0.0`) for the 6 init-data fields.
- Verified in `Borderlands2.exe` (`AttributeInitializationDefinition.EvaluateInitializationData`): an all-zero `AttributeInitializationData` performs zero attribute lookups, zero side effects, and returns **`0.0`** (`0.0 * 0.0`).
- Therefore, when `WeaponTypeDefinition == None`, `CalculateWeaponBaseValues` performs these exact attribute-let (`CombineForm.Vm5F`, no notification, preserving each attribute's modifier stack) base writes in script order:
  1. Base `0` (int): `ShotCost`, `ClipSize`.
  2. Base `0.0` (float): `InstantHitDamage`, `InstantHitMomentum`.
  3. Base `0` (int): `ProjectilesPerShot`.
  4. Base `0.0` (float): `MeleeDamage`, `BaseStatusEffectChanceModifier`, `StatusEffectDamage`, `ExtraShotDelay`.
  5. **Second write to `InstantHitMomentum`:** sets `InstantHitMomentum` base to **`InstantHitMomentum * 100.0`**, where `InstantHitMomentum` is the **effective (post-stack)** float value produced by step 2! (If `InstantHitMomentum` has no additive modifiers on its stack, this is `0.0 * 100.0 = 0.0`; if it has an active additive modifier, e.g. `+5.0`, step 2 yields effective `5.0` and step 5 writes base `500.0` and recomputes!)
  6. Base `0.0` (float): `AimError`, `Spread`, `PerShotAccuracyImpulse`, `WeaponRange`, `FireInterval`, `BurstInterval`.
  7. Base `0` (int): `AutomaticBurstCount`.
  8. Base `0.0` (float): `BurstShotAccuracyImpulseScale`, `ReloadTime`, `EquipTime`, `PutDownTime`, `ZoomedEndFOV`, `ZoomedRate`.
  9. `bUseOverheatBehavior` reads as `false`, so `OverheatRegenDelay`, `FireRegenDelay`, and `RegenRate` are **not** written.
- **Off replacement:** Implement this exact zero-base sequence when `WeaponTypeDefinition == None` in `calculate_weapon_base_values` (removing the `L635` `NotRead`), or remove the script override so the VM runs the installed UnrealScript directly.

### 4.3 `WillowWeapon.AllParts` and `WillowItem.AllParts` iterator order (`equip.rs:38`) — UNVERIFIED

- Verified in `Borderlands2.exe`: `WillowWeapon.AllParts(out DefinitionData, out Part, optional bool bIncludeNameParts)` and `WillowItem.AllParts(...)` share one native iterator implementation.
- It walks part slot indices `0` through `10` in exact declared struct field order:
  - Indices `0..8`: the 9 non-name part fields (`Body`, `Grip`, `Barrel`, `Sight`, `Stock`, `Elemental`, `Accessory1`, `Accessory2`, `Material` for weapons; `Alpha`, `Beta`, `Gamma`, `Delta`, `Epsilon`, `Zeta`, `Eta`, `Theta`, `Material` for items).
  - Indices `9..10`: `PrefixPartDefinition` (9) and `TitlePartDefinition` (10).
- Every `None` slot is skipped. When the `bool` parameter (`bIncludeNameParts`) is `false`, the iterator terminates as soon as the index reaches `9` or `10` (emitting only the 9 non-name parts). When `true`, it emits the prefix and title parts last.
- This confirms `equip.rs:37–39`'s `WEAPON_PART_FIELDS` and `ITEM_PART_FIELDS` declared order and name-part exclusion (no longer unread; still UNVERIFIED in the running game).

---

## 5. Synthetic test impact (for implementer lanes)

Implementer lanes closing these `NotRead` stops should expect to update synthetic unit tests that currently assert `Missing.NotRead` at these sites:

1. **`crates/ow-mission/src/mission_list_tests.rs`:** tests asserting `NotRead` on `SECOND_BUILD` (update to `VmError.Script` / `NotPorted`), `NEEDS_LOAD` (update to `NotPorted` / `LayerAbsent`), `TIE` (update to `NotPorted` or reverse-visit order), and `EDGE` (update to exact native `insert(target) + remove(cand)` outcome or `VmError.Script`).
2. **`crates/ow-mission/src/balance_refresh_tests.rs`:** tests asserting `NotRead` on a `WillowPlayerController` subclass (update to succeed using the same playthrough rule) and on a negative playthrough index (update to `VmError.Script`).
3. **`crates/ow-inventory/src/equip/material_natives_tests.rs`:** tests asserting `NotRead` on unloaded objects (`SET_MATERIAL_NOT_LOADED`, `SCALAR_NOT_LOADED`) and unready `MaterialExpressionScalarParameter` (update to `NotPorted` / `LayerAbsent`), and tests asserting `NotRead` on `DecalMaterial` / `MaterialInstanceTimeVarying` / unlisted material subclasses (add tests for `DecalMaterial` expression walk and `MaterialInstanceTimeVarying` constant, active curve with loop/normalize, inactive curve falling through to `Parent`, and `ReentrantFlag` cycle guard).
4. **`crates/ow-inventory/src/equip` tests:** tests asserting `NotRead` on external attribute slots (`L505` — replace with `ApplyExternalSlotEffectModifiers` tests covering `bExternalSlot && bActivated && !bRunEffectsAsSkill`, `OptionalOverrideContextSource` fallback to `ContextSource`, `out AttributeModifiers` append without touching `AppliedAttributeSlotEffects`) and on `CalculateWeaponBaseValues` with `WeaponTypeDefinition == None` (`L635` — replace with tests asserting all 22 non-overheat bases written to 0, second `InstantHitMomentum` write multiplying effective value by 100, and overheat attributes untouched).

---

## 6. Live checks that would confirm these rules (bl-sdk, the RTSE way)

No real-game session was run for this record; every rule above stays **UNVERIFIED** until confirmed in the running game:

1. **Mission tracker (`mission_list.rs`):**
   - Hook `MissionTracker` spawn during map load and confirm `MissionList` is populated immediately upon spawn (before `PreBeginPlay`).
2. **Balance refresh (`balance_refresh.rs`):**
   - Confirm `WillowPendingLevelPlayerController` is the only subclass of `WillowPlayerController` and returns the same playthrough index.
3. **Materials (`material_natives.rs`):**
   - Call `SetMaterial(2, M)` on a scratch `MeshComponent` with an empty `Materials` array and confirm `Materials[0]` and `Materials[1]` are `None`.
   - Call `GetScalarParameterValue` on a `DecalMaterial` and on a `MaterialInstanceTimeVarying` (constant entry, active looping curve entry, and inactive entry falling back to `Parent`) and compare with section 3.1.
4. **Equip (`equip.rs`):**
   - On a weapon or item with an activated external `AttributeSlots` entry (`bExternalSlot == true`, `bRunEffectsAsSkill == false`), call `ApplyExternalSlotEffectModifiers` and confirm `AttributeModifiers` appends the new record while `AppliedAttributeSlotEffects` is unchanged.
   - On a scratch `WillowWeapon` with `DefinitionData.WeaponTypeDefinition = None` and a non-zero additive modifier on `InstantHitMomentum`, call `CalculateWeaponBaseValues()` and confirm all 22 non-overheat bases become 0 except `InstantHitMomentum`, which becomes `effective * 100.0`, while overheat attributes stay unchanged.
