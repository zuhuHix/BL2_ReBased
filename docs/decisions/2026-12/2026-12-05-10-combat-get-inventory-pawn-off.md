## 2026-12-05: Bind `WillowPlayerController.GetInventoryPawn` in the Off combat world (`ow-inventory`, `ow-cli`)

AI-assisted (Antigravity / Claude Opus 5.5). Lane IMPL-COMBAT-GET-INVENTORY-PAWN, branched from `origin/main`
(`ef0b55b3e`). Clean room: wires the existing `ow_inventory::pickup::get_inventory_pawn` Off implementation
(`docs/verification/NATIVE_PICKUP.md`, `docs/verification/NATIVE_GO_DOWN_PATH.md`) into the combat world, following
PR #850's marker-service pattern (`ow_inventory::manager::register_iterators`). This lane did not read
`Borderlands2.exe`, `local/analysis/`, Ghidra, or REA. No real-game session was run. **Every rule remains UNVERIFIED
in the running game.** `ParityMode::Reference` is unchanged.

- **Problem:** Slice link 13 (`go_down`) runs in the combat world (`crates/ow-cli/src/cmd/combat.rs`), which does not
  register the full `ow_inventory::pickup` pack, so script calls to `WillowPlayerController.GetInventoryPawn()` hit
  `UnboundNative` even though `ow_inventory::pickup` already implements it for `ParityMode::Off`.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **`crates/ow-inventory/src/pickup.rs`:**
    - Added private marker service `GetInventoryPawnBound` and exported
      `pub fn register_get_inventory_pawn(vm: &mut Vm) -> Result<(), VmError>` binding `GET_INVENTORY_PAWN`
      (`"WillowPlayerController.GetInventoryPawn()"`) in `ParityMode::Off` only (`ParityMode::Reference` returns
      `Ok(())` without touching the VM). Repeat calls reuse the marker with zero duplicate errors and zero shadow-audit
      records; an external binding of the same key still hits `Vm::register_native`'s duplicate registration error
      (`VmError::Registration`).
    - Updated `pickup::register(vm)` to delegate `GET_INVENTORY_PAWN` to `register_get_inventory_pawn(vm)?` so there is
      a single registration owner.
  - **`crates/ow-cli/src/cmd/combat.rs`:**
    - Called `ow_inventory::pickup::register_get_inventory_pawn(&mut world.vm)?;` in `world()` under `ParityMode::Off`,
      next to `ow_inventory::manager::register_iterators(&mut world.vm)?;`.
- **Tests (synthetic fixtures):**
  - `crates/ow-inventory/src/pickup_tests.rs`: `register_get_inventory_pawn_is_idempotent_in_both_orders_and_reference_invariant`
    (verifies both registration orders with `pickup::register`, 0 `native_shadows()`, duplicate registration refusal
    (`VmError::Registration`) on external binding, and `ParityMode::Reference` 0-write / 0-load invariance).
  - `crates/ow-cli/src/cmd/combat/tests.rs`: `combat_world_binds_get_inventory_pawn_in_off_only` (verifies `combat::world`
    binds `GetInventoryPawn` in Off only and stays idempotent with `pickup::register` with 0 shadows).
  - `crates/ow-cli/src/cmd/combat/pack_wiring_tests.rs`: added `WillowPlayerController.GetInventoryPawn` declaration to
    `willow_game()` so `the_slice_gate_s_packs_register_together_with_no_duplicate_key` exercises both `combat::world()`
    and `ow_inventory::manager::Pack` together under `audit_new_vms(true)` with 0 shadows.
- **Verification:** automated synthetic Rust unit tests only (`cargo build --workspace`, `cargo test --workspace`,
  `tests/crate_edges_test.py`, `tools/leak_gate.py`, `tools/decisions_index.py`); CTest and `tools/verify_packages.py`
  not run (Rust-only `ow-inventory` + `ow-cli` change). Visual validation N/A. `--slice-gate` and real-game session not
  run (UNVERIFIED).
