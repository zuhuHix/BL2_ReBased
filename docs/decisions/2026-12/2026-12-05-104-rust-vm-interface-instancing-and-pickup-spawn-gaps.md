## 2026-12-05: Close remaining NotRead gaps in interface_read_only, actors/instancing, and l5_pickup_spawn

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-VM-INTERFACE-INSTANCING-AND-PICKUP-SPAWN-GAPS`, branch
`fix/rust-vm-interface-instancing-and-pickup-spawn-gaps`), coded strictly from
`docs/verification/NATIVE_VM_INTERFACE_INSTANCING_AND_PICKUP_SPAWN_GAPS.md` (PR `#974`, decision `2026-12-05-102`; not
merged into this branch). This lane did not open the executable or any analysis output. **Every binary-derived rule is
UNVERIFIED in the running game** until confirmed with a live `bl-sdk` session. `ParityMode::Reference` is unchanged and
0 `native_shadows()` were added.

### Decision

Close every prior runtime `NotRead` stop across `crates/ow-vm/src/interface_read_only.rs` (2 -> 0),
`crates/ow-world/src/actors/instancing.rs` (10 call sites -> 0), and `crates/ow-combat/src/l5_pickup_spawn.rs` (3 -> 0),
while wiring typed `NotRead` decode-skip guards via `DefStore::is_skipped_or_inherited` in `instancing.rs` and
`l5_pickup_spawn.rs` and refusing undefined receiver class stubs with `NotPorted` in `l5_pickup_spawn::is_a`:

1. **`crates/ow-vm/src/interface_read_only.rs` (2 -> 0):**
   - `plain_interface_read_only` (unresolved `CodeIndex` interface-table entry) and `refuse_unloaded` (unloaded or
     failed receiver stand-in) reclassified from `NotRead` to `NotPorted` while retaining `DISPATCH_RECORD`: native
     `Object.QueryInterface` operates strictly on resident objects and interface arrays with zero lazy package loads.
2. **`crates/ow-world/src/actors/instancing.rs` (10 -> 0):**
   - Host residency / `DefStore` boundaries (unloaded/failed/short stand-ins after `ensure_loaded`, cross-file
     `IdentityPolicy` collisions, stand-ins not owned by `template`) reclassified from `NotRead` to `NotPorted`; a
     non-component export in an inherited component slot is invalid schema data (`VmError::Script`).
   - References back to `template` itself (section 2.3): non-delegate references stay pointing to `template`; delegate
     properties whose target is a class default object (`Default__<Class>`) matching `NewActor`'s (or the sub-object
     root's) class chain are re-pointed to `NewActor` (or that sub-object) in `apply_plan` even when zero components
     are copied.
   - Non-component sub-objects of `template` (section 2.4): instanced if and only if the declaring property carries
     `CPF_NEED_CTOR_LINK` (bit 22, `4194304`); plain object properties without bit `4194304` stay shared.
   - Nested sub-objects inside `template`'s components (section 2.5): components (and `CPF_NEED_CTOR_LINK` sub-objects)
     whose outer chain reaches `template` at any depth are scheduled in parent-before-child order and copied with
     `Outer` set to their copied parent; objects strictly outside `template`'s outer chain with no template stand-in
     stay shared.
   - Inherited parent-CDO components (section 2.6): when `template` has no sub-object for a parent-CDO component, the
     reference stays shared; when multiple template sub-objects share one parent-CDO archetype, exact object name
     disambiguates them (and an unresolved duplicate/missing name refuses with `NotPorted`).
3. **`crates/ow-combat/src/l5_pickup_spawn.rs` (3 -> 0):**
   - `resident` helper (shared by all 19 natives) reclassified from `NotRead` to `NotPorted` (zero lazy package loads),
     narrowed to unloaded/failed/slotless stand-ins so truncated non-empty runtime objects preserve
     `HeapError::SlotMissing`. Recursive `check_struct_defined` guards every `zero_value(&PropKind::Struct(..))` call.
   - `WillowInventory.GetUniqueID`: complete 15-class `Engine.WillowInventory` census — admits `Engine.Weapon` alongside
     `Engine.WillowInventory` returning `0`, checks `DefinitionData` struct type equality on `WillowWeapon` /
     `WillowItem`, and maps unknown synthetic subclasses outside the 15-class census to `NotPorted`.
   - `WillowWeapon.NotifyWeaponBoneControl`: complete 3-class `IWeaponBoneController` census
     (`WillowSkelControlLerpSingleBone`, `WillowSkelControl_RotateFlapFromFiring`,
     `WillowSkelControl_RotateWeaponBoneFromFiring`) across actions `0..=3` (and `>= 4` no-op), `SourcePartType` filter
     (default `255` wildcard), and `SkelControlBase.ControlName` matcher (`None` wildcard), with write-free preflight
     and dry-run `check_write_in` before committing writes; unknown synthetic controller classes return `NotPorted`.

### Verification

- Automated synthetic build and workspace test gates run cleanly on this branch (see commit/PR verification summary).
- Visual validation: not applicable / not run.
- Runtime / gameplay validation: not run; every binary-derived rule remains **UNVERIFIED** in the running game until
  confirmed with `bl-sdk`.
