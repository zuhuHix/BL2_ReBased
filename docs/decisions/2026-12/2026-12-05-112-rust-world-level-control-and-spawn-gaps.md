## 2026-12-05: Close remaining `NotRead` stops in `ow-world` spawn balance, touch trace, `AllControllers`, animation-node lookup, control arrays, and PhysX tear-down (`ParityMode::Off`)

AI-assisted (Antigravity).

### Context

Analyst lane `ANALYST-WORLD-LEVEL-CONTROL-AND-SPAWN-GAPS` (decision `2026-12-05-109`,
`docs/verification/NATIVE_WORLD_LEVEL_CONTROL_AND_SPAWN_GAPS.md`) audited all 14 remaining `NotYet::not_read` stops
across six `crates/ow-world` modules:

1. `crates/ow-world/src/spawn_balance.rs` (`L62`, `L68`)
2. `crates/ow-world/src/touch_trace.rs` (`L60`, `L65`)
3. `crates/ow-world/src/world/all_controllers.rs` (`L49`, `L90`)
4. `crates/ow-world/src/world/anim_node_lookup.rs` (`L193`, `L200`, `L211`)
5. `crates/ow-world/src/world/control_arrays.rs` (`L167`, `L179`, `L206`)
6. `crates/ow-world/src/world/physx_level.rs` (`L129`, `L138`)

Every rule below is implemented clean-room from that analyst record alone, in `ParityMode::Off` only;
`ParityMode::Reference` is unchanged and zero `native_shadows()` are added.

### Decision

1. **Spawn balance (`crates/ow-world/src/spawn_balance.rs`) — UNVERIFIED in the running game:**
   - Reclassify the harness-only balance selection refusal (`L62`) from `NotRead` to
     `NotYet::layer_absent(..., FACTORY_LAYER, RECORD_GAPS)` (`"population factory"`).
   - Reclassify unloaded/failed/short-slotted balance or pawn handles (`L68`) from `NotRead` to
     `NotYet::not_ported(..., RECORD_GAPS)`.
   - Preflight `InitializeBalanceDefinitionState` with `Vm::check_call` before spending the `PendingBalances` entry,
     check `PendingBalances` borrowability before any class-code lookup (`find_loaded_method` fast path before
     `find_method`), guard `MyWillowPawn` with `DefStore::is_skipped_or_inherited` in Off, and mark any `NotYet` after
     class-code loads, heap writes, or spending `PendingBalances` with `after_partial_writes`.
2. **Pickup touch trace (`crates/ow-world/src/touch_trace.rs`) — UNVERIFIED in the running game:**
   - Validate finiteness of all 6 endpoint coordinates (`VmError::Script` on NaN/Inf).
   - Remove the `ZERO_LENGTH` `NotRead` refusal (`L60`): zero-length segments (`start_loc == end_loc`) now run through
     `model.point_sweep(end_loc, start_loc)` (solid BSP hit returns `false` without reading actors; open BSP continues
     into `actor_walk` with zero-extent box `[start_loc, start_loc]`).
   - Reclassify `Sweep::Unsupported` (`L65`) from `NotRead` to `NotYet::layer_absent(LEVEL_PART, LAYER, RECORD_GAPS)`.
   - Harden `touch_trace::is_unloaded` to cover `is_failed` and short-slotted stand-ins.
3. **`WorldInfo.AllControllers` (`crates/ow-world/src/world/all_controllers.rs`) — UNVERIFIED in the running game:**
   - Enforce scalar `array_dim == 1` on `ControllerList` and `NextController`, guard both with
     `DefStore::is_skipped_or_inherited` in Off, and check `WorldInfo` residency before walking `ControllerList`.
   - Reclassify unloaded/failed/short-slotted handles (`L49`) and mid-iteration list mutation (`L90`, VM live-cursor
     stepping boundary) from `NotRead` to `NotYet::not_ported(..., RECORD_GAPS)`, and mark any `NotYet` raised inside
     the post-body iterator guard with `after_partial_writes`.
4. **Animation-node lookups (`crates/ow-world/src/world/anim_node_lookup.rs`, `body_composition.rs`) — UNVERIFIED in the running game:**
   - Remove the `!plan.initialise` `NotRead` refusal (`L193`): when `AnimNodes` is uninitialised, search nodes in
     pre-order DFS order (`[plan.template]` followed by `plan.nodes`), search `plan.controls` unchanged, and leave
     `SlotNodes` empty.
   - Reclassify failed `BodyClass` / `CurrentStance` handles (`L200`) from `NotRead` to `NotYet::not_ported`.
   - Remove the `BodyClass == None` `NotRead` refusal (`L211`): run `ArmBoneBlend`, `LeftHandIK`, `bUsingFootIK`, and
     `SlotNodes` normally, set `HeadLookAt = None`, and resolve `AimOffset` via `WillowPawn.GetAimOffsetNodeName()`
     (`CurrentStance.AimOffsetName` -> `BodyClass.AimOffsetNodeName` -> `NameId::NONE`).
   - Enforce scalar `array_dim == 1`, short-slot residency (including `owner` before reading `CurrentStance`), and
     `DefStore::is_skipped_or_inherited` checks in Off.
5. **Skeletal control arrays (`crates/ow-world/src/world/control_arrays.rs`) — UNVERIFIED in the running game:**
   - Remove the `> 255` control list `NotRead` refusals (`L167`, `L179`) and mirror native `(u8)i` byte truncation
     (`(i & 0xFF) as u8`, including index `255` colliding with `NO_LIST` so a later list for the same bone overwrites
     it while index `255`'s chain still appends its controls).
   - Remove the `ControlTickTag` collision `NotRead` refusal (`L206`): controls already carrying `tag` are skipped
     without error or duplicate append while `bPostPhysicsController` and `NextControl` traversal continue unchanged.
   - Guard `NextControl` chains with a per-chain cycle `DetSet`, check control residency after schema validation, and
     guard semantic property reads with `DefStore::is_skipped_or_inherited` in Off even when called directly outside
     `anim_tree_copy::plan`.
6. **`SkeletalMeshComponent.SetHasPhysicsAssetInstance` (`crates/ow-world/src/world/physx_level.rs`) — UNVERIFIED in the running game:**
   - Enforce scalar `array_dim == 1` on `PhysXLevel`, `bHasPhysicsAssetInstance`, `bSkelCompFixed`, and
     `PhysicsAssetInstance`, check `EngineObject` residency in `GetPhysXLevel`, and guard `PhysXLevel`,
     `bHasPhysicsAssetInstance`, and `PhysicsAssetInstance` reads with `DefStore::is_skipped_or_inherited` in Off.
   - Reclassify unloaded/failed/short-slotted components (`L129`) from `NotRead` to `NotYet::not_ported`.
   - Implement the `true -> false` `TermArticulated(NULL)` branch (`L138`): when `PhysicsAssetInstance == None`, clear
     `bHasPhysicsAssetInstance = false` directly (leaving `bSkelCompFixed` untouched); when `PhysicsAssetInstance != None`,
     return `NotYet::layer_absent(TEAR_DOWN, RIGID_LAYER, RECORD_GAPS)` write-free.

### Verification

- Automated synthetic tests: `cargo build --workspace -j 8` (0 warnings), `cargo test --workspace -j 8` (0 failures),
  `python tests/crate_edges_test.py` (19/19 OK), `python tools/decisions_index.py --check --baseline origin/main`,
  `python tools/leak_gate.py --range origin/main..HEAD` (0 errors), `git diff --check`, LF-only (`CR=0`/`BOM=False`),
  and clean `git merge-tree --write-tree origin/main HEAD`.
- Real-game validation: **UNVERIFIED** — no live bl-sdk session was run; live confirmation steps remain in
  `docs/verification/NATIVE_WORLD_LEVEL_CONTROL_AND_SPAWN_GAPS.md` section 8.
