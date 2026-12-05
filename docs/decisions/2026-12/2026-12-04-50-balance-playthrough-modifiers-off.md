## 2026-12-04: Playthrough balance modifiers and XP multiplier in Off (`ow-balance`)

AI-assisted (Antigravity / Claude Opus 5.5). Lane IMPL-BALANCE-PLAYTHROUGH-MODIFIERS, rebased onto `origin/main`
(`ef0b55b3e`). Clean room: implemented solely from the reconciled verification record
`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.3 (PR #848, landed on `origin/main` at `fbeafa71e`), aligned with
`crates/ow-combat/src/xp.rs` (PR #852), and class property layouts verified in cooked `WillowGame.upk`. This lane did
not read `Borderlands2.exe`, `local/analysis/`, Ghidra, or REA. No real-game session was run. **Every new rule is
UNVERIFIED in the running game**; only the `1.0` fast path in Normal below level 50 is behind the live Fire mission XP
of 395 (`REALGAME_GROUND_TRUTH.md`). `ParityMode::Reference` is unchanged.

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
       - `BalanceModification.MinEffectiveLevel`: plain `ByteProperty` (`enum_ = None`, `array_dim = 1`; synthetic
         `IntProperty` also accepted).
       - `BalanceModification.XPGainedFromCombatMultiplier` and `XPGainedFromQuestsMultiplier`: plain `FloatProperty`
         (`array_dim = 1`, not `AttributeInitializationData`).
       - `BalanceModifierDefinition.ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs`: fixed `FloatProperty`
         with `array_dim = 2` (dynamic `ArrayProperty` of `FloatProperty` also accepted for alignment with PR #852).
    2. **`playthrough_modifier(cx, pt)`:** keeps `NotYet { NotRead }` (`RECORD`) under `ParityMode::Reference` without
       touching globals or `DefStore`. Under `ParityMode::Off` (including worlds without a `DefStore`), tracks
       `(committed_writes, load_transitions)` across lazy loads, reads `WillowGlobals` via `cx.world.globals_object()`,
       ensures `WillowGlobals` is loaded, validates `PlayThroughBasedBalanceModifiers` declaration/layout/skipped-decode
       status, refuses decode-skipped properties with `NotYet { LayerAbsent("ow-defs") }`, refuses an absent
       `WillowGlobals`, missing declaration, or empty (unpopulated) array with typed `NotYet { NotRead }`
       (`RECORD_OFF`), indexes slot `pt.index()`, ensures any returned `BalanceModifierDefinition` is loaded via
       `ow_attr::eval::ensure_loaded`, prefixes any `NotYet` returned after a lazy load once with
       `"stopped after partial writes: "` (keeping its kind and record) and signals `EvalCx::note_writes`, and returns
       `Ok(Some(bm))` or `Ok(None)`.
    3. **`xp_multiplier(sys, cx, kind, pt, player_level)`:**
       - Preserves the exact `1.0` fast path for `pt < 2 && player_level < 50` in both modes without reading globals.
       - Preserves `NotYet { NotRead }` (`RECORD`) under `ParityMode::Reference` for UVHM and `player_level >= 50`.
       - Tracks `(committed_writes, load_transitions)` across `playthrough_modifier` lazy loads so any subsequent
         `NotYet` carries `"stopped after partial writes: "` once when a load occurred, and stays unprefixed when all
         objects were already resident.
       - Under `ParityMode::Off` for UVHM (`pt >= 2`): fetches `PlayThroughBasedBalanceModifiers[pt]`, refuses absent
         or `None` slots and missing `BalanceModifiers` with `NotYet { NotRead }` (never silently falling back to
         `1.0`), refuses decode-skipped `BalanceModifiers` with `NotYet { LayerAbsent("ow-defs") }`, validates the
         `BalanceModifiers` array layout and inner `BalanceModification` struct field declarations (`MinEffectiveLevel`
         plain scalar byte/int and the active multiplier plain scalar float) upfront before scanning (so empty or
         unmatched tables never silently return `1.0` on a corrupt struct declaration), validates finiteness, and scans
         `BalanceModifiers` backward from last to 0 for the first entry with `MinEffectiveLevel <= player_level`,
         returning `XPGainedFromCombatMultiplier` (`XpKind::Combat`) or `XPGainedFromQuestsMultiplier`
         (`XpKind::Quests`), or `1.0` if no entry in the resident table matches.
       - Under `ParityMode::Off` for Normal / TVHM (`pt < 2`) at `player_level >= 50`: fetches
         `PlayThroughBasedBalanceModifiers[2]` (Playthrough 3), refuses absent or `None` slot 2 and missing or
         out-of-bounds `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[pt]` with `NotYet { NotRead }`, refuses
         decode-skipped properties with `NotYet { LayerAbsent("ow-defs") }`, validates finiteness, and returns the plain
         float attenuation factor.
  - **`crates/ow-balance/src/xp.rs` and `crates/ow-balance/src/offline/fixture.rs`:** updated doc comments on
    `mission_xp` and `kill_xp`, added `Fx::balance_modifier` synthetic fixture helper, and added end-to-end
    `mission_xp` and `kill_xp` tests with populated `PlayThroughBasedBalanceModifiers`.
- **Tests (synthetic fixtures):**
  - `crates/ow-balance/src/playthrough.rs` (11 tests): fast-path 1.0 with absent globals, default unpopulated `Fx`
    refusals, `PlaythroughToBalance - 1` slot indexing (Normal/TVHM/UVHM), sparse/short/duplicate slots, absent/empty/
    unloaded/stand-in/malformed globals refusals, UVHM backward `MinEffectiveLevel` scan for `Combat` vs `Quests` (both
    cooked `ByteProperty` and `IntProperty`, including below-lowest threshold and duplicate levels), level 49 vs 50
    boundary attenuation for Normal and TVHM (both cooked `FloatProperty[2]` and dynamic `Array<Float>`), missing slot
    / missing fields / OOB / non-finite / malformed struct field (including empty `BalanceModifiers` with corrupt struct
    and enum-typed `ByteProperty`) refusals, synthetic `DefStore` lazy-load `"stopped after partial writes: "` prefixing
    (once on load, unprefixed on resident retry) and decode-skipped `LayerAbsent("ow-defs")`, and `ParityMode::Reference`
    invariance (0 writes, 0 loads).
  - `crates/ow-balance/src/xp.rs` (1 new test): `mission_and_kill_xp_apply_populated_playthrough_modifiers`.
- **Verification:** automated synthetic Rust unit tests only (`cargo build --workspace`, `cargo test --workspace`,
  `tests/crate_edges_test.py`, `tools/leak_gate.py`, `tools/decisions_index.py`); CTest and `tools/verify_packages.py`
  not run (Rust-only `crates/ow-balance/` change). Visual validation N/A. Not verified in the running game (UNVERIFIED).
