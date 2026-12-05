## 2026-12-05: Read-only `QueryInterface`, spawn subobject instancing, and L5 pickup-spawn native gap analysis

AI-assisted (Antigravity).

**Context.** Lane `ANALYST-VM-INTERFACE-INSTANCING-AND-PICKUP-SPAWN-GAPS` audited every remaining runtime `NotRead` stop
across three files on `origin/main` (`67c36a1af`): `crates/ow-vm/src/interface_read_only.rs` (2 literal return sites),
`crates/ow-world/src/actors/instancing.rs` (10 call sites via 2 `NotRead` helpers), and
`crates/ow-combat/src/l5_pickup_spawn.rs` (3 literal return sites), against `Borderlands2.exe` (Ghidra 12.1.4 read-only
headless analysis under the machine lock) and all 9 installed cooked script packages.

**Decision.** Record the own-words native behaviour and boundary classifications in
[NATIVE_VM_INTERFACE_INSTANCING_AND_PICKUP_SPAWN_GAPS.md](../../verification/NATIVE_VM_INTERFACE_INSTANCING_AND_PICKUP_SPAWN_GAPS.md)
so a separate clean-room implementer lane can close every remaining `NotRead` in all three files:

1. **`crates/ow-vm/src/interface_read_only.rs` (lines 111 and 192):**
   - Verified `Object.QueryInterface` and `GetInterfaceAddress` walk resident class interface tables in memory with zero
     lazy package loads. Reclassify both unresolved `CodeIndex` interface-table entries (line 111) and unloaded receiver
     stand-ins (line 192) to `NotPorted` (VM set-up / host residency boundaries).
2. **`crates/ow-world/src/actors/instancing.rs` (lines 169, 229, 237, 244, 294, 311, 319, 326, 340, 347; helpers at 444 and 448):**
   - Decoded both native instancing passes (`InitProperties` property copy and `InstanceSubobjectTemplates` component
     instancing) and the object-instancing graph:
     - Lines 169, 229, 237 -> host residency / `DefStore` identity boundaries (`NotPorted`); line 244 (non-component in
       a component slot) -> script data error.
     - Line 294 (self-reference to `template`): non-delegate references remain pointing to `template` (never replaced by
       `NewActor`); delegate properties targeting a class default object matching `NewActor`'s class chain re-point to
       `NewActor`.
     - Line 311 (non-component sub-object of `template`): instanced iff the declaring object property carries property
       flag `4194304` (bit 22 of `PropertyDecl.flags`); otherwise shared unchanged.
     - Lines 319 and 326 (nested sub-objects): instanced recursively through the instancing graph with `Outer` resolved
       via the graph's source-to-destination map (`CopyOfParentComp`), matching arbitrary depth inside `template`.
     - Lines 340 and 347 (inherited parent-CDO components): disambiguate multiple template sub-objects sharing an
       archetype by exact object name match (else `NotPorted`); a parent-CDO component with no template sub-object is
       left unchanged (shared) at spawn time.
3. **`crates/ow-combat/src/l5_pickup_spawn.rs` (lines 260, 531, 1094):**
   - Line 260 (`resident`): verified zero lazy loads across all 19 natives -> host residency boundary (`NotPorted`).
   - Line 531 (`GetUniqueID` `UNKNOWN_INVENTORY_SUBCLASS`): complete 15-class `Engine.WillowInventory` census shows
     `Engine.Weapon` is the sole remaining class and shares `Engine.WillowInventory`'s stub returning `0`.
   - Line 1094 (`NotifyWeaponBoneControl` `WEAPON_BONE_CONTROL_NON_EMPTY`): complete 9-package census finds only 3
     classes implementing `IWeaponBoneController` (`WillowSkelControlLerpSingleBone`,
     `WillowSkelControl_RotateFlapFromFiring`, `WillowSkelControl_RotateWeaponBoneFromFiring`); decoded the shared
     `SkelControlBase.ControlName` matcher and all 4 action slots (`0..=3`) across all 3 classes.

**Verification status.** Every binary-derived rule is **`UNVERIFIED` in the running game** until checked with a live
`bl-sdk` session. No runtime code was changed in this docs-only lane.
