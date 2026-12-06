## 2026-12-05: World nav_join, datastore, levelup, and vm path_name NotRead gaps analysis (clean room)

AI-assisted (Antigravity). Analyst lane `ANALYST-WORLD-NAV-DATASTORE-LEVELUP-AND-PATH-NAME-GAPS` (docs only, clean room, `docs/LANE_BRIEF.md`).

### Context

Four modules on `origin/main` (`67c36a1af`) still carried runtime `NotYet` stops of kind `NotRead`:

- `crates/ow-world/src/world/nav_join.rs` (1 `NotRead` helper at line 175 invoked across 11 sites: level-tail pair decoding at line 206 plus 10 list-validation refusals at lines 242, 265, 267, 270, 278, 292, 295, 300, 304, 313, and the unread per-point engine call noted at line 48);
- `crates/ow-world/src/world/datastore.rs` (4 literal `NotRead` calls at lines 161, 191, 194, 202 covering the two `WillowDownloadableContentManager` queries and the 24 `PROVIDER_FUNCTIONS` / `SettingsArrayProviders` build);
- `crates/ow-world/src/levelup.rs` (5 literal `NotRead` calls at lines 84, 183, 243, 409, 438 covering `WillowMind` in Reference mode, residency guards, `WillowMind` skill refresh, and the 10 `StatusEffectComp` status-effect resistances);
- `crates/ow-vm/src/path_name.rs` (3 literal `NotRead` calls at lines 117, 136, 176 covering `Object.PathName(None)`, unpackaged `Origin.Default`, and outerless non-package `Origin.Runtime`).

### Decision

Recorded the complete clean-room specification closing all remaining `NotRead` stops across all four files in `docs/verification/NATIVE_WORLD_NAV_DATASTORE_LEVELUP_AND_PATH_NAME_GAPS.md`, indexed in `docs/verification/NATIVE_INDEX.md`, logged in `docs/verification/GATES.md`, and cross-linked from the existing records they extend (`NATIVE_MAP_LOAD.md`, `NATIVE_ONLINE_GAME_SETTINGS.md`, `NATIVE_SETTINGS_FILL.md`, `NATIVE_LEVEL_UP_ATTRIBUTES.md`, `NATIVE_MIND_ROUTE.md`).

Key findings (all binary-derived rules **UNVERIFIED** in the running game):

1. **`nav_join.rs`:** Decoded the exact `Engine.Level` untagged tail layout between the level URL block and the six list references (`NavListStart`, `NavListEnd`, `CoverListStart`, `CoverListEnd`, `PylonListStart`, `PylonListEnd`) for version 832/46 and verified it as a structural oracle on 18/18 Sanctuary level files (`Sanctuary_*.upk`) and 37/37 base-game persistent maps (`*_P.upk`) with 0 failures. Identified the per-point engine call in `AddLevelNavList` as `AddToNavigationOctree` (pure native navigation/navmesh octree registration on `NavigationPoint`, `CoverLink`, and `Pylon`, mutating zero script-visible properties). Established that native `AddLevelNavList` nests cover and pylon splicing under `NavListStart != None && NavListEnd != None` and performs unchecked pointer splices with no graph validation, reclassifying the 10 validation refusals from `NotRead` to `VmError.Script` / `NotPorted` (or native no-op gating for `HALF`).
2. **`datastore.rs`:** Decoded `WillowDownloadableContentManager.HasCompatibilityData` (any non-zero int in 16-byte `CachedCompatibilityInfo.{A, B, C, D}`) and `StaticGetDlcContentIdForCurrentMap` (`WorldInfo` outermost package name with optional `FakeEntry` first-entry substitution matched against `GameEngine.DLCManager.Expansions[*].LevelDependencyList.LevelList[*].PersistentMap`, returning `{ PackageDef.PackageId, Expansion.ContentId }` or `{ 0, 0 }`). Decoded `UIDataProvider_Settings` binding (`DataSource` via `BindProviderInstance`, then two-pass `SettingsArrayProviders` construction from `LocalizedSettingsMappings` and `PVMT_IdMapped` `PropertyMappings` — 1 entry on `Default__WillowOnlineGameSettings`), removing the need for the `L202` script-wrapper refusal on all 20 UnrealScript `PROVIDER_FUNCTIONS`, and decoded all 4 native `PROVIDER_FUNCTIONS` (`ParseArrayDelimiter`, `BindProviderInstance`, `UnbindProviderInstance`, `GetProviderFieldType`).
3. **`levelup.rs`:** Named and byte-verified all 10 destination `StatusEffectsComponent` stack attributes (`Ignite`, `Shock`, `Corrosive`, `Slow`, `Amp` `ChanceResistanceModifier` and `DurationResistanceModifier`, with `BaseValue` and `ModifierStack` companions) written by both `WillowPlayerController` and `WillowMind` `RecalculateAttributeInitializedState`. Decoded the direct non-virtual `Skill` update routine invoked by `WillowMind`'s `SkillManager` refresh (`SkillConstraints`, timed expiry / `ActionSkillArchetype` teardown, state transitions, stack-modifier detach/re-attach, target context rebuild, and exact `Grade` upgrade + `BonusUpgradeList` formula). Confirmed zero lazy package loads across all three overrides, reclassifying `MIND_NOT_LOADED`, `CLASS_NOT_LOADED`, and Reference-mode `WillowMind` to `NotPorted`.
4. **`path_name.rs`:** Confirmed `Object.PathName(None)` returns `"None"`. Verified `GetPathName` emits only `Name` when `Outer == None` (using `:` when `Outer.Class != Core.Package` and `Outer.Outer.Class == Core.Package`, else `.`) and verified the engine's object allocator rejects `InOuter == None` for every class except `Core.Package`, reclassifying outerless non-package runtime objects (`L136`) and unpackaged defaults (`L117`) to `NotPorted` / `VmError.Script` rather than `NotRead`.

### Verification

- Docs-only clean-room analyst lane: no production code was modified and no Rust build was run.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`, `python -I -S tools/leak_gate.py --range origin/main..HEAD`, `git diff --check origin/main...HEAD`, and a `HEAD` blob check for LF/BOM, prose hygiene, and `NATIVE_INDEX.md` formatting.
- All binary-derived rules remain **UNVERIFIED** in the running game pending live bl-sdk checks.
