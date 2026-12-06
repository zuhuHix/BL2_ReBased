## 2026-12-04: Record remaining ow-inventory equip, iterator, and anim-tree native gaps

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-INVENTORY-EQUIP-AND-ANIM-TREE` (docs only, clean
room). Record: [NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md](../../verification/NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md).
Status: UNVERIFIED in the running game (static Ghidra 12.1.4 headless and cooked-package analysis only).

## Context

Five areas in `crates/ow-inventory/` still carried `NotYet` (`NotRead`) guards for unread native rules needed for
Maya's weapons, equip/card flow, L3/L5 `InventoryActors`/`ItemActors`, and `SkeletalMeshComponent.SetAnimTreeTemplate`:

1. `manager/inventory_actors.rs` and `manager.rs`: `InventoryActors` / `ItemActors` fallback when `BaseClass == None`,
   per-entry flags, iteration caps, cycle behaviour, `out` variable handling, and `AddInventory` chain order.
2. `equip/slots.rs`: `IAS-NO-DEFINITION`, `IAS-SLOT-SHAPE`, `IAS-BASE-GRADE-CONTEXT`, `IAS-VALUE-CONTEXT`,
   `IAS-ROUNDING-RANGE`, `IAS-RUNTIME-SKILL`, and non-weapon/item `WillowInventory` classes.
3. `equip/value.rs`: `WillowWeapon.RecomputeNormalizedDamageValues` when `WeaponTypeDefinition == None`,
   attribute-change notifications, and stack combine precision.
4. `equip/card.rs`: `VISIT`, `UNORDERED`, `REMAP_CONTEXT`, `RANGE`, `PRECISION`, `CUTOFF`, and the status-effect
   presentation class path.
5. `anim_tree.rs`: `SkeletalMeshComponent.SetAnimTreeTemplate` teardown (`TICK_NODES`, `REGISTRY_ENTRY`,
   `CURRENT_TREE`), template installation (`WITH_TEMPLATE`), and `Owner` event overrides.

## Decision

Record the clean-room native rules, `ParityMode::Off` preflight contracts, synthetic test oracles, and live `bl-sdk`
confirmation checks in
[NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md](../../verification/NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md), with
`ParityMode::Reference` unchanged and zero production code changes in this lane:

1. **`InventoryActors` and `ItemActors`:** Both resolve `BaseClass == None` to `Engine.Inventory` (if that class were
   absent, both skip the class test). Neither inspects `bDeleteMe` or pending-kill flags. `InventoryActors` caps total
   examined entries at 100 (terminating cycles after 100 examinations); `ItemActors` caps only skipped entries at 100
   with no revisit check or yield cap (existing port revisit / `MAX_CHAIN` checks remain safety bounds). Both write the
   matched entry to `out` and advance the cursor before running the body, write `None` on natural end, and leave the
   last yielded entry on `break`. `Engine.InventoryManager.AddInventory` appends to `InventoryChain` (FIFO);
   `WillowInventoryManager.AddInventory` prepends to `ItemChain` (LIFO).
2. **`InitializeAttributeSlots` and `InitializeAttributeSlotsForNameParts`:** All 15 cooked `WillowInventory` classes
   are accounted for (base `WillowInventory`/`Weapon` return `None` from `GetInventoryDefinition`; all 4 weapon classes
   share weapon lists and base runtime skill; all 6 non-usable item classes override default runtime-skill mode to
   `DURATION_Infinite`; all 3 usable item classes override default mode to `DURATION_Timed` with `InitialDuration =
   0.0`; all 15 share one value pass). `GetInventoryDefinition() == None` is an unguarded null dereference (Hub ruling
   R1). `AttributeSlotBaseGrade`, `BaseModifierValue`, `PerGradeUpgrade`, and `AttributeSlotEffectSkillDuration` all
   evaluate with `(item, None)`, with `TempStatModifier` updated (stack emptied, value/base set to float `EffectGrade`,
   zero notifications) strictly before `BaseModifierValue`/`PerGradeUpgrade`. Unpacked/duplicate activated slots set
   write destination `dest` to the count of distinct activated `SlotName`s in `0..limit` and overwrite
   `AttributeSlots[dest]`; name-part seeding overwrites duplicate keys so the highest-index activated slot is updated in
   place without re-clamping. Runtime skills construct a fresh transient `WillowGame.SkillDefinition` outered to
   the item with auto-generated naming, `BaseRange = 1,000,000,000.0`, and populated `SkillEffectDefinitions` (skipped on
   `ATTRSLOTEFFECTMODE_Custom`). Base-grade rounding and grade arithmetic use signed 32-bit wrap / integer-indefinite
   `-2147483648` shifted right by 1 to `-1073741824` (Hub ruling R2).
3. **`RecomputeNormalizedDamageValues`:** `WeaponTypeDefinition == None` is an unguarded null dereference after copying
   `InstantHitDamageModifierStack` (Hub ruling R1). All writes are plain property writes with zero attribute-change
   notifications. The stack combine accumulates positive scales, non-positive scales, pre-add, and post-add in single
   precision and computes the final formula in double precision rounded to single precision.
4. **`CacheWeaponCard`:** All 4 weapon classes share one body; status-effect matching checks
   `WillowGame.WeaponStatusEffectAttributePresentationDefinition`. `VISIT` is retired: `WeaponDefinitionData` permits
   only `WeaponTypeDefinition` (its 3 subclasses inherit its visit), `WeaponPartDefinition`, and
   `WeaponNamePartDefinition` (delegates to `WeaponPartDefinition`), so any other class is `VmError::Script`. Three
   open-question hypotheses in `NATIVE_CARD_BODY_REST.md` are corrected: (a) `REMAP_CONTEXT` default context is
   `WorldInfo.GRI` (not the first local player's controller), with single-precision slope and double-precision
   interpolation rounded to single precision; (b) percentage scaling and rounding modes 0–3 run in single precision
   (mode 0 computes single-precision `scale * w + 0.5` before `* 2.0 - 0.5`, then divides in double precision rounded to
   single precision), retiring `PRECISION`, and `CUTOFF` sets `bShouldDisplay = false` only on ordered
   `1e-8f > abs(displayed)` (single precision); (c) in the unstable sort, the left cursor skips NaN while the right
   cursor stops at NaN, and the `0.0001` threshold filter passes NaN (Hub ruling R3).
5. **`SkeletalMeshComponent.SetAnimTreeTemplate`:** `CURRENT_TREE` is retired (the `GetAnimTree()` teardown hook is an
   empty no-op). `TICK_NODES` calls `AnimNodeSequence.StopCameraAnim()` (`CameraAnimInst.Stop(true)`,
   `bAutoReleaseWhenFinished = true`, clearing `ActiveCameraAnimInstance`) on sequence nodes in `AnimTickArray`.
   `REGISTRY_ENTRY` walks the global pooled `AnimNodeSequence` registry (populated by `AnimNodeSlot` custom-anim
   playback): Pass 1 (`state == 2`) detaches matching nodes from `AnimNodeSlot.Children` (first matching child) and
   moves `state` to `3`; Pass 2 (`state == 3`) frees `state = 0`, resets the sequence node, and clears matching
   `AnimGroups` `SynchMaster`/`NotifyMaster` with `SynchPctPosition = 0.0`. After teardown,
   `bForceNonThreadedSkelUpdate` is cleared; a non-`None` `NewTemplate` checks the world's `AnimTreePool` when
   `bEnablePooling` is set or instantiates a fresh tree duplicating reachable nodes/morphs/skel-controls, runs
   `InitAnimTree(true)` (including `Owner.PostInitAnimTree(component)`, overridden by `WillowPlayerPawn`), sets
   `bAnimTreeInitialised = true`, and finishes with `Owner.AnimTreeUpdated(component)` (empty on `Engine.Actor`, zero
   overrides in cooked packages).

## Consequences

- Supplies clean-room evidence and contracts for the remaining `NotRead` native analysis gaps across
  `crates/ow-inventory/` without changing production code or `ParityMode::Reference` (runtime refusals remain on `main`
  until implemented).
- **Hub rulings approved (2026-12-04, Off only, Reference unchanged, UNVERIFIED in game):**
  - **R1 (unguarded null definitions):** classify `IAS-NO-DEFINITION` (`GetInventoryDefinition() == None`) and
    `WeaponTypeDefinition == None` in `RecomputeNormalizedDamageValues` as `VmError::Script` data errors before any
    write (retiring `NotRead`; never emulate a null-dereference crash or silent zero).
  - **R2 (integer wrap and float-to-int indefinite):** match native 32-bit two's-complement wrap and x86 float-to-int
    indefinite (`-2147483648 >> 1 = -1073741824`, `+1073741824` in mode 3) in Off.
  - **R3 (NaN card priority):** match native NaN sort (left cursor skips NaN, right cursor stops, selection sort keeps
    initial NaN as `low`) and `0.0001` threshold filter (passes NaN) in Off.
- Every rule remains **UNVERIFIED** in the running game until checked with live `bl-sdk` sessions per section 8 of the
  note.
