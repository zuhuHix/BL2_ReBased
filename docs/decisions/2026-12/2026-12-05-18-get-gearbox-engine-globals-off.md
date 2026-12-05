## 2026-12-05: Bind `Engine.GearboxEngineGlobals.GetGearboxEngineGlobals` in Off

AI-assisted (Antigravity / Claude Opus 5.5). Lane `IMPL-GET-GEARBOX-ENGINE-GLOBALS`, clean-room implementation from
`docs/verification/NATIVE_WILLOW_GLOBALS.md` and `docs/verification/NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md`
(section 2, both on `main`). No executable, `local/analysis/`, Ghidra, or REA output was read. No new dependency and no
loosened bounds check.

- **Why:** Unblock link 3 (`kill_enemy`), which reached unbound static native
  `Engine.GearboxEngineGlobals.GetGearboxEngineGlobals()` (returning the same world globals singleton as
  `GearboxFramework.GearboxGlobals.GetGearboxGlobals()` and `WillowGame.WillowGlobals.GetWillowGlobals()`).
- **Cooked UPK export check (`ow-package --exports` on `Engine.upk`):** confirmed the cooked path is
  `Engine.GearboxEngineGlobals.GetGearboxEngineGlobals` (0 parameters, `ReturnValue: Core.ObjectProperty` returning
  `GearboxEngineGlobals`; `GearboxFramework.upk` declares `GearboxGlobals.GetGearboxGlobals`, not
  `GetGearboxEngineGlobals`).
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; rule remains UNVERIFIED in game):**
  - `crates/ow-inventory/src/globals.rs`: added `GET_GEARBOX_ENGINE_GLOBALS = "Engine.GearboxEngineGlobals.GetGearboxEngineGlobals"`,
    added it to `PATHS`, and bound it in `register` (Off only, keep-existing) to `world_globals(vm)` (write-free read,
    `NotYet { LayerAbsent }` when no world globals object is recorded).
  - `crates/ow-mission/src/bridge.rs`: added `Engine.GearboxEngineGlobals.GetGearboxEngineGlobals` to `GLOBALS_NATIVES`
    (so adopted map-route bridges leave it to `ow_inventory::globals::register` with zero shadows) and bound it via
    `bind_optional` to `MissionScript::n_globals` in `bind_natives` for non-adopted `ParityMode::Off` worlds only
    (`ParityMode::Reference` unchanged).
  - `crates/ow-cli/src/cmd/combat/map_route.rs`: updated module doc comment to include `GetGearboxEngineGlobals`.
  - `crates/ow-inventory/src/globals_tests.rs`, `crates/ow-mission/src/bridge/tests.rs`, and
    `crates/ow-mission/src/bridge/adopt_tests.rs`: added synthetic unit tests covering Off singleton return,
    `LayerAbsent` when unset, `ParityMode::Reference` unbound, and zero native shadows (`audit_new_vms`) across
    `ow_inventory::globals::register` + `MissionScript::adopt`.
- **Verification status:** rule remains **UNVERIFIED** in the running game; verified by synthetic unit tests, full
  workspace build/test suite, `tests/crate_edges_test.py`, and `tools/leak_gate.py`.
