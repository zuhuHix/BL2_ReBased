## 2026-12-05: Close all 23 remaining `NotRead` stops across nav_join, datastore, levelup, and path_name

AI-assisted (Antigravity).

### Context

Four runtime modules in `ow-world` and `ow-vm` carried 23 remaining `NotRead` stops documented in the clean-room
specification `docs/verification/NATIVE_WORLD_NAV_DATASTORE_LEVELUP_AND_PATH_NAME_GAPS.md` (PR `#977`, decision
`2026-12-05-106`):

1. `crates/ow-world/src/world/nav_join.rs` (11 sites): undecoded BL2 v832 `Engine.Level` untagged tail list pairs
   (`PAIRS`), unloaded kind classes (`KIND_CLASS`), and 9 malformed list-topology / class-mismatch / join-state checks
   (`HALF`, `PARTLY_JOINED`, `WORLD_LOOP`, `LOOP`, `SHARED`, `PAST_END`, `MISSES_END`, `NOT_OF_KIND`, `DECLARED`).
2. `crates/ow-world/src/world/datastore.rs` (4 sites): `HasCompatibilityData`, `StaticGetDlcContentIdForCurrentMap`,
   2-pass `SettingsArrayProviders` construction in `bind_settings_provider`, script-wrapper execution (previously
   refused at the wrapper dispatch boundary), and 4 provider natives (`ParseArrayDelimiter`, `BindProviderInstance`,
   `UnbindProviderInstance`, `GetProviderFieldType`).
3. `crates/ow-world/src/levelup.rs` (5 sites): `WillowMind` under `ParityMode::Reference`, unloaded/slotless
   `WillowMind` / character class (`MIND_NOT_LOADED`, `CLASS_NOT_LOADED`), `SkillManager.RefreshActiveSkills`
   (`skill_refresh`), and `plan_player_resistances` (`StatusEffectsComponent` 10-field base + stack recompute).
4. `crates/ow-vm/src/path_name.rs` (3 sites): unpackaged `Origin::Default` handles, outerless runtime non-package
   handles, and `Object.PathName(None)`.

### Decision

Implement all 23 behavioural closures strictly from the clean-room specification while preserving `ParityMode::Reference`
semantics, keeping `0 native_shadows()`, and hardening every write/call/float/struct boundary:

1. **`crates/ow-world/src/world/nav_join.rs` (11 -> 0 `NotRead`):**
   - Added structural BL2 v832 `Engine.Level` untagged tail decoder `decode_level_list_refs` and resident-handle
     resolver `level_list_pairs` (sections 1-9 of the spec, with strict bounds checks on every count/length and package
     version gates `> 796`, `> 680`, `> 689`, `> 584`). Missing or non-resident list endpoints report `NotPorted`
     without loading; malformed/truncated tails or non-export level objects report `VmError::Script`.
   - Reclassified `KIND_CLASS` to `NotYet::not_ported` and the 9 malformed-list/topology/class-mismatch stops (`HALF`,
     `PARTLY_JOINED`, `WORLD_LOOP`, `LOOP`, `SHARED`, `PAST_END`, `MISSES_END`, `NOT_OF_KIND`, `DECLARED`) to
     `VmError::Script`.
   - Enforced scalar `array_dim == 1` in `object_prop`, preflight `check_write_in` before mutating links,
     slotless/unloaded residency guards preserving `HeapError::SlotMissing`/`Stale`, `DefStore::is_skipped_or_inherited`
     (+ 64-hop runtime `archetype` chain -> write-free `NotYet::not_read`) on every Off list property read, and
     undefined class-stub refusal (`!l.is_defined()` -> `NotYet::not_read`).

2. **`crates/ow-world/src/world/datastore.rs` (4 -> 0 `NotRead`):**
   - Implemented `HasCompatibilityData` (reading `CachedCompatibilityInfo.{A, B, C, D}` and returning `true` iff any
     of the four ints is non-zero) and `StaticGetDlcContentIdForCurrentMap` (reading `WorldInfo` via
     `Actors::world_info()`, resolving the active map package name, and matching `Expansions[].LevelDependencyList`
     via `EngineObject.DLCManager`).
   - Implemented 2-pass `SettingsArrayProviders` construction in `bind_settings_provider` across
     `LocalizedSettingsMappings` and `PVMT_IdMapped` `PropertyMappings` with recursive `check_struct_defined` before
     `zero_struct_checked`.
   - Removed the script-wrapper refusal so the 20 script functions execute directly, implemented `ParseArrayDelimiter`
     (C `wtoi` prefix integer parsing), `BindProviderInstance` and `UnbindProviderInstance` (with `check_write_in` +
     `vm.check_call` before post-write `vm.call`), and `GetProviderFieldType` (`LayerAbsent`), and hardened live Off
     property reads with `DefStore::is_skipped_or_inherited` (+ 64-hop runtime `archetype` chain -> write-free
     `NotYet::not_read`) plus undefined class-stub refusal.

3. **`crates/ow-world/src/levelup.rs` (5 -> 0 `NotRead`):**
   - Reclassified `WillowMind` under `ParityMode::Reference`, `MIND_NOT_LOADED`, and `CLASS_NOT_LOADED` to
     `NotYet::not_ported` (checking `is_unloaded || is_failed || slotless` while preserving `HeapError::SlotMissing`).
   - Implemented `skill_refresh` (`bUpdatingSkills` re-entrancy guard, `SkillConstraints`/`DurationType`
     expiry/`EffectSourceInstanceDataName` -> `NotPorted`, grade formula `base + per_grade * steps + bonus` with
     `BonusUpgradeList` best-diff `9999` selection, `ow_attr` modifier stack remove/re-add with preflight
     `check_modifier_chain`, `NextContextUpdateTime`, and `bForceRefreshModifiersNextTick = false`).
   - Implemented `plan_player_resistances` writing all 10 `StatusEffectsComponent` base fields and stack recomputes in
     `RESISTANCES` order, enforcing scalar `array_dim == 1`, bounds-checked `StructValue.fields`, `.is_finite()` float
     validation, `DefStore::is_skipped_or_inherited` (+ 64-hop runtime `archetype` chain -> write-free
     `NotYet::not_read`) on every Off semantic property read, undefined class-stub refusal, and 4-counter partial-write
     tracking (including `class_code_loads`) while keeping `ParityMode::Reference` untouched.

4. **`crates/ow-vm/src/path_name.rs` (3 -> 0 `NotRead`):**
   - Reclassified unpackaged `Origin::Default` and outerless runtime non-package handles to `NotYet::not_ported`.
   - Implemented `Object.PathName(None)` returning `"None"` under `ParityMode::Off`, `NotYet::not_ported` under
     `ParityMode::Reference`, and `VmError::Script` on mistyped arguments.

### Verification

- **Status:** All binary-derived behavioural rules implemented from
  `docs/verification/NATIVE_WORLD_NAV_DATASTORE_LEVELUP_AND_PATH_NAME_GAPS.md` are **`UNVERIFIED` in the running game**
  until confirmed via `bl-sdk` live checks.
- Verified with synthetic unit tests in `ow-vm` and `ow-world`, full workspace build (`cargo build --workspace -j 8`),
  full workspace tests (`cargo test --workspace -j 8`), `tests/crate_edges_test.py`, `tools/decisions_index.py --check`,
  and `tools/leak_gate.py`.
