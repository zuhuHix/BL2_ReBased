## 2026-12-05: Close attribute context resolution, weapon hold, proxy native, and primitive scale NotRead gaps

AI-assisted (Antigravity). Clean-room implementation lane `IMPL-ATTR-BALANCED-AND-WORLD-MISC-GAPS` (branch
`fix/rust-attr-balanced-and-world-misc-gaps`), implemented solely from the published analyst specification
`NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md` (decision `2026-12-05-107`, PR `#980` @ `2dbc1c942`). No raw
disassembly or decompiler output was read. **Every binary-derived rule implemented here remains UNVERIFIED in the
running game** (no live `bl-sdk` session was run).

### Decision

Close all 14 previously-tracked runtime `NotRead` sites (18 call sites) and 3 documented items across 5 modules while
adding `DefStore::is_skipped_or_inherited` `NotRead` guards on semantic property reads across all 5 modules (and
including `vm.class_code_loads()` in `proxy_natives::marks`) and keeping `ParityMode::Reference` byte-for-byte
unchanged (`0` new `native_shadows()`):

1. **`crates/ow-attr/src/resolve_native.rs` (`AttributeDefinitionBase.ResolveContext`, R1 & R2):**
   - Zero lazy package loads occur in the native; reclassify both unloaded/failed handle refusals (R1 definition, R2
     resolver chain entry) from `NotYet { NotRead }` to `NotYet { LayerAbsent("ow-defs") }`.
   - Harden preflight to check `is_unloaded || is_failed`, propagate `HeapError::Stale`, and enforce `array_dim == 1`
     on `ContextResolverChain`.
   - Record that `AttributeDefinitionMultiContext` inherits `ContextResolverChain` unchanged (`UNVERIFIED` in game).
2. **`crates/ow-attr/src/context_resolvers/balanced.rs` (`BalancedActorAttributeContextResolver` & `implements_interface`):**
   - Implement virtual `Object.QueryInterface(Engine.IBalancedActor)` delegation in `BalancedActor::resolve` for
     `ActorComponent` (`Owner`), `Controller` (`Pawn`, then `PlayerReplicationInfo`), and `Pawn` (`Controller` or
     `DrivenVehicle.Controller`, then `Mesh`) under a cycle guard, with load-free residency checks and scalar
     `array_dim == 1` validation (`UNVERIFIED` in game).
   - Reclassify missing-package store refusals for interfaces and native stand-ins in `implements_interface` from
     `NotYet { NotRead }` to `NotYet { LayerAbsent("ow-defs") }`.
   - Answer `false` for genuine native-only stand-in classes whose package is indexed in the store (per the 9-package
     census finding zero native-only implementers of `Engine.IBalancedActor`, `WillowGame.IPlayerBehavior`, or
     `WillowGame.IPlayerMaster`; `UNVERIFIED` in game).
3. **`crates/ow-world/src/world/weapon_hold.rs` (`BodyClassDefinition.GetWeaponHoldDef` / `GetFirstPersonWeaponHoldDef`):**
   - Zero lazy package loads occur in either native; reclassify `resident`'s refusal from `NotYet { NotRead }` to
     `NotYet { LayerAbsent("ow-defs") }` (preserving `HeapError::SlotMissing` for truncated runtime objects) and enforce
     `array_dim == 1` on reflected fields.
   - Note that parent recursion passes `WeaponActionParentClass` as receiver (settled by machine-instruction analysis;
     still `UNVERIFIED` in game).
4. **`crates/ow-world/src/world/proxy_natives.rs` (`Actor.SetCollisionSize` & `Actor.SetHardAttach`) and `crates/ow-world/src/world/set_base.rs`:**
   - Reclassify unloaded object residency refusals (`resident`) to `NotYet { LayerAbsent("ow-defs") }`, unloaded
     `CollisionChanged` class code (`EVENT_NOT_LOADED`) to `NotYet { LayerAbsent("ow-vm") }` (adding `Vm::check_call`
     preflight when `CollisionChanged` resolves), and unported actor-overlap collision hash queries (`TOUCH_RULE`) to
     `NotYet { NotPorted }`. Enforce `array_dim == 1` on reflected scalar fields.
   - Remove the 4-class `HARD_ATTACH_CLASSES` guard on `SetHardAttach`: handle every `Actor` subclass (`Actor.SetHardAttach`)
     and `Pawn` subclass (`Pawn.SetHardAttach`, preserving `Floor` across re-basing; `UNVERIFIED` in game).
   - Apply the `bNotifyActor = false` correction on both internal `SetBase` calls inside `SetHardAttach` via
     `set_base::run_with_notify(..., false)` so `BaseChange` never fires during `SetHardAttach` (`Detach` and `Attach`
     still run, and `InteractionProxy.BaseChange` does not destroy a based proxy), and remove the obsolete `DESTROYED`
     `NotRead` stop (`UNVERIFIED` in game). Direct script `Actor.SetBase` calls continue passing `bNotifyActor = true`.
5. **`crates/ow-world/src/world/primitive_scale.rs` (`PrimitiveComponent.SetScale`):**
   - Reclassify unloaded component and unloaded owner (`UNLOADED_OWNER`) refusals to `NotYet { LayerAbsent("ow-defs") }`
     (propagating `HeapError::Stale` and enforcing `array_dim == 1` on reflected fields).
   - Reclassify unported ownerless `UpdateTransform` (`OWN_UPDATE`) and owned `ForceUpdateComponents(false)`
     (`OWNER_UPDATE`) refusals to `NotYet { NotPorted }`.
   - Implement the `Owner` object-flag skip predicate (`RF_PendingKill` via `Object::destroyed`, `RF_ClassDefaultObject`
     via `Origin::Default` / `Default__`) and empty-`Components` fast-path on non-specialized `Actor` classes so
     `Scale` and `bNeedsUpdateTransform = true` commit without calling `ForceUpdateComponents(false)` (`UNVERIFIED` in
     game).

### Verification

- Verified `0` literal runtime `NotRead` occurrences remain across all 5 target files.
- Verified with `cargo build --workspace -j 8` (0 warnings), `cargo test --workspace -j 8`,
  `python tests/crate_edges_test.py` (19/19 OK), `python tools/decisions_index.py --check --baseline origin/main`,
  `python tools/leak_gate.py --range origin/main..HEAD` (0 errors), `git diff --check`, LF-only staged blobs
  (`CR=0`, `BOM=False`), and `git merge-tree --write-tree origin/main HEAD`.
- Visual validation: N/A. Runtime / real-game validation: N/A (synthetic VM tests only; all binary-derived rules
  remain `UNVERIFIED` in the running game).
