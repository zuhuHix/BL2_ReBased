## 2026-12-05: Retire all seven Off-mode item pool roll gaps (`ow-items`)

AI-assisted (Antigravity). Lane IMPL-ITEM-POOL-ROLL-GAPS, rebased on `origin/main` (`ef0b55b3e3`). Clean room:
implemented solely from the analyst verification record `NATIVE_ITEM_POOL_ROLL_GAPS.md` (PR #871 @ `1ed6a2a`,
decision `2026-12-04-49`) and `docs/verification/NATIVE_ITEM_RULES.md` section 3, with property layouts verified in
cooked `WillowGame.upk`. This lane did not read `Borderlands2.exe`, `local/analysis/`, Ghidra, or REA. No real-game
session was run. **Every rule is UNVERIFIED in the running game.** `ParityMode::Reference` is unchanged.

- **Problem:** `crates/ow-items/src/pools.rs` left seven Off-mode `NotYet::NotRead` loot-pool roll gaps:
  empty `KeyedItemPoolDefinition` pools, unfilled global class mod pools (`CLASS_MOD_POOLS`),
  `GetUncommonChestItemPoolWeightMultiplier`, `GetAmmoDropsPerPlayerMultiplier` from playthrough index 2,
  `Listing::Readied` (`WillowPawn.AddPoolItems`), single-precision draws past every interval, and untagged cooked
  class/struct defaults (`CrossDLCItemPoolDefinition`, missing `Default__*` scan entries, untagged
  `AttributeInitializationData` / `BalancedInventoryData` / `ItemPoolInfo`).
- **What changed (`crates/ow-items/` only; `ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **`crates/ow-items/src/roll.rs`:** forwarded `AttrWorld::globals_object` through `RollWorld` so Off-mode pool
    rolls reach `WillowGlobals` without breaking worlds that return `Ok(None)`.
  - **`crates/ow-items/src/pools.rs`:**
    1. **Keyed pools & class mod pool runtime fill (`PoolData::refresh_class_identifiers`,
       `PoolData::initialize_class_drops`, `PoolData::teardown_class_drops`, `ClassDropContext`,
       `class_drop_weight`):** models `WillowGlobals`'s guarded (`bClassDropsInitialized`) initialization and
       re-runnable teardown over all loaded `PlayerClassIdentifierDefinition`, `PlayerNameIdentifierDefinition`, and
       `DLCLegacyPlayerClassIdentifierDefinition` exports; populates matching `KeyedItemPoolDefinition` pools from
       single-entry `CharacterCustomizations` (with inner `Probability` forced to `(1.0, 1.0)` and `bDropOnDeath =
       true`), attaches legacy `AsterClassMods` / `LobeliaClassMods`, and fills the six `GlobalsDefinition` class mod
       pools (requiring all six per-class pools non-None) plus `ASTER_CLASS_MOD_POOL` and `LOBELIA_CLASS_MOD_POOL`.
       At roll time, keyed pools and class mod pools roll strictly over `BalancedItems` (unmatched or unfilled pools
       fail the gate with 0 draws and 0 nested share).
    2. **Uncommon chest multiplier (`GetUncommonChestItemPoolWeightMultiplier`):** reads
       `WillowGlobals.PlayThroughBasedBalanceModifiers` directly by playthrough index (no clamp/wrap; PT1/PT2 read
       hardcoded index `2`, PT3 scans `BalanceModifiers` backwards by `MinEffectiveLevel <= stage`), evaluates the
       `AttributeInitializationData` multiplier with no context, applies the `abs(result) < 1e-8 -> 1.0` guard, and
       returns `1.0` when missing, unmatched, negative, or out of range (refusing malformed layouts and non-finite
       values with `BadData`, and skipped-decode properties with `NotRead`).
    3. **Per-player ammo multiplier (`GetAmmoDropsPerPlayerMultiplier`):** returns `1.0` for `playthrough < 2`,
       missing/unpopulated slots, out-of-range indices, or unmatched `stage`; for `playthrough >= 2` scans
       `BalanceModifiers` backwards by `MinEffectiveLevel <= stage` and evaluates `AmmoDropsPerPlayerMultiplier` with
       no `1e-8` clamp.
    4. **Readied roll (`Listing::Readied`, `WillowPawn.AddPoolItems`):** keeps pools with `bAutoReadyItems == true`,
       draws `FRand()` before evaluating `PoolProbability` and testing `chance > 0.0` (matching script bytecode draw
       order shared with `DropLootOnDeath`), skips `GetAmmoDropsPerPlayerMultiplier`, and fires iff
       `chance > 0.0 && r <= chance`.
    5. **Single-precision draw past every interval (`single_draw`):** uses `total * (rand as f32) * (1.0f32 /
       32_767.0f32)` and returns `Option<usize>`; `None` skips spawning for that `Quantity` iteration (no last-entry
       fallback, no retry) and continues remaining iterations.
    6. **Untagged class & struct defaults:** extended `DEFAULT_CHAIN` with `CrossDLCItemPoolDefinition ->
       ItemPoolDefinition`, applied cooked `WillowGame.upk` class defaults when `Default__<Class>` is absent from the
       scan, and applied cooked struct defaults (`AttributeInitializationData = (0, None, None, 1)`,
       `ItemPoolInfo.PoolProbability = (0, None, None, 1)`, `BalancedInventoryData.Probability = (1, None, None, 1)`
       and `bDropOnDeath = true`). Unknown classes outside `DEFAULT_CHAIN` still refuse with `NotYet { NotRead }`,
       and tagged-but-undecoded values still refuse with `BadData`.
    7. **Pre-Sol hardening (`ParityMode::Off` only; `ParityMode::Reference` unchanged):** merged `origin/main` cleanly
       for `DefStore::is_skipped_or_inherited`, upgraded `pools.rs`'s `is_skipped` helper to `is_skipped_or_inherited`,
       added `!layout.is_defined()` guards on `WillowGlobals` and `BalanceModifierDefinition` reads, and added a
       synthetic direct + archetype-inherited skip regression test in `pools_gaps_tests.rs`.
- **Tests (synthetic fixtures):**
  - Updated existing Off-mode tests in `crates/ow-items/src/pools.rs` for retired `NotRead` paths.
  - Added `crates/ow-items/src/pools_gaps_tests.rs` (8 dedicated suites covering all 7 gaps plus CDO filtering,
    case-insensitive class-drop matching, cooked `ByteProperty` layout enforcement, and `ParityMode::Reference`
    invariance, including 4 vs 6 loaded classes, legacy DLC customizations/class mods, teardown/re-init idempotence,
    PT1/PT2/PT3 uncommon chest & ammo multipliers across stages 49/50/61/73 and negative/OOB playthroughs, `< 1e-8`
    clamp vs no clamp, `Readied` draw order and no ammo scaling, `Quantity = 2` single-precision miss continuing to
    iteration 2, `CrossDLCItemPoolDefinition` inheritance, and unknown-class / malformed-data refusals).
- **Verification:** automated synthetic Rust unit tests only (`cargo test --workspace`, `crate_edges_test.py`,
  `leak_gate.py`, `decisions_index.py`). Not verified in the running game (UNVERIFIED).
