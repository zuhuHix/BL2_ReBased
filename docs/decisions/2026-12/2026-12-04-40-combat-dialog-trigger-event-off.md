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
      duplicate-registration errors and zero shadows; receivers matching the mission director's `dialog_component`
      dispatch to `MissionScript::n_trigger_event`, and all other receivers run the combat `bEnabled`/absent-manager
      gate (instead of returning `UnboundNative`);
    - in `ParityMode::Reference`, `dialog_templates::register` binds nothing and a routed `MissionScript` handles every
      call unchanged.
  - Added read-only, load-free, write-free `component_trigger_event` preflight:
    1. Receiver must be resident (`NotYet { NotRead }`) and a `GearboxFramework.GearboxDialogComponent`
       (`VmError::Script` otherwise).
    2. `EventTag` (`arg(0)`) is required and any supplied optional arguments `1..=3` (`Other`, `ObjectParameter`,
       `TemplateEventData`) must be `None` or an object whose class is a subclass of the reflected parameter class
       (`GearboxFramework.GearboxDialogEventTag`, `Engine.Actor`, `Core.Object`,
       `GearboxFramework.GearboxDialogEventData` in cooked `GearboxFramework.upk`), checked load-free on the object's
       class (`VmError::Script` on mismatch); `EventTag == None` is an exact no-op returning `Value::Object(None)`.
    3. Resolves `WorldQuery::globals()` -> scalar `TheDialogManager` (`array_dim == 1`, object property): absent
       `WorldQuery`, `globals() == None`, or `TheDialogManager == None` is an exact no-op returning `Value::Object(None)`
       with zero writes and zero loads; non-resident globals or `TheDialogManager` refuses with typed `NotRead`.
    4. Resident `TheDialogManager` must be a `GearboxFramework.GearboxDialogManager` (or subclass such as
       `WillowDialogManager`, `VmError::Script` otherwise) declaring scalar bool `bEnabled` (`array_dim == 1`,
       `VmError::Script` otherwise): `bEnabled == false` is an exact no-op returning `Value::Object(None)`;
       `bEnabled == true` refuses with typed `NotRead` (`LIVE_COMPONENT_TRIGGER_EVENT`) with zero writes.
- **Tests (synthetic fixtures):**
  - `crates/ow-combat/src/dialog_templates_tests.rs` (5 tests total): models the exact cooked `GearboxFramework.upk`
    parameter classes, optional flags, and return type (`GearboxDialogEventTag`, `Engine.Actor`, `Core.Object`,
    `GearboxDialogEventData`), tests negative class mismatches (including cold unloaded objects with zero loads),
    `EventTag == None`, absent `WorldQuery`/`globals`/`TheDialogManager`, `bEnabled == false`/`true`, non-resident
    receiver/globals/manager, malformed declarations, shared routing in both registration orders with zero shadows under
    `audit_new_vms(true)`, duplicate route & foreign-owner refusals, `ow_combat::hit::Pack` wiring, and
    `ParityMode::Reference` invariance.
  - `crates/ow-mission/src/bridge/tests.rs` (`combat_and_mission_dialog_trigger_event_compose_in_either_order`):
    verifies `ow_combat::hit::Pack` + `MissionScript::bind_use` composition in both orders in `Off` and `Reference`
    with zero shadows.
- **Verified:** automated workspace build (0 warnings), workspace tests, `tests/crate_edges_test.py`, and
  `tools/leak_gate.py` (0 errors, 0 warnings); exact counts reported in the lane hand-back.
- **Not verified:** every rule remains UNVERIFIED in the running game; live `GearboxDialogManager` dispatch when
  `bEnabled == true` remains `NotRead`.
- **Sensitive files:** none.
