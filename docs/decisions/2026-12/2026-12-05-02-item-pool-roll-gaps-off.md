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
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **`crates/ow-balance/src/offline.rs`:** `OfflineWorld::new` populates cold `WillowGlobals.PlayThroughBasedBalanceModifiers`
    (4 slots `0..=3`, indexed by `PlaythroughToBalance - 1`) from active DLC
    `WillowGame.DownloadableBalanceModifierDefinition` exports in `DefStore` (falling back to
    `WillowGame.BalanceModifierDefinition` exports) when `mode != ParityMode::Reference` and modifier exports are
    present, leaving empty stores and `ParityMode::Reference` untouched. Validates `WillowGlobals` and
    `PlayThroughBasedBalanceModifiers` element-class ancestry (`WillowGame.BalanceModifierDefinition`), plus modifier
    class ancestry and `BalanceModifier` / `PlaythroughToBalance` / `BalanceModifiers` declarations strictly before
    loading any candidate export, and propagates load failures and decode-skipped properties (`LayerAbsent("ow-defs")`)
    instead of silently dropping candidates to `None`.
  - **`crates/ow-cli/src/cmd/items_pools.rs` & `crates/ow-mission/src/vendors.rs`:** wired
    `PoolData::from_files_and_startups` (scanning `Startup.upk` plus installed DLC `*_Startup_SF.upk` packages for
    cross-package class-identifier and Aster/Lobelia associations), `PoolData::initialize_class_drops`, and
    `PoolData::default_class_drop_context` into CLI (`Session::open` / `Session::line`, Off mode only) and vendors
    (`MapView::open_for_mode(..., ParityMode::Off)` / `vendors::roll_attachment`), keeping `MapView::open` and
    `ParityMode::Reference` 100% free of Off class-drop initialization.
  - **`crates/ow-items/src/roll.rs`:** forwarded `AttrWorld::globals_object` through `RollWorld` so Off-mode pool
    rolls reach `WillowGlobals` without breaking worlds that return `Ok(None)`.
  - **`crates/ow-items/src/pools.rs`:**
    1. **Keyed pools & class mod pool runtime fill (`PoolData::refresh_class_identifiers`,
       `PoolData::initialize_class_drops`, `PoolData::teardown_class_drops`, `PoolData::default_class_drop_context`,
       `ClassDropContext`, `class_drop_weight`):** models `WillowGlobals`'s guarded (`bClassDropsInitialized`)
       initialization and re-runnable teardown over all loaded `PlayerClassIdentifierDefinition`,
       `PlayerNameIdentifierDefinition`, and `DLCLegacyPlayerClassIdentifierDefinition` exports; populates matching
       `KeyedItemPoolDefinition` pools from single-entry `CharacterCustomizations` (with inner `Probability` forced to
       `(1.0, 1.0)` and `bDropOnDeath = true`), attaches legacy `AsterClassMods` / `LobeliaClassMods`, associates
       loaded per-class Aster sub-pools under `GD_Aster_ItemPools.ClassModPools.*` onto each class via each sub-pool's
       single `ClassModBalanceDefinition` (`BaseDefinition` -> `ClassModDefinitions` / `InventoryDefinition` ->
       `RequiredPlayerClass`), and fills the six `GlobalsDefinition` class mod pools (requiring all six per-class pools
       non-None) plus `ASTER_CLASS_MOD_POOL` and `LOBELIA_CLASS_MOD_POOL`. At roll time, keyed pools and class mod
       pools roll strictly over `BalancedItems` (unmatched or unfilled pools fail the gate with 0 draws and 0 nested
       share).
    2. **Uncommon chest & per-player ammo multipliers (`GetUncommonChestItemPoolWeightMultiplier`,
       `GetAmmoDropsPerPlayerMultiplier`):** validates `WillowGlobals` class ancestry and
       `PlayThroughBasedBalanceModifiers` element-class ancestry (`BalanceModifierDefinition`), plus each selected
       `BalanceModifierDefinition`'s required field declarations (`BalanceModifiers` or PT1/PT2 `Struct` field)
       strictly BEFORE calling `ensure_loaded`; indexes `PlayThroughBasedBalanceModifiers` directly by playthrough
       index (no clamp/wrap; cold empty tables resolve the 4 slots `0..=3` read-only from resident
       `DownloadableBalanceModifierDefinition` / `BalanceModifierDefinition` objects by `PlaythroughToBalance - 1`,
       propagating `NotYet { LayerAbsent("ow-defs") }` on any decode-skipped candidate rather than silently falling
       back to `1.0`); scans `BalanceModifiers` backwards by `MinEffectiveLevel <= stage`; applies the
       `abs(result) < 1e-8 -> 1.0` guard to uncommon chest only (no clamp on ammo); passes
       `PoolRequest::pawn_game_stage` (`GetGameStage()`, distinct from spawn stage) and
       `PoolRequest::controller_context` (`Controller`) into ammo scaling; aligns decode-skip refusals with
       `ow-balance/src/playthrough.rs` (`NotYet { LayerAbsent("ow-defs") }`).
    3. **Readied & death listed-roll RNG order (`Listing::Readied`, `Listing::OnDeath`):** preflights static list
       structure and `bAutoReadyItems` flags before the first draw; draws `FRand()` strictly BEFORE evaluating
       `PoolProbability` (with `controller_context`) and testing `chance > 0.0` so randomized probabilities consume
       draw #2 after `FRand()` consumes draw #1; skips `GetAmmoDropsPerPlayerMultiplier` in `Listing::Readied`; tags
       any `NotYet` refusal occurring after committed RNG draws, package loads, or heap writes with
       `NotYet::after_partial_writes`.
    4. **Single-precision draw past every interval (`single_draw`):** validates finite aggregate candidate weight total
       and finite `total * rand` / `r` draw products (returning `BadData` on overflow so `+inf <= +inf` can never pick
       a bogus interval or masquerade as a finite rounding miss), while returning `Ok(None)` when finite rounding
       leaves `r` strictly past every interval (skipping spawning for that `Quantity` iteration and continuing).
    5. **Untagged class & struct defaults:** extended `DEFAULT_CHAIN` with `CrossDLCItemPoolDefinition ->
       ItemPoolDefinition`, applied cooked `WillowGame.upk` class defaults when `Default__<Class>` is absent from the
       scan, and applied cooked struct defaults (`AttributeInitializationData = (0, None, None, 1)`,
       `ItemPoolInfo.PoolProbability = (0, None, None, 1)`, `BalancedInventoryData.Probability = (1, None, None, 1)`
       and `bDropOnDeath = true`). Unknown classes outside `DEFAULT_CHAIN` still refuse with `NotYet { NotRead }`,
       and tagged-but-undecoded values still refuse with `BadData`.
- **Tests (synthetic fixtures, invented values only per rule 9):**
  - Updated existing Off-mode tests in `crates/ow-items/src/pools.rs` for retired `NotRead` paths.
  - Added `crates/ow-items/src/pools_gaps_tests.rs` covering all 7 gaps plus CDO filtering, case-insensitive class-drop
    matching, cooked `ByteProperty` layout enforcement, `ParityMode::Reference` invariance, 4 vs 6 loaded classes,
    legacy DLC customizations/class mods, Aster single-balance sub-pool association, teardown/re-init idempotence,
    invented PT1/PT2/PT3 uncommon chest & ammo multipliers (including cold-table resolution and cold decode-skip
    refusals), `< 1e-8` clamp vs no clamp, randomized-`PoolProbability` draw order (`FRand()` before evaluation),
    distinct `pawn_game_stage` & `controller_context` ammo scaling, validate-before-load guards (wrong globals class,
    wrong array element class, missing `BalanceModifiers` declaration) and `after_partial_writes` on post-draw
    refusals, weight-sum & draw-product overflow rejection (`BadData`) distinct from finite interval misses in
    `single_draw_at` (`None`, no fallback), `CrossDLCItemPoolDefinition` inheritance, and unknown-class / malformed-data
    refusals.
  - Added production-caller tests in `crates/ow-balance/src/offline.rs` (cold `PlayThroughBasedBalanceModifiers`
    population, 0-load rejection on malformed globals/modifier layouts with `ParityMode::Reference` unchanged,
    `LayerAbsent("ow-defs")` propagation on decode-skipped candidates, and non-`WillowGame` short-name decoy
    rejection), `crates/ow-cli/src/cmd/items_pools.rs`, and `crates/ow-mission/src/vendors/tests.rs` (Off class-drop
    wiring, cross-package Aster association across `Startup.upk` and `Aster_Startup_SF.upk`, and `ParityMode::Reference`
    open safety against malformed class-drop exports).
- **Verification:** automated synthetic Rust unit tests only (`cargo test --workspace`, `crate_edges_test.py`,
  `leak_gate.py`, `decisions_index.py`). Not verified in the running game (UNVERIFIED).
