## 2026-12-04: Playthrough balance modifiers and XP multiplier in Off (`ow-balance`)

AI-assisted (Antigravity). Lane IMPL-BALANCE-PLAYTHROUGH-MODIFIERS, branched from `origin/main` (`5ecc6d82e5`).
Clean room: implemented solely from the reconciled verification record `NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md`
section 2.3 (PR #848 @ `081f626`), aligned with `crates/ow-combat/src/xp.rs` (PR #852 @ `29b754e`), and class
property layouts verified in cooked `WillowGame.upk`. This lane did not read `Borderlands2.exe`, `local/analysis/`,
Ghidra, or REA. No real-game session was run. **Every new rule is UNVERIFIED in the running game**; only the `1.0`
fast path in Normal below level 50 is behind the live Fire mission XP of 395 (`REALGAME_GROUND_TRUTH.md`).
`ParityMode::Reference` is unchanged.

- **Problem:** `crates/ow-balance/src/playthrough.rs` left `playthrough_modifier` refusing with `NotYet { NotRead }`
  for every playthrough and left `xp_multiplier` refusing with `NotYet { NotRead }` for UVHM (`pt >= 2`) and earlier
  playthroughs at `player_level >= 50` because `WillowGlobals.PlayThroughBasedBalanceModifiers` slot indexing,
  multiplier property types, and the level-50 threshold had not yet been read.
- **What changed (`crates/ow-balance/` only; `ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **`crates/ow-balance/src/playthrough.rs` (`playthrough_modifier`, `xp_multiplier`; public signatures preserved):**
    1. **Cooked `WillowGame.upk` layouts verified:**
       - `WillowGlobals.PlayThroughBasedBalanceModifiers`: `ArrayProperty` (`array_dim = 1`) of `ObjectProperty`.
       - `BalanceModifierDefinition.PlaythroughToBalance`: `IntProperty` (`array_dim = 1`, 1-based: Normal = 1 ->
         slot 0, TVHM = 2 -> slot 1, UVHM = 3 -> slot 2).
       - `BalanceModifierDefinition.BalanceModifiers`: `ArrayProperty` (`array_dim = 1`) of `StructProperty`
         (`BalanceModifierDefinition.BalanceModification`).
       - `BalanceModification.MinEffectiveLevel`: `ByteProperty` (`array_dim = 1`; synthetic `IntProperty` also
         accepted).
       - `BalanceModification.XPGainedFromCombatMultiplier` and `XPGainedFromQuestsMultiplier`: plain `FloatProperty`
         (`array_dim = 1`, not `AttributeInitializationData`).
       - `BalanceModifierDefinition.ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs`: fixed `FloatProperty`
         with `array_dim = 2` (dynamic `ArrayProperty` of `FloatProperty` also accepted for alignment with PR #852).
    2. **`playthrough_modifier(cx, pt)`:** keeps `NotYet { NotRead }` (`RECORD`) under `ParityMode::Reference`. Under
       `ParityMode::Off` (including worlds without a `DefStore`), reads `WillowGlobals` via
       `cx.world.globals_object()`, ensures `WillowGlobals` is loaded, validates `PlayThroughBasedBalanceModifiers`
       declaration/layout/skipped-decode status, refuses an absent `WillowGlobals`, missing declaration, or empty
       (unpopulated) array with typed `NotYet { NotRead }` (`RECORD_OFF`), indexes slot `pt.index()`, ensures any
       returned `BalanceModifierDefinition` is loaded via `ow_attr::eval::ensure_loaded`, and returns `Ok(Some(bm))`
       or `Ok(None)`.
    3. **`xp_multiplier(sys, cx, kind, pt, player_level)`:**
       - Preserves the exact `1.0` fast path for `pt < 2 && player_level < 50` in both modes without reading globals.
       - Preserves `NotYet { NotRead }` (`RECORD`) under `ParityMode::Reference` for UVHM and `player_level >= 50`.
       - Under `ParityMode::Off` for UVHM (`pt >= 2`): fetches `PlayThroughBasedBalanceModifiers[pt]`, refuses absent
         or `None` slots and missing/skipped `BalanceModifiers` with `NotYet { NotRead }` (never silently falling back
         to `1.0`), validates layouts and finiteness, and scans `BalanceModifiers` backward from last to 0 for the first
         entry with `MinEffectiveLevel <= player_level`, returning `XPGainedFromCombatMultiplier` (`XpKind::Combat`) or
         `XPGainedFromQuestsMultiplier` (`XpKind::Quests`), or `1.0` if no entry in the resident table matches.
       - Under `ParityMode::Off` for Normal / TVHM (`pt < 2`) at `player_level >= 50`: fetches
         `PlayThroughBasedBalanceModifiers[2]` (Playthrough 3), refuses absent or `None` slot 2 and missing, skipped,
         or out-of-bounds `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[pt]` with `NotYet { NotRead }`,
         validates finiteness, and returns the plain float attenuation factor.
  - **`crates/ow-balance/src/xp.rs` and `crates/ow-balance/src/offline/fixture.rs`:** updated doc comments on
    `mission_xp` and `kill_xp`, added `Fx::balance_modifier` synthetic fixture helper, and added end-to-end
    `mission_xp` and `kill_xp` tests with populated `PlayThroughBasedBalanceModifiers`.
- **Tests (synthetic fixtures):**
  - `crates/ow-balance/src/playthrough.rs` (9 tests): fast-path 1.0 with absent globals, default unpopulated `Fx`
    refusals, `PlaythroughToBalance - 1` slot indexing (Normal/TVHM/UVHM), sparse/short/duplicate slots, absent/empty/
    unloaded/stand-in/malformed globals refusals, UVHM backward `MinEffectiveLevel` scan for `Combat` vs `Quests` (both
    cooked `ByteProperty` and `IntProperty`, including below-lowest threshold and duplicate levels), level 49 vs 50
    boundary attenuation for Normal and TVHM (both cooked `FloatProperty[2]` and dynamic `Array<Float>`), missing slot
    / missing fields / OOB / non-finite / malformed struct field refusals, and `ParityMode::Reference` invariance.
  - `crates/ow-balance/src/xp.rs` (1 new test): `mission_and_kill_xp_apply_populated_playthrough_modifiers`.
- **Verification:** automated synthetic Rust unit tests only (`cargo test --workspace`, `crate_edges_test.py`,
  `leak_gate.py`, `decisions_index.py`). Not verified in the running game (UNVERIFIED).
