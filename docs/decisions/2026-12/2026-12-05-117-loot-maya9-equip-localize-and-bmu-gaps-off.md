## 2026-12-05: Close remaining NotRead stops in loot_gamestage, maya9, equip residency, localize, and blackmarket_upgrade (Off)

AI-assisted (Antigravity), clean-room implementation lane `IMPL-LOOT-MAYA9-EQUIP-LOCALIZE-AND-BMU-GAPS` (branch
`fix/rust-loot-maya9-equip-localize-and-bmu-gaps`). Implemented solely from the published analyst specification
`docs/verification/NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md` (PR `#988`); no native binaries or raw analysis
dumps were opened. **Every binary-derived rule implemented here remains UNVERIFIED in the running game** until checked
with a live `bl-sdk` session.

### Decision

Close all 11 original literal `NotYet::not_read` stops across six files in `ParityMode::Off` while keeping
`ParityMode::Reference` unchanged (`0` new `native_shadows()`), and add explicit write-free store-decode-skip guards
(`DefStore::is_skipped_or_inherited` plus up to 64 runtime `archetype` hops) on every Off semantic property read across
the touched modules so decode-skipped fields refuse cleanly instead of silently reading zeroed/default slots:

1. **`crates/ow-combat/src/loot_gamestage.rs` (2 sites):**
   - Reclassified load-free `resident()` refusals from `NotRead` to `LayerAbsent("ow-defs")` (strictly read-only pointer
     traversals; zero loading).
   - Replaced `UVHM_OVERPOWER_CHECK` (`NotRead`) with `WillowPlayerPawn.GetExpLevel()` (`PlayerReplicationInfo` with
     `DrivenVehicle.PlayerReplicationInfo` fallback, reading `WillowPlayerReplicationInfo.ExpLevel` else `0`) compared
     against `MAX_POSSIBLE_PLAYER_LEVEL_CAP` (`80`): when equal, returns `exp_level.wrapping_add(GRI.OverpowerLevelModifier)`
     (unclamped, no DLC check); otherwise falls back to `WillowPawn.GameStage` (**UNVERIFIED**).
   - Hardened Off property reads with `DefStore::is_skipped_or_inherited` (+ 64-hop runtime `archetype` chain) ->
     write-free `NotYet::not_read`, checked class ancestry before residency (`WillowPawn`, `WillowGameReplicationInfo`,
     `WillowPlayerController`, `WillowPlayerReplicationInfo`), and refused undefined class stubs with
     `LayerAbsent("ow-defs")` (**UNVERIFIED**).
2. **`crates/ow-combat/src/maya9.rs` (2 sites):**
   - Implemented `FlagDefinition.ApplyFlagInitializationData` with write-free/draw-free preflight, ignoring
     `ProbabilityTrue`, running `RuleEngineFlagValueResolver` setup (`RuleEngine.AddFlag` with cycle-guarded
     `check_struct_defined`) while leaving the other five concrete subclasses and base `FlagValueResolver` as no-ops,
     drawing CRT `rand15() * (1.0f32 / 32767.0f32)` on `CrtStream::AttributeVariance`, always evaluating `Duration`
     even on failed rolls, and applying `Object.Flag` `SetValue(..., false)` / `SetValueForDuration(duration)`
     (**UNVERIFIED**).
   - Implemented `BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects` computing raw effective level
     (exact-class `WillowPlayerReplicationInfo` max `ExpLevel` across `GRI.PRIArray` capped at `80`, or `1`, when
     `OverpowerLevelModifier <= 0`; else `80 + op`), clamping to `[50, max_effective_cap]` (`50` unless playthrough `2`
     with `BalanceState` owned level caps in `[50, 80]` plus `min(op, 10)` at cap `80` with `op >= 0`), scanning
     `WillowGlobals.PlayThroughBasedBalanceModifiers[CurrentPlaythrough].BalanceModifiers` backwards from the end, and
     applying `AttributeEffectsForPlayers` via `AttributeSystem::apply_effects`. Missing `WillowGlobals`, empty
     `PlayThroughBasedBalanceModifiers`, or absent `BalanceState` on playthrough `2` refuses with
     `LayerAbsent("DLC content manager")` (**UNVERIFIED**).
   - Upgraded `FlagsToSet` alias skip detection to `DefStore::is_skipped_or_inherited` (+ 64-hop runtime `archetype`
     chain -> `FLAG_SKIPPED`), wired `DefStore::is_skipped_or_inherited` (+ runtime `archetype` chain -> write-free
     `NotYet::not_read`) on every Off property read, checked ancestry before residency (`GRI`, `ValueResolver`), and
     refused undefined class stubs with `LayerAbsent("ow-defs")` (**UNVERIFIED**).
3. **`crates/ow-inventory/src/equip/damage_type.rs` (2 sites) and `crates/ow-inventory/src/equip/firing_mode.rs` (2 sites):**
   - Reclassified all four load-free residency / load-failure stops from `NotRead` to `LayerAbsent("ow-defs")`,
     propagating stale `HeapError` handles, verifying `decl.array_dim == 1` on scalar properties, and wiring
     `DefStore::is_skipped_or_inherited` (+ 64-hop runtime `archetype` chain -> write-free `NotYet::not_read`) on
     `DefaultDamageTypeDefinition`, `CustomDamageTypeDefinition`, `DefinitionData`, `CustomFiringModeDefinition`, and
     `DefaultFiringModeDefinition` (**UNVERIFIED**).
4. **`crates/ow-world/src/world/localize.rs` (2 sites):**
   - Removed `array_base` splitting and both `NotRead` guards; matched keys literally (case-insensitive key equality)
     with last-occurrence-wins duplicates.
   - Implemented `.int` whole-file `%` -> `` ` `` preprocessing, UTF-8-safe trailing `\\` line continuation, quoted
     decoding (stripping outer quotes, escaping unescaped interior quotes, and UTF-16 `\\`/`\"`/`\n`/`\XX` hex escape
     decoding), unquoted `\n`/`\r`/`\t` replacement (keeping `\\`, `\"`, and trailing `"` literal), and returning
     `KeyName` directly without `"###"` truncation when `!self.ready` (**UNVERIFIED**).
5. **`crates/ow-attr/src/value_resolvers/blackmarket_upgrade.rs` (1 site):**
   - Reclassified `reference_refusal` (reached only in `ParityMode::Reference`; Off already implements the native read
     rule) from `NotRead` to `NotPorted`, and wired `DefStore::is_skipped_or_inherited` (+ 64-hop runtime `archetype`
     chain -> write-free `NotYet::not_read`) on `AssociatedBlackMarketUpgrade`, `CachedUpgradeIndex`, and
     `BlackMarketUpgrades` (**UNVERIFIED**).

### Verification

- Verified `0` original gap `NotYet::not_read` stops remain (only explicit `DefStore::is_skipped_or_inherited`
  decode-skip refusal guards on Off property reads).
- Synthetic unit tests added/updated in `loot_gamestage_tests.rs`, `maya9_tests.rs`, `stance_tests.rs`,
  `damage_type_tests.rs`, `firing_mode_tests.rs`, `localize/tests.rs`, and `blackmarket_upgrade_tests.rs`, including
  direct, cooked-archetype-inherited, and runtime-archetype-inherited decode-skip regressions.
- Workspace gates run before push: `cargo build --workspace -j 8` (0 warnings), `cargo test --workspace -j 8` (0
  failures), `python tests/crate_edges_test.py` (19/19 OK), `python tools/decisions_index.py --check --baseline origin/main`,
  `python tools/leak_gate.py --range origin/main..HEAD`, `git diff --check`, LF/no-BOM check, and clean `merge-tree`
  against `origin/main`.
- All binary-derived rules remain **UNVERIFIED** in the running game until confirmed via `bl-sdk`.
