## 2026-12-04: GearboxDialogComponent.TriggerEvent in Off (combat dialog pack)

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-COMBAT-DIALOG-TRIGGER-EVENT, branched from `origin/main`
(`0c70b77e09`). Clean room: implemented solely from the tracked verification note `docs/verification/NATIVE_DIALOG.md`
(lines 265 and 280) and existing `crates/ow-combat/src/dialog_templates.rs`; this lane did not read `Borderlands2.exe`,
`local/analysis/`, Ghidra, or REA. No real-game session was run. **Every rule is UNVERIFIED in the running game.**
`ParityMode::Reference` is unchanged.

- **Problem:** Link 3 (`kill_enemy`) and Link 5 (`loot_drop_on_kill`) reach unbound native
  `GearboxFramework.GearboxDialogComponent.TriggerEvent(object,object,object,object)` once `MountDeathNotify` and
  `InventoryActors` pass, while `ow-combat::dialog_templates` only bound `WillowDialogGlobalsDefinition`'s template
  event natives.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - Bound `"GearboxFramework.GearboxDialogComponent.TriggerEvent"` in `crates/ow-combat/src/dialog_templates.rs`
    (`dialog_templates::register`, wired by `ow_combat::go_down::register` / `ow_combat::hit::Pack`) using keep-existing
    `bind_fn`, so `ow-mission`'s `MissionScript` binding stays intact when registered first.
  - Added read-only, load-free, write-free `component_trigger_event` preflight:
    1. Receiver must be resident (`NotYet { NotRead }`) and a `GearboxFramework.GearboxDialogComponent`
       (`VmError::Script` otherwise).
    2. `EventTag` (`arg(0)`) is required and must be `Value::None` or `Value::Object(...)`, and any supplied optional
       arguments `1..=3` (`Other`, `ObjectParameter`, `Reuse`) must be `Value::None` or `Value::Object(...)`
       (`VmError::Script` otherwise); `EventTag == None` is an exact no-op returning `Value::Object(None)`.
    3. Resolves `WorldQuery::globals()` -> scalar `TheDialogManager` (`array_dim == 1`, object property): absent
       `WorldQuery`, `globals() == None`, or `TheDialogManager == None` is an exact no-op returning `Value::Object(None)`
       with zero writes and zero loads; non-resident globals or `TheDialogManager` refuses with typed `NotRead`.
    4. Resident `TheDialogManager` must be a `GearboxFramework.GearboxDialogManager` (or subclass such as
       `WillowDialogManager`, `VmError::Script` otherwise) declaring scalar bool `bEnabled` (`array_dim == 1`,
       `VmError::Script` otherwise): `bEnabled == false` is an exact no-op returning `Value::Object(None)`;
       `bEnabled == true` refuses with typed `NotRead` (`LIVE_COMPONENT_TRIGGER_EVENT`) with zero writes.
- **Tests (synthetic fixtures):**
  - Extended `crates/ow-combat/src/dialog_templates_tests.rs` (4 tests total in module, adding
    `component_trigger_event_no_ops_refusals_and_keep_existing` and covering `TriggerEvent` in `reference_binds_nothing`):
    covers `EventTag == None`, absent `WorldQuery`, `globals == None`, `TheDialogManager == None`, `bEnabled == false`
    (base and `WillowDialogManager`), `bEnabled == true` (`NotRead`), non-resident receiver/globals/manager (`NotRead`),
    malformed receiver/arguments/manager/declarations (`VmError::Script`), keep-existing behavior, `ow_combat::hit::Pack`
    production wiring, zero writes/loads/draws/name-table mutations on every no-op and refusal, and
    `ParityMode::Reference` invariance.
- **Verified:** automated workspace build (0 warnings), workspace tests, `tests/crate_edges_test.py`, and
  `tools/leak_gate.py` (0 errors, 0 warnings); exact counts reported in the lane hand-back.
- **Not verified:** every rule remains UNVERIFIED in the running game; live `GearboxDialogManager` dispatch when
  `bEnabled == true` remains `NotRead`.
- **Sensitive files:** none.
