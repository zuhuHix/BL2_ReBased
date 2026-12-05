# Native rules for remaining `ow-inventory` equip, iterator, and anim-tree gaps (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-INVENTORY-EQUIP-AND-ANIM-TREE` (docs only, clean
room; decision `2026-12-04-42`). This note records our own-words reading of the remaining
unread native behaviour behind `NotYet` (`NotRead`) guards in `crates/ow-inventory/` (supporting Maya's weapons,
equip/card flow, L3/L5 `InventoryActors`/`ItemActors`, and `SkeletalMeshComponent.SetAnimTreeTemplate`). No production
code is edited in this lane; separate implementer lanes code the `ParityMode::Off` changes from this note alone.

Raw Ghidra and cooked-package outputs stay under ignored `local/analysis/invequipanim/`. No decompiler output,
disassembly listing, pseudo-code, addresses, byte offsets, alignments, storage widths, vtable indices, or binary
cross-reference counts appear here. **Every rule in this note is UNVERIFIED in the running game** (no live `bl-sdk`
session was run).

## Scope summary

| Area | Rust module(s) | Remaining `NotRead` guards addressed | Status |
|---|---|---|---|
| 1. Chain iterators | `manager/inventory_actors.rs`, `manager.rs` | `InventoryActors` `NO_FALLBACK`, `ItemActors` `BaseClass == None`, flags/cap/cycle/out-var/insertion order | UNVERIFIED |
| 2. Attribute slots | `equip/slots.rs` | `IAS-NO-DEFINITION`, `IAS-SLOT-SHAPE`, `IAS-BASE-GRADE-CONTEXT`, `IAS-VALUE-CONTEXT`, `IAS-ROUNDING-RANGE`, `IAS-RUNTIME-SKILL`, non-weapon/item class guard | UNVERIFIED |
| 3. Normalized damage | `equip/value.rs` | `RecomputeNormalizedDamageValues` with `WeaponTypeDefinition == None`, notifications, stack combine precision | UNVERIFIED |
| 4. Weapon card body | `equip/card.rs` | `VISIT`, `UNORDERED`, `REMAP_CONTEXT`, `RANGE`, `PRECISION`, `CUTOFF`, status-effect class path | UNVERIFIED |
| 5. Anim-tree template | `anim_tree.rs` | `TICK_NODES`, `REGISTRY_ENTRY`, `CURRENT_TREE`, `WITH_TEMPLATE`, `Owner` event overrides | UNVERIFIED |

Note: `crates/ow-inventory/src/manager.rs` also holds an `EquippedInventoryAttributeContextResolver` `NotRead` guard
for non-controller/non-pawn sources; that resolver and all native `IBodyPawn` implementations were settled in
[NATIVE_ATTR_RESOLVER_GAPS.md](NATIVE_ATTR_RESOLVER_GAPS.md) section 2 (decision `2026-12-04-38`).

## 1. Evidence and provenance

- **bl-sdk live reads:** none (no real-game session was granted).
- **Cooked packages** (local `tools/ghidra/class_layout.py` and `research/script_disasm.py` over the nine cooked script
  packages plus `Startup.upk`): class hierarchies, enum values, property declarations, `AddInventory` chain insertion
  order, and script event overrides (`PostInitAnimTree`, `AnimTreeUpdated`).
- **Native executable** (Ghidra 12.1.4 headless, read-only, under the machine lock):
  - `InventoryManager.InventoryActors` and `WillowInventoryManager.ItemActors` iterator execs and fallback class
    resolution;
  - `WillowInventory.InitializeAttributeSlots`, `InitializeAttributeSlotsForNameParts`, `UpdateAttributeSlotValues`,
    and the virtual definition/part/name-part/runtime-skill helpers across all 15 `WillowInventory` classes;
  - `WillowWeapon.RecomputeNormalizedDamageValues` and the attribute modifier-stack combine helper;
  - `WillowWeapon.CacheWeaponCard`, card-visit virtuals across weapon type/part/name-part classes, in-place sort
    comparisons, threshold filter, and `AttributePresentationDefinition` remapping/rounding/display conversion;
  - `SkeletalMeshComponent.SetAnimTreeTemplate`, `ClearAnimTree`, `InitAnimTree`, `AnimTree` pooling/copying,
    `AnimNodeSequence.StopCameraAnim`, `CameraAnimInst.Stop`, and the global pooled `AnimNodeSequence` registry
    used by `AnimNodeSlot`.

## 2. Area 1: `InventoryManager.InventoryActors` and `WillowInventoryManager.ItemActors`

Supersedes the open fallback question in [NATIVE_INVENTORY_CONTEXT.md](NATIVE_INVENTORY_CONTEXT.md) section 3 and
augments [NATIVE_INVENTORY_ACTORS.md](NATIVE_INVENTORY_ACTORS.md).

### 2.1 Fallback when `BaseClass == None`

Both `Engine.InventoryManager.InventoryActors` and `WillowGame.WillowInventoryManager.ItemActors` resolve a `None`
`BaseClass` argument by calling the same static class initializer for **`Engine.Inventory`** (not `WillowInventory`
and not `WillowItem`, even for `ItemActors`).

If that fallback class pointer were somehow still absent inside the loop body, both iterators skip the class-hierarchy
test and treat every entry as class-matching. In normal cooked runs `Engine.Inventory` is always loaded and serves as
the class filter.

### 2.2 Per-entry flags, cap, and cycle behaviour

- **Flags tested:** Neither iterator inspects `bDeleteMe` or pending-kill flags on chain entries. Both test only:
  1. cursor is non-`None`;
  2. `BaseClass` is `None` or the entry's class is a subclass of (or equal to) `BaseClass`;
  3. when `bOnlyReadied` is true, `Inventory.bReadied` is true.
- **Iteration cap (critical difference between the two iterators):**
  - `InventoryActors` counts **every examined entry** (whether yielded or skipped) and stops once more than 100
    entries have been examined (at most 100 entries tested). A cyclic `InventoryChain` therefore terminates after 100
    examinations, repeating entries in cycle order until the counter exceeds 100.
  - `ItemActors` counts **only skipped (non-matching) entries** and stops once more than 100 entries have been skipped
    (stopping after the 101st skip). It has **no** visited-object set and **no** cap on yielded entries: a cyclic
    `ItemChain` that contains at least one matching entry loops indefinitely in the native executable. The revisit
    `VmError::Script` check and `MAX_CHAIN` guard in `crates/ow-inventory/src/manager.rs` are therefore port safety
    bounds, not native rules.
- **Out variable and `break`:** Before dispatching the loop body for a matching entry, both iterators write the matched
  entry to the `out` parameter and immediately advance the internal cursor to `entry.Inventory` (so unlinking the
  current entry inside the body still visits the next entry, whereas mutating a later link affects subsequent steps in
  the native live-cursor walk). When the loop terminates naturally (end of chain or cap reached), both iterators write
  `None` to the `out` parameter. When the loop body executes `break`, the `out` parameter retains the last yielded
  entry.
- **Chain insertion order (from `script_disasm.py`):**
  - `Engine.InventoryManager.AddInventory` walks `InventoryChain` to the tail and appends new entries at the **tail**
    (FIFO order), rejecting duplicates already in `InventoryChain`.
  - `WillowGame.WillowInventoryManager.AddInventory` scans `ItemActors` for duplicates and inserts new `WillowItem`
    entries at the **head** of `ItemChain` (LIFO order).

### 2.3 `ParityMode::Off` contract

- `ItemActors` can retire its `NotRead` refusal on `BaseClass == None` and resolve `Engine.Inventory` via load-free
  `classes.by_path("Engine.Inventory")`, matching `InventoryActors`.
- If `Engine.Inventory` is absent from the world's class table (not laid out at world set-up), both `InventoryActors`
  and `ItemActors` keep a write-free `NotYet` (`NotRead`) refusal (`NO_FALLBACK`), or world set-up guarantees
  `Engine.Inventory` is laid out before running either iterator.
- `InventoryActors`'s `NOT_LOADED` guard on unloaded lazy inventory handles remains a port write-avoidance boundary
  (loading a lazy handle is a store write), checking residency only when dereferencing a chain entry. `ItemActors`
  should apply the same residency-on-dereference guard if lazy handles can appear on `ItemChain`. When an unloaded
  handle is encountered after an earlier iteration has already written `out` or run a body that mutated state, the
  refusal must carry `after_partial_writes`.
- Keep `ItemActors`'s existing revisit / `MAX_CHAIN` safety bounds as documented port restrictions (the native would
  hang on a matching cycle). `ParityMode::Reference` is unchanged.

## 3. Area 2: `WillowInventory.InitializeAttributeSlots` and `InitializeAttributeSlotsForNameParts`

Supersedes the open questions and `NotRead` items in [NATIVE_INIT_ATTRIBUTE_SLOTS.md](NATIVE_INIT_ATTRIBUTE_SLOTS.md)
(sections 7 and 9).

### 3.1 Class coverage across all 15 `WillowInventory` classes

All 15 `WillowInventory` classes present in the cooked packages were checked for `GetInventoryDefinition`, regular part
list, name-part list, value pass, and runtime-skill overrides:

| Class group | Classes | `GetInventoryDefinition` | Part / name-part lists | Runtime-skill override |
|---|---|---|---|---|
| Base inventory | `Engine.WillowInventory`, `Engine.Weapon` | Logs pure-virtual, returns `None` | Logs pure-virtual, empty | Base (`BaseRange`, timed mode) |
| Weapons (4) | `WillowWeapon`, `WillowBuzzaxeWeapon`, `WillowTurretWeapon`, `WillowVehicleWeapon` | `DefinitionData.WeaponTypeDefinition` | 9 weapon parts, 2 weapon name parts | Base (`BaseRange`, timed mode) |
| Items (6) | `WillowItem`, `WillowEquipAbleItem`, `WillowShield`, `WillowClassMod`, `WillowGrenadeMod`, `WillowArtifact` | `DefinitionData.ItemDefinition` | 9 item parts, 2 item name parts | `WillowItem` override (default mode -> infinite) |
| Usable items (3) | `WillowUsableItem`, `WillowMissionItem`, `WillowUsableCustomizationItem` | `DefinitionData.ItemDefinition` | 9 item parts, 2 item name parts | `WillowUsableItem` override (default mode -> timed, duration 0.0) |

All 15 classes share one identical value-pass implementation (`UpdateAttributeSlotValues`). This retires the
"neither `WillowWeapon` nor `WillowItem`" unread-class guard in `crates/ow-inventory/src/equip/slots.rs`: base
`WillowInventory` and `Engine.Weapon` return `None` from `GetInventoryDefinition` and therefore hit the same
null-definition path described in section 3.2.

### 3.2 `IAS-NO-DEFINITION`: null definition is unguarded in native

Confirmed across both entry points:
- In `InitializeAttributeSlots`: definition upgrades skip a `None` definition, regular-part upgrades still inspect the
  parts, and then both the slot-write step (which reads `AttributeSlotMaxActivated` from `GetInventoryDefinition()`)
  and the value pass dereference `GetInventoryDefinition()` without a null check (null-pointer crash in the native
  executable).
- In `InitializeAttributeSlotsForNameParts`: the initial slot-seeding loop also dereferences `GetInventoryDefinition()`
  without a null check before reading `AttributeSlotMaxActivated`.
- Base `Engine.WillowInventory` and `Engine.Weapon` always return `None` from `GetInventoryDefinition()` and hit the
  exact same unguarded null dereference.

No valid game result exists when `GetInventoryDefinition()` is `None` (approved Hub ruling R1 in section 9: `VmError::Script`).

### 3.3 `IAS-BASE-GRADE-CONTEXT` and `IAS-VALUE-CONTEXT`: exact evaluation contexts

Instruction-level verification confirms the exact context arguments for every `AttributeInitializationData` evaluation
in the slot pipeline:

1. **`AttributeSlotBaseGrade`** (during definition, regular-part, and name-part upgrade passes): evaluated with
   **`(context = item, second_context = None)`**.
2. **`BaseModifierValue` and `PerGradeUpgrade`** (during the value pass): each is evaluated with
   **`(context = item, second_context = None)`**, strictly **after** `TempStatModifier` is updated for that slot.
   Updating `TempStatModifier` empties its modifier stack and writes `float(EffectGrade)` to both its current value
   and base value as plain field writes, with **zero** attribute-change notifications.
3. **`AttributeSlotEffectSkillDuration`** (when constructing a timed runtime skill): evaluated with
   **`(context = item, second_context = None)`**.

Context-dependent `AttributeInitializationData` (reading `BaseValueAttribute` or `InitializationDefinition`) is
therefore fully specified and can be evaluated in `ParityMode::Off` rather than refused under
`IAS-BASE-GRADE-CONTEXT` / `IAS-VALUE-CONTEXT` (subject to load-free preflight / write tracking).

### 3.4 `IAS-SLOT-SHAPE`: unpacked or duplicate activated slots

Both entry points handle non-packed or duplicate activated slots in `AttributeSlots` within `0..limit`
deterministically:

- **Write step (shared by both entry points):** The writer scans `AttributeSlots[0..limit]` in ascending index order to
  collect the distinct `SlotName` values of all activated slots (`bActivated == true`) into a kept-names set of size
  `K`, and initializes the write index `dest = K`. It then walks the working-set map of candidate slot records in
  first-found (insertion) order (no removals occur during slot collection). For each activated candidate whose
  `SlotName` is not yet in the kept-names set, it records `SlotName` in the kept-names set, copies the candidate record
  into `AttributeSlots[dest]` (overwriting whatever occupies index `dest`, even if an existing activated slot sits at
  `dest` because earlier slots were inactive or repeated a name), clamps `AttributeSlots[dest].EffectGrade` (checking
  `bEnforceMaximumGrade` first and `bEnforceMinimumGrade` second, so minimum wins when `MinimumGrade > MaximumGrade`),
  and increments `dest`, stopping as soon as `dest >= limit`.
- **Name-part seeding (`InitializeAttributeSlotsForNameParts`):** Seeding walks `AttributeSlots[0..limit]` in ascending
  index order and inserts each activated slot under its `SlotName` into the working-set map, overwriting any prior
  entry with the same key so that when two activated slots in `0..limit` share a `SlotName`, the highest-index
  activated slot is the one upgraded in place by name-part upgrades. In-place grade upgrades during the name-part pass
  are **not** re-clamped against `MinimumGrade`/`MaximumGrade`. When a name-part upgrade activates a new `SlotName` not
  already present in the working-set map, the effect definition lookup searches the inventory definition's
  `AttributeSlotEffects` and then the nine regular parts' `AttributeSlotEffects` only — never the name parts' own
  `AttributeSlotEffects`.

### 3.5 `IAS-ROUNDING-RANGE`: exact rounding and integer wrap rules

- **Base-grade rounding:** computes `2.0 * x + 0.5` in double precision, rounds to single precision, converts to a
  signed 32-bit integer using round-ties-to-even (producing the integer-indefinite sentinel `-2147483648` for NaN,
  infinities, or values outside `[-2147483648.0, 2147483648.0)`), and performs an arithmetic right shift by 1 bit
  (yielding `-1073741824` for integer-indefinite).
- **Grade accumulation and value-pass delta:** every grade addition and the value-pass difference `EffectGrade - 1`
  execute in wrapping two's-complement signed 32-bit integer arithmetic (no saturation, no trap).

Whether `ParityMode::Off` reproduces the native wrapping / integer-indefinite results or retains `IAS-ROUNDING-RANGE`
is settled by approved Hub ruling R2 (section 9): Off matches native.

### 3.6 `IAS-RUNTIME-SKILL`: exact construction, enums, and class overrides

Exact enum names and values from the cooked packages:
- `Engine.WillowInventoryDefinition.EAttributeSlotEffectMode`:
  - `0` = `ATTRSLOTEFFECTMODE_Default`
  - `1` = `ATTRSLOTEFFECTMODE_Timed`
  - `2` = `ATTRSLOTEFFECTMODE_Custom`
- `WillowGame.SkillDefinition.EEffectDurationType`:
  - `0` = `DURATION_Infinite`
  - `1` = `DURATION_Timed`
- `WillowGame.SkillDefinition.EEffectTarget`:
  - `0` = `TARGET_None`
  - `1` = `TARGET_Self`
  - `2` = `TARGET_Allies`
  - `3` = `TARGET_Enemies`
  - `4` = `TARGET_All`
  - `5` = `TARGET_Pets`

During `UpdateAttributeSlotValues`, when `Role == ROLE_Authority`, `def` is non-`None`, and
`def.AttributeSlotEffectMode != ATTRSLOTEFFECTMODE_Custom` (2), the value pass walks `AttributeSlots[0..limit]` in
ascending index order with a local `SkillDefinition` reference initially `None`. For each slot whose `bActivated`,
`bExternalSlot`, and `bRunEffectsAsSkill` flags are all true, it lazily constructs a fresh `WillowGame.SkillDefinition`
on the first qualifying slot via the class's virtual runtime-skill factory (outered to the inventory item `this`, with
`NAME_None` auto-generated naming, `RF_Transient` flag, and class defaults rather than a template), then appends a
populated `SkillEffectData` entry to `skill.SkillEffectDefinitions`:

- **Factory class behaviour:** The base factory (`WillowInventory`, `Weapon`, and all 4 `WillowWeapon` subclasses) sets
  `BaseRange = 1000000000.0`, and when `def.AttributeSlotEffectMode == ATTRSLOTEFFECTMODE_Timed` (1) sets
  `DurationType = DURATION_Timed` (1) and `InitialDuration = Evaluate(def.AttributeSlotEffectSkillDuration, item,
  None)`, otherwise leaving `DurationType` and `InitialDuration` at class defaults. The `WillowItem` override
  (`WillowItem`, `WillowEquipAbleItem`, `WillowShield`, `WillowClassMod`, `WillowGrenadeMod`, `WillowArtifact`) runs
  the base factory and, on `ATTRSLOTEFFECTMODE_Default` (0), sets `DurationType = DURATION_Infinite` (0). The
  `WillowUsableItem` override (`WillowUsableItem`, `WillowMissionItem`, `WillowUsableCustomizationItem`) runs the base
  factory and, on `ATTRSLOTEFFECTMODE_Default` (0), sets `DurationType = DURATION_Timed` (1) and `InitialDuration =
  0.0`.
- **Appended `SkillEffectData` fields:** Each qualifying slot appends a zero-initialized `SkillEffectData` entry with
  `AttributeToModify = slot.AttributeToModify`, `bIncludeSelfAsTarget = true`, `EffectTarget = TARGET_Allies` (2) when
  `slot.bIncludeAlliesAsTarget` is true else `TARGET_None` (0), `TargetInstanceDataName = slot.TargetInstanceDataName`,
  `ModifierType = slot.ModifierType`, `BaseModifierValue.BaseValueConstant = 1.0`,
  `BaseModifierValue.BaseValueAttribute = slot.ConstraintAttribute`, `BaseModifierValue.BaseValueScaleConstant =
  slot.ComputedModifierValue`, `GradeToStartApplyingEffect = 1`, and `PerGradeUpgradeInterval = 1`.
- **Commit and repeat-pass semantics:** Once the slot scan finishes, `item.RuntimeAttributeSlotSkill` is overwritten
  with the newly built skill only if at least one slot qualified; if no slot qualified or if
  `def.AttributeSlotEffectMode == ATTRSLOTEFFECTMODE_Custom` (2), no skill is created and `RuntimeAttributeSlotSkill`
  remains untouched. Because `InitializeAttributeSlots(true)` runs the value pass twice (once inside
  `InitializeAttributeSlotsForNameParts` and once after it), each pass starts with a fresh local `None` reference and
  constructs a brand-new transient `SkillDefinition`, replacing `RuntimeAttributeSlotSkill` on the second pass rather
  than mutating the first object.

### 3.7 `ParityMode::Off` contract

- Retire `IAS-SLOT-SHAPE`, `IAS-BASE-GRADE-CONTEXT`, `IAS-VALUE-CONTEXT`, `IAS-RUNTIME-SKILL`, and the non-weapon/item
  class refusal in favour of the exact rules above.
- Keep all planning write-free before the first heap mutation: check `GetInventoryDefinition()` first (`None` ->
  `VmError::Script` per R1), check residency of referenced definitions/parts/name-parts only as each is dereferenced,
  evaluate context-dependent `AttributeInitializationData` against the planned `TempStatModifier` state in memory
  (refusing unloaded lazy handles write-free before writing), and construct the fresh `RF_Transient` `SkillDefinition`
  (with outer = item) only in the commit phase once all planned reads and schema checks succeed.
- Keep `IAS-NO-DEFINITION` and `IAS-ROUNDING-RANGE` aligned with Hub rulings R1 and R2 (section 9).
  `ParityMode::Reference` is unchanged.

## 4. Area 3: `WillowWeapon.RecomputeNormalizedDamageValues`

Augments [NATIVE_INVENTORY_VALUE.md](NATIVE_INVENTORY_VALUE.md) section 5.

### 4.1 `WeaponTypeDefinition == None`

Confirmed unguarded in the native executable. `RecomputeNormalizedDamageValues` performs **no** null check on
`DefinitionData.WeaponTypeDefinition`. For the first normalized damage pair (instant-hit), it copies
`InstantHitDamageModifierStack` into `NormalizedInstantHitDamageModifierStack` as a plain array copy, then passes a
pointer derived from the null `WeaponTypeDefinition` directly to the `AttributeInitializationData` evaluator, which
dereferences it unconditionally (null-pointer crash). No valid game behaviour exists when `WeaponTypeDefinition` is
`None` (approved Hub ruling R1 in section 9: `VmError::Script`).

### 4.2 Notifications and stack combine precision

- **Zero attribute-change notifications:** Both array copies (`NormalizedInstantHitDamageModifierStack`,
  `NormalizedMeleeDamageModifierStack`) and all four float writes (`NormalizedInstantHitDamageBaseValue`,
  `NormalizedInstantHitDamage`, `NormalizedMeleeDamageBaseValue`, `NormalizedMeleeDamage`) are plain property writes.
  Neither array copy nor float write fires an attribute-change notification.
- **Exact stack combine precision:** The native stack-combine helper iterates the copied stack in index order:
  - each element is dereferenced unguarded in native (port skips `None` elements as a safety check, or treats invalid
    entries as a data error);
  - `MT_Scale` (`0`): values strictly greater than `0.0` accumulate into `pos_scale` in **single precision**; values
    less than or equal to `0.0` accumulate into `neg_scale` in **single precision**;
  - `MT_PreAdd` (`1`): accumulates into `pre_add` in **single precision**;
  - `MT_PostAdd` (`2`): accumulates into `post_add` in **single precision**;
  - any modifier type outside `0..=2` is ignored;
  - the final value is computed in **double precision** as
    `((pre_add + base) * ((pos_scale + 1.0) / (1.0 - neg_scale)) + post_add)` and rounded to **single precision** when
    written to the output property.

### 4.3 `ParityMode::Off` contract

- Match the exact single-precision accumulation plus double-precision final formula (rounded to single precision) and
  plain property writes with zero attribute-change notifications.
- Preflight `WeaponTypeDefinition` (returning `VmError::Script` when `None` per Hub ruling R1, and checking residency
  only on dereference) plus residency and declared fields of all referenced modifier entries in both stacks before
  performing the first normalized-damage array or float write. `ParityMode::Reference` is unchanged.

## 5. Area 4: `WillowWeapon.CacheWeaponCard`

Supersedes the open questions and `NotRead` items in
[NATIVE_CACHE_WEAPON_CARD_BODY.md](NATIVE_CACHE_WEAPON_CARD_BODY.md) and
[NATIVE_CARD_BODY_REST.md](NATIVE_CARD_BODY_REST.md). **Note three corrections** to earlier open-question hypotheses
in `NATIVE_CARD_BODY_REST.md`: (a) the remap default context is `WorldInfo.GRI`, not the first local player's
controller; (b) display rounding arithmetic is single precision, not double precision; (c) in the unstable sort, the
left cursor skips NaN priorities rather than stopping at them.

### 5.1 Class coverage and status-effect presentation path

- All four `WillowWeapon` classes (`WillowWeapon`, `WillowBuzzaxeWeapon`, `WillowTurretWeapon`, `WillowVehicleWeapon`)
  share the exact same `CacheWeaponCard` body.
- The status-effect presentation class check matches exact class
  `WillowGame.WeaponStatusEffectAttributePresentationDefinition` (and subclasses via standard `IsA` hierarchy check).

### 5.2 `VISIT`: every legal visited definition class is covered

In `WillowGame.WeaponDefinitionData`:
- `WeaponTypeDefinition` is declared as `WillowGame.WeaponTypeDefinition`. Its three cooked subclasses
  (`BuzzaxeWeaponTypeDefinition`, `TurretWeaponTypeDefinition`, `VehicleWeaponTypeDefinition`) are script-only with no
  native overrides and inherit `WeaponTypeDefinition`'s card-visit implementation directly.
- All nine regular part slots are declared as `WillowGame.WeaponPartDefinition`.
- `PrefixPartDefinition` and `TitlePartDefinition` are declared as `WillowGame.WeaponNamePartDefinition`, whose
  card-visit implementation delegates directly to `WeaponPartDefinition`'s card visit.
- Neither `Engine.WillowInventoryDefinition` nor `Engine.WillowInventoryPartDefinition` declares these card-visit
  virtuals.

Because UE3's property system cannot place any other class into those twelve slots, no unread legal visit class
exists. `VISIT` can be retired: any object in those slots that is neither a `WeaponTypeDefinition` (for the type slot)
nor a `WeaponPartDefinition` / `WeaponNamePartDefinition` (for the part/name-part slots) is a schema/type violation
(`VmError::Script`), not an unread native rule.

### 5.3 `UNORDERED`: exact NaN behaviour in the sort and threshold filter

Instruction-level inspection of the card sort and threshold filter corrects `NATIVE_CARD_BODY_REST.md` section 2.3:

- **Sort comparison (`diff = pivot - candidate` in single precision):**
  - **Left cursor** advances while `diff <= 0.0` **or `diff` is NaN** (unordered). That is, the left cursor **skips
    over NaN** priorities (correcting `NATIVE_CARD_BODY_REST.md` section 2.3, which hypothesized the left cursor stopped
    at NaN).
  - **Right cursor** advances while `diff > 0.0` (strictly ordered). A NaN priority (or any value greater than or equal
    to `pivot`) **stops** the right cursor.
  - **Small-range selection sort (sub-range length at most 8):** updates the tracked minimum index `low` only when
    `priority(low) - priority(i) > 0.0` (strictly ordered). A NaN candidate never replaces `low`; if `low` starts at a
    NaN entry, it remains `low` for the entire pass and is swapped to the end of that sub-range.
- **Threshold filter:** an entry is skipped only when `0.0001 > double(priority)` (strictly ordered). Consequently, a
  **NaN priority passes the filter** in the native executable and is appended to the card.

Whether `ParityMode::Off` reproduces this exact NaN behaviour or retains `UNORDERED` as a port restriction is settled
by approved Hub ruling R3 (section 9): Off matches native.

### 5.4 `REMAP_CONTEXT`: exact default context and remap arithmetic

**Correction to `NATIVE_CARD_BODY_REST.md` open question 1:** when `bValueRemappingEnabled` is true,
`bDisplayAsPercentage` is false, and `RemappingData.bUseContextOverride` is false, the native does **not** look up the
first local player's controller. It fetches the current world's `WorldInfo` and reads **`WorldInfo.GRI`**
(`GameReplicationInfo`), passing that object (or `None` if `WorldInfo` or `GRI` is `None`) as the context for all four
`RemappingData` `AttributeInitializationData` evaluations (`InputRangeMin`, `InputRangeMax`, `OutputRangeMin`,
`OutputRangeMax`).

When `RemappingData.bUseContextOverride` is true, the native passes the caller's context parameter directly (which
`CacheWeaponCard` passes as `None`).

Exact remap arithmetic (with evaluated bounds `a`, `b`, `c`, `d` in single precision):
- clamp input `x` to `[a, b]` using single-precision ordered comparisons (`a` when `x < a`, else `b` when `x > b`,
  else `x`);
- if `a < b` (or if `a`/`b` is unordered NaN, because the guard branches only on ordered `a >= b`), compute
  `slope = (d - c) / (b - a)` in **single precision**, then compute `((clamped - a) * slope + c)` in **double
  precision** and round to **single precision** on return;
- if `a >= b` (ordered), return `c`.

### 5.5 `PRECISION`, `RANGE`, and `CUTOFF`: exact display rounding and cutoff test

Instruction-level inspection settles all three remaining `NotRead` guards in `NATIVE_CARD_BODY_REST.md` section 3:

1. **Percentage scaling:** when `bDisplayAsPercentage` is true, `w = v * 100.0` in **single precision** (not double).
2. **Rounding modes (`EAttributeRoundingMode`):** all intermediate rounding arithmetic is **single precision**, with
   half-step integer conversion via round-ties-to-even to signed 32-bit integer followed by arithmetic right shift by 1
   bit (producing `-2147483648` before shift and `-1073741824` after shift for NaN, infinities, or out-of-range inputs
   outside `[-2147483648.0, 2147483648.0)`):
   - **Mode 0 (`ATTRROUNDING_Float`):** clamp `Precision` to `0..=10`; let `scale = float(10^Precision)` (single
     precision); compute `t = scale * w + 0.5` in **single precision** (rounded to single precision before the next
     step); compute `s = t * 2.0 - 0.5` in **single precision**; let `n = round_ties_even_to_i32(s) >> 1`; return
     `float(double(n) / double(scale))` (double-precision division rounded to single precision).
   - **Mode 1 (`ATTRROUNDING_IntRound`):** compute `s = w * 2.0 + 0.5` in **single precision**; let
     `n = round_ties_even_to_i32(s) >> 1`; return `float(n)`.
   - **Mode 2 (`ATTRROUNDING_IntFloor`):** compute `s = w * 2.0 - 0.5` in **single precision**; let
     `n = round_ties_even_to_i32(s) >> 1`; return `float(n)`.
   - **Mode 3 (`ATTRROUNDING_IntCeil`):** compute `s = -0.5 - (w * 2.0)` in **single precision**; let
     `n = -(round_ties_even_to_i32(s) >> 1)` (note: negating `-1073741824` produces `+1073741824`); return `float(n)`.
   - **Any mode `> 3`:** return `w` unchanged.
3. **Display cutoff (`CUTOFF`):** in `CacheWeaponCard`, `bShouldDisplay` is set to **`false`** if and only if
   `1e-8f > abs(displayed)` (strictly ordered in **single precision**), and **`true`** otherwise — including when
   `abs(displayed) == 1e-8f` or when `displayed` is NaN.

### 5.6 `ParityMode::Off` contract

- Retire `VISIT`, `REMAP_CONTEXT`, `PRECISION`, and `CUTOFF` in favour of the exact rules above.
- For `REMAP_CONTEXT`: resolve `WorldInfo.GRI` from the world's `WorldInfo` service/object only when remapping with
  `bUseContextOverride == false` (if the world has no `WorldInfo` layer installed, surface `NotYet` (`LayerAbsent`)
  rather than `NotRead`; if `WorldInfo` exists with `GRI == None`, pass `None`). Check residency of visited definition,
  part, name-part, and `GRI` objects only as each is dereferenced.
- Keep `RANGE` and `UNORDERED` aligned with Hub rulings R2 and R3 (section 9).
- All calculations still complete before the first card write, preserving the clean-room preflight and partial-write
  contract. `ParityMode::Reference` is unchanged.

## 6. Area 5: `SkeletalMeshComponent.SetAnimTreeTemplate`

Supersedes the unread teardown and template-install items in
[NATIVE_SET_ANIM_TREE_TEMPLATE.md](NATIVE_SET_ANIM_TREE_TEMPLATE.md) sections 3 and 4.

### 6.1 `TICK_NODES`: non-empty `AnimTickArray` during teardown

During `ClearAnimTree` (before the registry walk and before clearing `Animations`), teardown walks
`component.AnimTickArray` in ascending index order. For every non-`None` entry that is an `Engine.AnimNodeSequence` (or
subclass) with a non-`None` `ActiveCameraAnimInstance`, it runs `AnimNodeSequence.StopCameraAnim()`: that calls
`ActiveCameraAnimInstance.Stop(bImmediate = true)` (terminating `InterpGroupInst` when both `InterpGroupInst` and its
`Group` are non-`None`, setting `bFinished = true`, and clearing `MoveTrack`, `MoveInst`, and `SourceAnimNode` to
`None`), sets `ActiveCameraAnimInstance.bAutoReleaseWhenFinished = true`, and clears `node.ActiveCameraAnimInstance =
None`. Non-`AnimNodeSequence` nodes and sequence nodes with `ActiveCameraAnimInstance == None` are untouched.

### 6.2 `REGISTRY_ENTRY`: engine-wide pooled `AnimNodeSequence` registry during teardown

**Identity and adders:** The global registry walked during teardown is the engine's global **pooled
`AnimNodeSequence` registry**, used exclusively by `Engine.AnimNodeSlot` custom-animation playback (`PlayCustomAnim`,
`TickChildWeights`, `TickAnim`) to allocate, track, and recycle pooled `AnimNodeSequence` children attached under
`AnimNodeSlot.Children[1..]`. Each registry slot holds a node reference (`AnimNodeSequence`) and a pool state (`0` =
free in pool, `2` = active in an `AnimNodeSlot`, `3` = detached / pending return to pool).

During `ClearAnimTree`, two sequential passes scan the registry in ascending index order:

- **Pass 1 (`State == 2`, active slots):** For every entry with `State == 2` whose `Node.SkelComponent == component`,
  teardown scans `Node.ParentNodes` in ascending order; for each parent that is an `Engine.AnimNodeSlot` (or subclass),
  it finds the **first** entry in `parent.Children` whose `Anim == Node`, clears `child.Anim = None`,
  `child.bMirrorSkeleton = false`, and `child.bIsAdditive = false` (stopping the inner scan at that first match), and
  transitions the registry entry's `State` from `2` to `3`.
- **Pass 2 (`State == 3`, detached slots — runs immediately after Pass 1, so entries moved `2 -> 3` also run Pass 2):**
  For every entry with `State == 3` whose `Node.SkelComponent == component`, teardown sets `State = 0` (free), resets
  `entry.Node` (invoking `SetAnim(NAME_None)` to clear `AnimSeqName` and cached `AnimSeq`, clearing `SkelComponent`,
  `ActiveCameraAnimInstance`, `ParentNodes`, `MetaDataSkelControlList`, playback state, `bPlaying`, `bRelevant`,
  `bJustBecameRelevant`, `bTickDuringPausedAnims`, and `bDisableCaching`, and zeroing `CurrentTime`, `PreviousTime`,
  and `NodeTotalWeight`), and — when `component` is non-`None` and `component.Animations` is an `Engine.AnimTree` (or
  subclass) — walks `Animations.AnimGroups` to clear matching `SynchMaster`/`NotifyMaster` references to `None` and
  zero `SynchPctPosition`.

### 6.3 `CURRENT_TREE`: non-`None` `Animations` during teardown

After the registry passes, teardown calls virtual `GetAnimTree()` on `component.Animations` (`Engine.AnimTree` and
subclasses return `this`; other `Engine.AnimNode` subclasses return `None`) and, when non-`None`, invokes a hook that
is an **empty no-op** (immediate return; zero writes, zero side effects). It then performs the teardown writes already
recorded in `NATIVE_SET_ANIM_TREE_TEMPLATE.md`: setting `bAnimTreeInitialised = false` and `Animations = None`, and
emptying `AnimTickArray`, `AnimAlwaysTickArray`, `SkelControlTickArray`, `MorphTargetIndexMap`, `ActiveMorphs`, and
`ActiveCurveMorphs`.

### 6.4 `WITH_TEMPLATE`: installing a non-`None` `NewTemplate`

Once `ClearAnimTree` completes, `SetAnimTreeTemplate` unconditionally clears
`component.bForceNonThreadedSkelUpdate = false`.

- **When `NewTemplate` is `None`:** sets `component.AnimTreeTemplate = None` and proceeds directly to the final
  `Owner.AnimTreeUpdated(component)` event (when `component.Owner` is non-`None`).
- **When `NewTemplate` is non-`None`:** chooses the instantiation outer (`UWorld` when `NewTemplate.bEnablePooling` is
  true, else `component`) and obtains an `AnimTree` instance:
  - *Pool hit path (`bEnablePooling == true`):* searches the world's `AnimTreePool` for a pooled `AnimTree` whose
    `AnimTreeTemplate == NewTemplate`. When found, pops it and checks that its node, morph-node, and skel-control
    counts match `NewTemplate`; on a match, re-initializes each node from the matching template node and reuses the
    tree, otherwise discards the mismatch and falls through to fresh instantiation.
  - *Fresh instantiation path:* constructs a new `AnimTree` of `NewTemplate`'s exact class (preserving
    `WillowGame.WillowAnimTree` for `WillowAnimTree` templates) with the chosen outer; sets its `AnimTreeTemplate` to
    `NewTemplate.AnimTreeTemplate` when non-`None` else `NewTemplate`; duplicates every reachable `AnimNode`,
    `MorphNodeBase`, and `SkelControlBase` outered to the new tree; remaps all internal `Children`, `ParentNodes`,
    `SkelControlLists`, and `RootMorphNodes` references to the duplicated instances; and copies `bRebuildAnimTickArray`.
- **Tree attachment and `InitAnimTree(bForceReinit = true)`:** stores the resulting tree in `component.Animations`. If
  instantiation returned `None`, sets `component.AnimTreeTemplate = None`; otherwise sets `component.AnimTreeTemplate =
  NewTemplate` and runs `InitAnimTree(true)`. Unless `component.Animations` is `None` or `component.ParentAnimComponent`
  is non-`None`, `InitAnimTree(true)` clears `Children[1..]` on every `AnimNodeSlot` and clears `bRebuildAnimTickArray`
  when `bRebuildAnimTickArray` is set; rebuilds `ParentNodes` and sets `bParentNodeArrayBuilt = true` when not already
  built (or when rebuilding); increments the component's tick tag and rebuilds `component.AnimTickArray` in reachable
  tree order (updating `SkelComponent`, `NodeTickTag`, `TickArrayIndex`, cached `AnimTree.AnimTickArray`,
  `AnimTickRelevancyArray`, `AnimTickWeightsArray`, and calling each node's virtual `InitAnim(component, parent)`);
  rebuilds `MorphTargetIndexMap` from `component.MorphSets` (when `SkeletalMesh` matches), initializes reachable morph
  nodes, and rebuilds `SkelControlIndex`, `PostPhysSkelControlIndex`, and `SkelControlTickArray` from
  `AnimTree.SkelControlLists` (when `SkeletalMesh` is non-`None`); dispatches script event
  **`Owner.PostInitAnimTree(component)`** when `component.Animations` is an `AnimTree` and `component.Owner` is
  non-`None`; and finally sets `component.bAnimTreeInitialised = true`.
- **Completion event:** regardless of whether `NewTemplate` was `None` or non-`None`, whenever `component.Owner` is
  non-`None`, `SetAnimTreeTemplate` finishes by dispatching script event **`Owner.AnimTreeUpdated(component)`**.

### 6.5 Script event overrides in the cooked packages

Census across all nine cooked script packages:
- **`PostInitAnimTree(SkeletalMeshComponent SkelComp)`:** declared on `Engine.Actor` and overridden by `Engine.Pawn`,
  `Engine.SkeletalMeshActorMAT`, `Engine.SVehicle`, and **`WillowGame.WillowPlayerPawn`** (which caches weapon/pawn
  anim nodes during Maya's pawn and weapon setup).
- **`AnimTreeUpdated(SkeletalMeshComponent SkelComp)`:** declared only on `Engine.Actor` (empty body); zero overrides
  across all nine cooked script packages.

### 6.6 `ParityMode::Off` contract

- **`CURRENT_TREE`** can be retired immediately: `GetAnimTree()`'s teardown hook is a pure no-op, so a non-`None`
  `Animations` needs no refusal once `TICK_NODES` and `REGISTRY_ENTRY` are handled.
- **`TICK_NODES`** can be retired by implementing the `AnimNodeSequence.StopCameraAnim()` / `CameraAnimInst.Stop(true)`
  teardown sequence over `AnimTickArray` (with schema and residency validation before the first write; if an
  `InterpGroupInst` with a non-`None` `Group` requires an unported Matinee teardown layer, keep a narrow write-free
  `NotYet` preflight refusal for that non-`None` group case).
- **`REGISTRY_ENTRY`** can be retired by extending `ComponentRegistry` from bare node references to entries pairing the
  node reference with its pool state (with `AnimNodeSlot` pool allocation adding entries when ported) and executing
  Pass 1 (`state == 2`) then Pass 2 (`state == 3`) in order.
- **`WITH_TEMPLATE`** can be implemented in Off by clearing `bForceNonThreadedSkelUpdate`, duplicating the template
  tree (with an optional world `AnimTreePool` service for `bEnablePooling == true`), running `InitAnimTree(true)`
  (including node `InitAnim`, `SkelControlTickArray`, morph map, and `Owner.PostInitAnimTree(component)`), setting
  `bAnimTreeInitialised = true`, and finishing with `Owner.AnimTreeUpdated(component)`. Any per-node `InitAnim`
  subclass override not yet ported should surface its own narrow `NotYet` (`NotRead`) rather than blocking the whole
  template path.
- **Preflight and `after_partial_writes` discipline:** preflight schema and residency checks for `ClearAnimTree`
  (`AnimTickArray` camera-anim instances, `InterpGroupInst.Group`, `ComponentRegistry` entries, and `NewTemplate` root
  residency when non-`None`) before the first mutation so pure preflight refusals remain write-free. Because
  `ClearAnimTree` mutates the component and registry before `NewTemplate` duplication, `InitAnimTree(true)`,
  `Owner.PostInitAnimTree`, and `Owner.AnimTreeUpdated` run, any refusal raised after `ClearAnimTree` (or after an
  earlier node's `InitAnim` or callback) has mutated state must carry `after_partial_writes`.
- `bForceNonThreadedSkelUpdate = false` should also be written on the `NewTemplate == None` path (it runs
  unconditionally right after `ClearAnimTree` in the native). `ParityMode::Reference` is unchanged.

## 7. Synthetic test oracle checklist (for implementers)

1. **`InventoryActors` / `ItemActors`:**
   - `BaseClass == None` resolves `Engine.Inventory` for both iterators; rejects an entry that is not an `Inventory`
     subclass and accepts `WillowWeapon` / `WillowItem` subclasses.
   - `InventoryActors` stops after 100 examined entries (including a 3-node cycle repeating up to 100 examinations);
     `ItemActors` stops after 101 skipped entries while yielding more than 100 matching entries on an acyclic chain.
   - Natural termination writes `None` to `out`; `break` leaves `out` holding the last yielded entry.
   - `bDeleteMe` true is **not** skipped by either iterator; `bOnlyReadied == true` filters strictly on `bReadied`.
2. **`InitializeAttributeSlots` / `InitializeAttributeSlotsForNameParts`:**
   - All 4 `WillowWeapon` classes use weapon lists + base runtime skill; all 6 non-usable `WillowItem` classes set
     `DURATION_Infinite` on `ATTRSLOTEFFECTMODE_Default`; all 3 `WillowUsableItem` classes set `DURATION_Timed` and
     `InitialDuration = 0.0` on `ATTRSLOTEFFECTMODE_Default`; `ATTRSLOTEFFECTMODE_Timed` evaluates
     `AttributeSlotEffectSkillDuration` with `(item, None)`.
   - Context-dependent `AttributeSlotBaseGrade`, `BaseModifierValue`, and `PerGradeUpgrade` read from `item`, with
     `TempStatModifier` updated (stack cleared, value/base set to `float(EffectGrade)`, zero notifications) before
     `BaseModifierValue`/`PerGradeUpgrade` evaluate.
   - Unpacked/duplicate activated slots: `dest` starts at count of distinct activated `SlotName`s in `0..limit` and
     overwrites `AttributeSlots[dest]`; name-part seeding overwrites duplicate keys so the highest-index activated
     slot is updated in place without re-clamping.
   - Runtime skill: fresh `RF_Transient` `SkillDefinition` outered to `item` with `NAME_None`; `SkillEffectData` fields
     match section 3.6; `ATTRSLOTEFFECTMODE_Custom` creates nothing; `InitializeAttributeSlots(true)` constructs a
     fresh skill on each of its two value passes.
3. **`RecomputeNormalizedDamageValues`:**
   - Stack combine accumulates positive scales, non-positive scales, pre-add, and post-add in single precision and
     computes the final formula in double precision rounded to single precision; zero attribute-change notifications.
   - `WeaponTypeDefinition == None` handled per Hub ruling R1 before any write.
4. **`CacheWeaponCard`:**
   - `WeaponTypeDefinition` (and `Buzzaxe`/`Turret`/`Vehicle` subclasses), `WeaponPartDefinition`, and
     `WeaponNamePartDefinition` visit cleanly; any unrelated class in a definition slot returns `VmError::Script`.
   - Remapping with `bUseContextOverride == false` evaluates all four bounds against `WorldInfo.GRI` (and `None` when
     `GRI` is `None`); `bUseContextOverride == true` evaluates against `None`.
   - Single-precision percent scaling and modes 0–3 rounding match boundary values where single-precision
     `scale * w + 0.5` differs from double precision; mode 0 divides in double precision before rounding to single.
   - Cutoff `1e-8f`: `abs(displayed) == 1e-8f` sets `bShouldDisplay = true`; `abs(displayed) < 1e-8f` sets `false`;
     NaN sets `true`.
   - NaN sort/filter behavior tested per Hub ruling R3.
5. **`SetAnimTreeTemplate`:**
   - `AnimTickArray` containing an `AnimNodeSequence` with `ActiveCameraAnimInstance != None` stops the instance
     (`bFinished = true`, `bAutoReleaseWhenFinished = true`, clears `MoveTrack`/`MoveInst`/`SourceAnimNode` and
     `ActiveCameraAnimInstance`) while leaving other nodes untouched.
   - `ComponentRegistry` entries for the target component with `state == 2` unlink from `AnimNodeSlot.Children` (first
     matching child only), transition `2 -> 3`, and immediately run Pass 2 (`state = 0`, reset node fields, clear
     matching `AnimGroups.SynchMaster`/`NotifyMaster` and zero `SynchPctPosition`); entries for other components are
     untouched.
   - Non-`None` `Animations` clears cleanly with no refusal; `bForceNonThreadedSkelUpdate` is cleared.
   - Non-`None` `NewTemplate` duplicates tree/nodes/morphs/skel-controls, runs `InitAnimTree(true)` including
     `Owner.PostInitAnimTree(component)`, sets `bAnimTreeInitialised = true`, and dispatches
     `Owner.AnimTreeUpdated(component)` last.
   - Preflight vs partial writes: a non-`None` `InterpGroupInst.Group` refuses write-free before `ClearAnimTree`
     mutates the component, whereas an unported per-node `InitAnim` override or callback refusal raised after
     `ClearAnimTree` has committed carries `after_partial_writes`.

## 8. Live `bl-sdk` confirmation checklist (RTSE way)

None of the rules above have been confirmed in the running game (no live session was granted). Future live checks:

1. **`InventoryActors` / `ItemActors`:** on Maya in Sanctuary with weapons and items, call both iterators with
   `BaseClass = None` and confirm returned classes (`Engine.Inventory` filter), compare `InventoryChain` (FIFO) vs
   `ItemChain` (LIFO) order after picking up two items, and verify `out` after natural end vs `break`.
2. **`InitializeAttributeSlots` / runtime skill:** inspect a spawned `WillowWeapon`, `WillowShield`/`WillowClassMod`,
   and `WillowUsableItem` with external run-as-skill slots; verify `RuntimeAttributeSlotSkill`'s `Outer`, `RF_Transient`
   flag, `BaseRange`, `DurationType`, `InitialDuration`, and `SkillEffectDefinitions` entries, plus `TempStatModifier`
   value and stack state during `UpdateAttributeSlotValues`.
3. **`RecomputeNormalizedDamageValues`:** read a spawned weapon's `InstantHitDamageModifierStack` /
   `MeleeDamageModifierStack` and compare `NormalizedInstantHitDamage` / `NormalizedMeleeDamage` against the single-
   accumulation / double-final combine formula.
4. **`CacheWeaponCard`:** inspect a weapon with a remapped `AttributePresentationDefinition`
   (`bUseContextOverride == false`) to confirm `WorldInfo.GRI` is the context; verify single-precision mode 0–3
   rounding and the `1e-8f` `bShouldDisplay` cutoff on a near-zero stat.
5. **`SetAnimTreeTemplate`:** hook `WillowPlayerPawn.PostInitAnimTree` and `Actor.AnimTreeUpdated` during weapon
   equip / pickup mesh creation to confirm call order (`PostInitAnimTree` inside `InitAnimTree` before
   `AnimTreeUpdated`), `bForceNonThreadedSkelUpdate` clearing, and `AnimNodeSlot` pooled sequence reset on template
   swap.

## 9. Settled Hub rulings (2026-12-04, decision `2026-12-04-42`)

No unread native gaps remain in the five scoped areas of `crates/ow-inventory/`. All three rulings below are approved
for `ParityMode::Off` only (`ParityMode::Reference` unchanged; every rule remains **UNVERIFIED** in game):

- **R1 (unguarded null definitions, `slots.rs` `IAS-NO-DEFINITION` and `value.rs` `WeaponTypeDefinition == None`):**
  **Approved: `VmError::Script` data error before any write.** Native dereferences null unguarded (crash); Off retires
  `NotRead` and returns `VmError::Script` (never emulates a crash or invents a silent zero).
- **R2 (integer wrap and float-to-int indefinite, `slots.rs` `IAS-ROUNDING-RANGE` and `card.rs` `RANGE`):**
  **Approved: match native in Off.** Off reproduces 32-bit two's-complement grade wrap and the x86 float-to-int
  indefinite value `-2147483648` (`>> 1 = -1073741824`, negated to `+1073741824` in card rounding mode 3), retiring
  `IAS-ROUNDING-RANGE` and `RANGE` in Off.
- **R3 (NaN card priority, `card.rs` `UNORDERED`):**
  **Approved: match native in Off.** Off reproduces the native NaN sort (left cursor skips NaN, right cursor stops at
  NaN, selection sort keeps initial NaN as `low`) and `0.0001 > double(priority)` filter (passes NaN), retiring
  `UNORDERED` in Off.
