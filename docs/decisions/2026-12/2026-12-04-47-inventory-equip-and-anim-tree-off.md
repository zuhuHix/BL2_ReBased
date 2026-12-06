## 2026-12-04: Implement remaining ow-inventory equip, iterator, and anim-tree Off rules

AI-assisted (Antigravity / Gemini 4 Neon). Implementation lane `IMPL-INVENTORY-EQUIP-AND-ANIM-TREE` (clean room, from
`docs/verification/NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` and approved Hub rulings R1–R3 in decision `2026-12-04-42`,
PR #864).
Status: **UNVERIFIED in the running game** (verified on synthetic unit fixtures and full workspace Cargo checks only;
no live `bl-sdk` session and no installed `--slice-gate` run in this lane).

## Context

`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` recorded the clean-room native rules across five areas of `crates/ow-inventory/`
that still carried `ParityMode::Off` `NotYet` (`NotRead`) stops, and decision `2026-12-04-42` settled the three Hub
rulings:

- **R1:** Unguarded null definition dereferences (`slots.rs` `IAS-NO-DEFINITION` and `value.rs`
  `WeaponTypeDefinition == None`) return `VmError::Script` before any write.
- **R2:** Integer wrap and x86 float-to-int indefinite (`slots.rs` `IAS-ROUNDING-RANGE` and `card.rs` `RANGE`) match
  native 32-bit two's-complement wrap and `-2147483648 >> 1 = -1073741824` (negated to `+1073741824` in card rounding
  mode 3).
- **R3:** NaN card priorities (`card.rs` `UNORDERED`) match native NaN sort and `0.0001 > double(priority)` filter
  (passes NaN).

## Decision

Close the remaining `ParityMode::Off` `NotRead` stops across `crates/ow-inventory/` while leaving `ParityMode::Reference`
byte-for-byte unchanged and keeping every mutation behind write-free, load-free preflight and scalar (`array_dim == 1`)
checks:

1. **`manager/inventory_actors.rs` and `manager.rs`:**
   - Retired `ItemActors`'s `BaseClass == None` `NotRead` refusal: resolves `Engine.Inventory` load-free (returning
     `ITEM_ACTORS_NO_FALLBACK` if `Engine.Inventory` is not laid out at set-up).
   - Added load-free residency refusal (`ITEM_ACTORS_NOT_LOADED`) for unloaded handles and `array_dim == 1` scalar checks
     on link/`bReadied` properties across both `InventoryActors` and `ItemActors`, while preserving `InventoryActors`'s
     100-examined cap, `ItemActors`'s 100-skipped cap, and `ItemActors`'s revisit / `MAX_CHAIN` safety bounds.
2. **`equip/slots.rs`:**
   - Covered all 15 cooked `WillowInventory` classes (4 weapon classes, 6 non-usable `WillowItem` classes, 3
     `WillowUsableItem` classes, and base `WillowInventory`/`Weapon` returning `VmError::Script` per R1).
   - Retired `IAS-NO-DEFINITION` (R1 -> `VmError::Script` before any write), `IAS-ROUNDING-RANGE` (R2 -> `x86_cvtss2si`
     + 32-bit wrapping grade arithmetic), `IAS-SLOT-SHAPE` (`dest` starts at distinct kept-name count `K`, overwrites
     `AttributeSlots[dest]`, name-part seeding overwrites duplicate keys so highest-index wins unclamped),
     `IAS-BASE-GRADE-CONTEXT` / `IAS-VALUE-CONTEXT` (evaluates with `(item, None)` under `ow_attr::eval::load_free`,
     temporarily staging `TempStatModifier` and restoring it on exit so planning stays write-free), and
     `IAS-RUNTIME-SKILL` (3-tier `Origin::Runtime` `WillowGame.SkillDefinition` factory outered to `item` with
     `NameId::NONE`, `BaseRange = 1e9`, tier `DurationType`/`InitialDuration`, and populated `SkillEffectDefinitions`,
     allocated only during commit after preflight validation; `ATTRSLOTEFFECTMODE_Custom` leaves
     `RuntimeAttributeSlotSkill` untouched; `InitializeAttributeSlots(true)` constructs two fresh skills).
3. **`equip/value.rs`:**
   - Retired `WeaponTypeDefinition == None` `NotRead` per R1 (`VmError::Script` before any write).
   - Replaced the single-precision reciprocal combine in `RecomputeNormalizedDamageValues` with
     `combine_normalized_damage`: single-precision accumulation of `pos_scale`, `neg_scale`, `pre_add`, and `post_add`,
     then double-precision final formula rounded once to `f32`, with plain writes (zero notifications) and `array_dim == 1`
     output checks.
4. **`equip/card.rs`:**
   - Retired `VISIT` (illegal definition slot class -> `VmError::Script` before any write), `UNORDERED` (R3 -> native
     NaN selection-sort/quicksort and `!(0.0001_f64 > f64::from(priority))` filter), `REMAP_CONTEXT` (reads
     `WorldInfo.GRI` via `ow_world::actors::Actors`, surfacing `NotYet { LayerAbsent }` if no `Actors` service is
     installed and `Ok(None)` if `WorldInfo`/`GRI` is `None`; exact single-precision slope and double-precision
     interpolation in `remap`), and `PRECISION` / `RANGE` / `CUTOFF` (R2 -> single-precision percent scaling and modes
     0–3 rounding via `x86_cvtss2si`, exact `!(1e-8_f32 > displayed.abs())` cutoff).
5. **`anim_tree.rs`:**
   - Retired `TICK_NODES` (`AnimNodeSequence.StopCameraAnim` / `CameraAnimInst.Stop(true)`, keeping narrow
     `CAMERA_INTERP_GROUP` `NotRead` when `InterpGroupInst.Group != None`), `REGISTRY_ENTRY` (extended
     `ComponentRegistry` to `Vec<PooledSequenceEntry { node, state }>` with Pass 1 `2 -> 3` unlinking the first matching
     `AnimNodeSlot` child and Pass 2 `3 -> 0` resetting sequence fields and cleaning `AnimGroups`), `CURRENT_TREE`
     (no-op `GetAnimTree` hook), and `WITH_TEMPLATE` (unconditional `bForceNonThreadedSkelUpdate = false`, optional
     `AnimTreePool` reuse with exact node/morph/control class-layout check, fresh duplication and internal link
     remapping, `InitAnimTree(true)` including `bRebuildAnimTickArray` slot-child truncation, `ParentNodes` rebuild,
     `AnimTickArray` / `SkelControlTickArray`, `Owner.PostInitAnimTree` before `bAnimTreeInitialised = true`, and
     `Owner.AnimTreeUpdated` last).
6. **Pre-Sol skipped-decode, stub, and method-lookup hardening (`Off` only):**
   - Guarded Off semantic property reads via `DefStore::is_skipped_or_inherited` -> write-free typed `NotYet::NotRead`
     in `equip.rs::read` (covering `anim_tree.rs`, `equip/{card,slots,value}.rs`), `equip/card.rs` (`AttributeSlots`,
     `WorldInfo.GRI`), `equip/slots.rs` (`static_array`, `is_authority`), `manager/inventory_actors.rs`, and
     `manager.rs` (`item_actors_in`).
   - Strengthened residency and fallback-class checks against undefined class stubs (`!layout.is_defined()`), switched
     `anim_tree.rs` owner event lookups (`PostInitAnimTree`, `AnimTreeUpdated`) to `Vm::find_loaded_method` fast path
     before `Vm::find_method`, and tracked `vm.class_code_loads()` across `set_anim_tree_template`'s partial-write mark.
7. **Sol `high` r1 review fixes (PR #869):**
   - **`anim_tree.rs` & `ow-world` (`anim_tree_copy::tick_order`):** wired `SetAnimTreeTemplate`'s `install_template`
     through `ow-world`'s `anim_tree_copy::{tick_order, build_tick_list}`, `anim_node_init::{plan, write_head, write_tail}`,
     `control_arrays::{plan, write_init, write_arrays}`, and `tree_lookup::record_copy`, refusing unsupported `AnimNode`
     subclass overrides, non-empty `RootMorphNodes`, and non-empty `MorphSets` with narrow `NotPorted` BEFORE
     `bAnimTreeInitialised = true` and clearing/populating `InitTag`, `AnimTickRelevancyArray`, `AnimTickWeightsArray`,
     `SkelControlIndex`, `PostPhysSkelControlIndex`, and `SkelControlTickArray`.
   - **`equip/slots.rs`:** evaluated `AttributeSlotEffectSkillDuration` at the first qualifying external run-as-skill
     slot inside `value_pass` while `TempStatModifier` holds that slot's `EffectGrade` (`evaluate_at_grade`).
   - **`ow-vm` (`IteratorResult::lazy`, `Source::Lazy`) & `manager.rs` / `manager/inventory_actors.rs`:** converted
     `ItemActors` and `InventoryActors` to incremental lazy steppers so a resident match followed by an unloaded entry
     succeeds when the loop breaks/returns early and carries `after_partial_writes` if the loop continues past the yield.
   - **`equip/card.rs`:** bounded `sort_entries` stack depth to `O(log n)` by recursing only on the smaller partition
     and looping on the larger partition (preserving the exact native NaN permutation without stack overflow).
   - **`equip/slots_tests.rs`:** replaced shipped subclass names (`WillowTurretWeapon`, `WillowMissionItem`) with
     synthetic `Test.SubWeapon` / `Test.SubUsableItem` (Rule 9).

## Verification

- **Automated synthetic checks:** `cargo build --workspace -j 8` (0 warnings in touched files), `cargo test --workspace -j 8 --no-fail-fast` (0 failures, including expanded synthetic tests across all five areas in `ow-inventory`),
  `python tests/crate_edges_test.py` (19/19 OK), and `python -I -S tools/leak_gate.py --range origin/main..HEAD` (0 errors,
  0 warnings, 0 CR bytes).
- **Visual / runtime / real-game checks:** none in this lane (all rules remain **UNVERIFIED** in the running game;
  live confirmation follows `NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 8 and Runner R owns installed `--slice-gate`
  checks).
