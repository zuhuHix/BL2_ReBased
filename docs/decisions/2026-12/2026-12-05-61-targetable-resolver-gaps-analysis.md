## 2026-12-05: Clean-room analysis of remaining `TargetableAttributeValueResolver` `NotRead` gaps

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-TARGETABLE-RESOLVER-GAPS`, branch
`docs/native-targetable-resolver-gaps`); no runtime code is edited here, and a separate clean-room implementer lane
codes these contracts from [NATIVE_TARGETABLE_RESOLVER_GAPS.md](../../verification/NATIVE_TARGETABLE_RESOLVER_GAPS.md)
alone. Every behavioral rule is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record complete clean-room native rules across all 37 `Engine.ITargetable` classes, all 9
`Engine.BaseBalanceDefinition` classes, and `TargetableAttributeValueResolver`'s write slots, closing all 10 remaining
`NotRead` stops in `crates/ow-attr/src/value_resolvers/targetable.rs`:

1. **`ITargetable.IsChampion()` across all 37 cooked `ITargetable` classes (`targetable.rs:195`):**
   - Only three roots carry a native `ITargetable` table (`Engine.Pawn`, `WillowGame.WillowInteractiveObject`,
     `WillowGame.WillowProjectile`; 37 classes total across the nine cooked script packages).
   - All 13 `WillowInteractiveObject` classes, all 3 `WillowProjectile` classes, and 12 of 21 `Pawn` classes (including
     `WillowWeaponPawn`, `WillowVehicleBase`, `WillowPlayerPawn`, `WillowPawn`, `GearboxPawn`, and `Pawn`)
     unconditionally return `false`.
   - Both `WillowGame.WillowAIPawn` (3 native classes: `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`)
     and `WillowGame.WillowVehicle` (5 native classes plus script-only `WillowVehicle_Turret`) share one single native
     body reading `Pawn.BalanceDefinitionState.BalanceDefinition` and calling `DoesSpawnChampion()` (returning `false`
     when absent).
2. **`BaseBalanceDefinition.DoesSpawnChampion()` across all 9 cooked balance classes (`targetable.rs:212`):**
   - `WillowGame.AIPawnBalanceDefinition` and `WillowGame.VehicleBalanceDefinition` each read and return their scalar
     boolean `Champion` property (`BadData` if undeclared or non-boolean).
   - `WillowGame.InteractiveObjectBalanceDefinition` silently returns `false`.
   - The remaining 6 classes (`BaseBalanceDefinition`, `InventoryBalanceDefinition`, `ItemBalanceDefinition`,
     `ClassModBalanceDefinition`, `WeaponBalanceDefinition`, `MissionWeaponBalanceDefinition`) share the base body,
     which logs a pure-virtual diagnostic warning and returns `false` with zero writes, zero loads, and zero draws. In
     `ParityMode::Off`, `ow-attr` deliberately omits the pure-virtual diagnostic warning (value resolvers carry no log
     sink) and returns `false` silently.
   - Non-`BaseBalanceDefinition` objects in `BalanceDefinitionState.BalanceDefinition` return `BadData`; incomplete or
     capped class chains refuse with `NotPorted`.
3. **`TargetableAttributeValueResolver` writes (`targetable.rs:243`, `337`):**
   - All three write virtual slots (`AddModifier`, `RemoveModifier`, `SetBaseValue`) share one unconditional `return
     false` stub (zero writes, zero loads, zero draws). In `ParityMode::Off`, `Targetable::storage` returns no storage
     (read-only resolver: every write operation answers `false` and changes nothing); `ParityMode::Reference` keeps its
     existing `NotPorted` refusal.
4. **Residency, class-table, and `Reference` reclassifications (`targetable.rs:124`, `139`, `184`, `207`, `226`, `275`,
   `290`):**
   - Reclassify unloaded/slotless handle refusals (`RESOLVER_NOT_LOADED`, `CONTEXT_NOT_LOADED`, `BALANCE_NOT_LOADED`),
     incomplete/capped class-table walks (missing layout, import-only superclass short of `Core.Object`, or > 256 cap),
     and out-of-scope `ParityMode::Reference` C++ stand-in refusals from `NotRead` to `NotPorted`. All 10 pre-existing
     `NotRead` sites in `targetable.rs` are retired or reclassified; only decode-skipped property guards
     (`DefStore::is_skipped_or_inherited` on `ValueToResolve`, `BalanceDefinitionState`, and `Champion`) still refuse
     with `NotRead`. `Reference` still answers `0.0` for `Targetable_Is_Champion`.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- Every behavioral rule remains **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
