## 2026-12-05: Close all remaining `TargetableAttributeValueResolver` `NotRead` gaps in `ParityMode::Off`

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-TARGETABLE-RESOLVER-GAPS`, branch
`fix/rust-targetable-resolver-gaps`) implementing the `ParityMode::Off` rules recorded in
`docs/verification/NATIVE_TARGETABLE_RESOLVER_GAPS.md` (decision `2026-12-05-61`). Every behavioral rule
implemented here remains **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Retire all 10 remaining `NotYet::not_read` sites in `crates/ow-attr/src/value_resolvers/targetable.rs` (and resolve
`WillowVehicle.IsChampion()` in `ow-combat`, which delegates to `is_champion_off`), leaving **zero** `NotRead` stops
in `targetable.rs` while keeping `ParityMode::Reference` `0.0` for `Targetable_Is_Champion`, Reference `NotPorted`
writes, and `0 native_shadows()` unchanged:

1. **Complete 37-class `ITargetable.IsChampion()` dispatch (`is_champion_off`):**
   - Replace the `first_native` allowlist and `IS_CHAMPION` `NotRead` with a single 256-capped class-chain walk
     (`classify_targetable`): `WillowInteractiveObject` (13), `WillowProjectile` (3), and all non-`WillowAIPawn` /
     non-`WillowVehicle` `Engine.Pawn` classes (12, including `WillowWeaponPawn`) return `false` without reading
     `BalanceDefinitionState`.
   - Both `WillowGame.WillowAIPawn` (3) and `WillowGame.WillowVehicle` (6) read scalar struct
     `BalanceDefinitionState` and its scalar object field `BalanceDefinition` (`None` -> `false`).
2. **Complete 9-class `BaseBalanceDefinition.DoesSpawnChampion()` dispatch:**
   - Replace `DOES_SPAWN_CHAMPION` `NotRead` with a 256-capped class-chain walk (`classify_balance`):
     `WillowGame.AIPawnBalanceDefinition` and `WillowGame.VehicleBalanceDefinition` read scalar bool `Champion`
     (`array_dim == 1`, else `BadData`); all other `Engine.BaseBalanceDefinition` subclasses (including
     `InteractiveObjectBalanceDefinition` and the 6 base/inventory/item/class-mod/weapon balance classes) return
     `false`; non-`Engine.BaseBalanceDefinition` objects return `BadData`.
3. **Read-only Off writes (`Targetable::storage`):**
   - In `ParityMode::Off`, `Targetable::storage` returns `Ok(None)` (no storage; `add_modifier`, `remove_modifier`,
     and `set_base_value` return `false` / no-op with zero writes, loads, or RNG draws). `ParityMode::Reference`
     keeps `NotYet::not_ported`.
4. **Reclassification of port-architecture boundaries (`NotRead` -> `NotPorted`):**
   - Reclassify residency guards (`RESOLVER_NOT_LOADED`, `CONTEXT_NOT_LOADED`, `BALANCE_NOT_LOADED`), incomplete /
     missing / >256-capped class-table walks (on both context and balance), and out-of-scope `ParityMode::Reference`
     stand-in refusals (detached resolver and non-`Targetable_Is_Champion` attributes) from `NotRead` to `NotPorted`.

### Verification

- Automated build & tests: `cargo build --workspace -j 8` (0 warnings in touched crates),
  `cargo test --workspace -j 8 --no-fail-fast` (0 failures), `python tests/crate_edges_test.py` (19/19 OK),
  `python tools/decisions_index.py --check --baseline origin/main`, `python -I -S tools/leak_gate.py --range
  origin/main..HEAD`, `git diff --check origin/main...HEAD`, 0 CR / 0 BOM across all committed blobs.
- Synthetic unit tests in `crates/ow-attr/src/value_resolvers/targetable_tests.rs` and
  `crates/ow-combat/src/l3_death_tail_tests.rs` cover all `ITargetable` and `BaseBalanceDefinition` partitions,
  scalar/`array_dim` validation, Off no-op writes vs Reference `NotPorted` writes, residency and class-table
  `NotPorted` boundaries, and `ParityMode::Reference` invariance.
- Visual validation: N/A (attribute resolver change).
- Real-game validation: none run (`UNVERIFIED` in the running game).
