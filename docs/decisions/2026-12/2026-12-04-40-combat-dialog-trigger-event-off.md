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
    (`dialog_templates::register`, wired by `ow_combat::go_down::register` / `ow_combat::hit::Pack`) through one shared
    VM routing service (`DialogTriggerRoute`) with `ow_combat::dialog_templates::route_component_trigger_event`, and
    routed `ow-mission`'s `MissionScript::bind_use` (`crates/ow-mission/src/bridge.rs`) through it:
    - in `ParityMode::Off`, both registration orders (`combat -> mission` and `mission -> combat`) register with zero
      duplicate-registration errors and zero shadows; load-free receiver and reflected argument validation runs BEFORE
      dispatching, then receivers matching the mission director's `dialog_component` dispatch to
      `MissionScript::n_trigger_event` and all other receivers run the combat `bEnabled`/absent-manager gate (instead of
      returning `UnboundNative`);
    - during registration, real `Vm::find_function` lookup/load failures propagate verbatim instead of collapsing into
      "not declared, or bound by another owner" or being silently skipped (confirmed absence still skips cleanly in
      combat's optional `register`, and foreign-owner bindings report a distinct `VmError::Registration` reason);
    - in `ParityMode::Reference`, `dialog_templates::register` binds nothing and a routed `MissionScript` handles every
      call unchanged.
  - Added read-only, load-free, write-free `component_trigger_event` preflight:
    1. Receiver must be resident (`NotYet { NotRead }`) and a `GearboxFramework.GearboxDialogComponent`
       (`VmError::Script` otherwise).
    2. `EventTag` (`arg(0)`) is required and every supplied argument (`0..=3`: `EventTag`, `Other`, `ObjectParameter`,
       `TemplateEventData`) validates its reflected parameter declaration (`array_dim == 1`, `PropKind::Object`, even
       when `None` is supplied) and, for non-None objects, verifies the object's class against the reflected parameter
       class (`GearboxFramework.GearboxDialogEventTag`, `Engine.Actor`, `Core.Object`,
       `GearboxFramework.GearboxDialogEventData` in cooked `GearboxFramework.upk`) load-free via
       `ClassTable::is_child_of` (`VmError::Script` on mismatch); `EventTag == None` is an exact no-op returning
       `Value::Object(None)`.
    3. Resolves `WorldQuery::globals()` -> scalar `TheDialogManager` (`array_dim == 1`, object property): absent
       `WorldQuery`, `globals() == None`, or `TheDialogManager == None` is an exact no-op returning `Value::Object(None)`
       with zero writes and zero loads; non-resident globals or `TheDialogManager` refuses with typed `NotRead`.
    4. Resident `TheDialogManager` must be a `GearboxFramework.GearboxDialogManager` (or subclass such as
       `WillowDialogManager`, `VmError::Script` otherwise) declaring scalar bool `bEnabled` (`array_dim == 1`,
       `VmError::Script` otherwise): `bEnabled == false` is an exact no-op returning `Value::Object(None)`;
       `bEnabled == true` refuses with typed `NotRead` (`LIVE_COMPONENT_TRIGGER_EVENT`) with zero writes.
- **Tests (synthetic fixtures):**
  - `crates/ow-combat/src/dialog_templates_tests.rs` (7 tests total): models the exact cooked `GearboxFramework.upk`
    parameter classes, optional flags, and return type (`GearboxDialogEventTag`, `Engine.Actor`, `Core.Object`,
    `GearboxDialogEventData`), tests negative class mismatches (including cold unloaded objects with zero loads),
    malformed reflected parameter declarations with supplied `None` (`array_dim != 1`, non-`Object`), pre-dispatch
    rejection of malformed or cold director calls in `Off`, preservation of real `find_function` lookup errors during
    registration, `EventTag == None`, absent `WorldQuery`/`globals`/`TheDialogManager`, `bEnabled == false`/`true`,
    non-resident receiver/globals/manager, shared routing in both registration orders with zero shadows under
    `audit_new_vms(true)`, duplicate route & foreign-owner refusals, `ow_combat::hit::Pack` wiring, and
    `ParityMode::Reference` invariance.
  - `crates/ow-mission/src/bridge/tests.rs` (`combat_and_mission_dialog_trigger_event_compose_in_either_order`):
    verifies `ow_combat::hit::Pack` + `MissionScript::bind_use` composition in both orders in `Off` and `Reference`
    with zero shadows, including verifying malformed director calls in `Off` fail before mutating mission state.
- **Verified:** automated workspace build (0 warnings), workspace tests, `tests/crate_edges_test.py`, and
  `tools/leak_gate.py` (0 errors, 0 warnings); exact counts reported in the lane hand-back.
- **Not verified:** every rule remains UNVERIFIED in the running game; live `GearboxDialogManager` dispatch when
  `bEnabled == true` remains `NotRead`.
- **Sensitive files:** none.
