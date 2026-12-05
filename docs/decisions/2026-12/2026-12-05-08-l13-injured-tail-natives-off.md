## 2026-12-05: Implement Link 13 injured-state tail natives in ParityMode::Off

AI-assisted (Antigravity). Lane `IMPL-L13-INJURED-TAIL-NATIVES` (clean room: implemented solely from tracked own-words
verification notes and cooked package declarations without reading the executable, `local/analysis/`, Ghidra, or REA
output).
Specification: `docs/verification/NATIVE_L13_INJURED_TAIL.md` (PR #879, decision `2026-12-05-06`, with approved Hub
rulings R1, R2 [strict option], and R3, plus Sol r1/r2 spec refinements), plus cross-crate wiring of already-documented
natives from `NATIVE_AI_MELEE.md`, `NATIVE_CONTROLLER_HELPERS.md`, `NATIVE_SKILLS.md`,
`NATIVE_PARTICLE_ACTIVATION.md`, and `NATIVE_ATTACH_MESH_TO_PICKUP.md`.
Status: **UNVERIFIED** in the running game. `ParityMode::Reference` is unchanged.

## Context

Link 13 (`go_down`: `WillowPlayerPawn.injured.BeginState` -> `SetupInjuredState`, `SetBehindView`, `ForceKillSkillsOff`,
`ClearEnemyTargetQueues`, `PostPlayerEvent`, `GoToInjuredAndTargeted`, `ShowScreenParticle`) reached 13 newly read
natives documented in `NATIVE_L13_INJURED_TAIL.md` plus six already-documented cross-crate natives that were either
unbound in `ow-combat` or lacked `HeadlessPresentation` coordination. Additionally, `crates/ow-combat/src/hit.rs`
listed `WillowGame.WillowPlayerController.NotifyInstinctSkillAction` inside `PRESENTATION_NO_OPS` as an unconditional
no-op in both `Reference` and `Off`, even though `ISA_KilledEnemy (2)` drives kill-skill timer activation and refresh.

## Decision

1. **Dedicated Off-only module (`crates/ow-combat/src/l13_injured_tail.rs`, wired from `crates/ow-combat/src/go_down.rs`
   and exported from `crates/ow-combat/src/lib.rs`):**
   - `ParityMode::Reference` binds nothing and stays completely unchanged.
   - Every native checks receiver and referenced-object residency load-free (`NotRead` when unloaded/failed/slotless),
     validates declared property kinds and scalar `array_dim == 1` (`VmError::Script` on mismatch), rejects non-finite
     floats (`VmError::Script`), dry-runs every heap write via `Heap::check_write_in` before committing any mutation,
     and marks any unexpected error after a first write in multi-write commits with `NotYet::after_partial_writes`.
2. **Post-process overlay natives (`§2.1`–`§2.3`, Approved Ruling R1):**
   - `WillowPlayerController.SetupPostProcessOverlay(int Index, bool bReset)` and
     `UpdatePlayerPostProcessOverlay(float DeltaTime)`: pure in-memory simulation over `PostProcessOverlayList` with
     OOB no-op, `bReset` reset to `PPUPDATEPHASE_None (0)` / `0.0`, hold-forever guard (`SceneInterpolationDuration <
     0.0`), phase transitions (`None -> TransitionIn -> TransitionHold -> TransitionOut -> removal`), queue pruning when
     `ClearOverlayQueueAfterTransition` is set, and atomic array commit. When `Min == Max`, uses deterministic `Min`
     (skipping a C runtime `rand()` draw is `UNVERIFIED`); when `Min != Max`, refuses write-free with typed `NotPorted`
     (matching `NATIVE_PARTICLE_ACTIVATION.md` `DELAY_RANGE`).
   - `WillowPlayerController.TickPostProcessChainModifiers(float DeltaTime)`: exact no-op when `WorldInfo == None` or
     `PostProcessChainRecords` is empty regardless of `HeadlessPresentation`; when non-empty, logs
     `TICK_PP_CHAIN_HEADLESS_LINE` and returns `Ok(())` under `HeadlessPresentation` (R1), or refuses write-free with
     typed `NotPorted` when disabled.
3. **Weapon zoom, instance-data visibility, and injured anim-node override (`§3.1`–`§3.3`, Approved Ruling R3):**
   - `WillowWeapon.bZoomed()`: load-free, write-free read of `ZoomState != ZST_NotZoomed (0)`.
   - `PrimitiveComponent.SetOwnerNoSee(bool)` and `WillowPawn.SetInstanceDataOwnerVisibility(bool)`: preserve all
     existing `NATIVE_ATTACH_MESH_TO_PICKUP.md` declaration checks before equality shortcut, owner residency (`NotRead`),
     and ownerless non-zero `Scene` (`NotRead`) rules; bypass only the deferred-reattach owner refresh under
     `HeadlessPresentation` (logging `SET_OWNER_NO_SEE_HEADLESS_LINE` and committing `bOwnerNoSee` + `bNeedsReattach =
     true`), or refuse write-free with typed `NotPorted` when disabled. `SetInstanceDataOwnerVisibility` preflights
     every matching component atomically before writing any component. `crates/ow-inventory/src/attach_mesh.rs` adds a
     `CombatOwnerNoSeeBound` reuse marker (`mark_owner_no_see_bound`) matching `EngineAttachBound` so `hit::Pack` +
     `ow_inventory::attach_mesh::register` produce zero duplicate registrations and zero shadows.
   - `WillowPlayerPawn.UpdateInjuredOverrideAnimNode()`: walks `Mesh.AnimTickArray` (refusing with `NO_TICK_LIST`
     `NotRead` when empty), preflights every matching `'InjuredOverride'` `WillowAnimNodeBlendSwitch`, and writes
     `DesiredSwitch = ChildSwitches[0]` when `UseInjuredDefinitionOverride >= 1` else `ChildSwitches[1]`.
4. **Instinct skills, player events, and stats (`§4.1`–`§4.3`, Approved Ruling R2):**
   - `WillowPlayerController.NotifyInstinctSkillAction(byte)`: skipped from `hit.rs`'s `PRESENTATION_NO_OPS` loop in
     `ParityMode::Off` only (`Reference` keeps its unconditional no-op unchanged); in `Off`, returns `Ok(None)` for all
     values `!= ISA_KilledEnemy (2)` and typed `NotRead` for `ISA_KilledEnemy (2)`.
   - `PlayerEventProviderDefinition.OnPlayerEvent(out Handle, byte EventOutput, opt Object, opt Object)`: explicit guard
     order (no provider -> no-op; missing kernel -> no-op; inactive/released handle -> no-op; crate-owned handle ->
     `NotPorted`; unloaded provider -> `NotRead`), reuses `Provider::check_payload("OnPlayerEvent", &[Instigator, Other])`
     before `Provider::fire_event_with` with `link_id = EventOutput` so unsupported variable targets refuse write-free
     before mutating trigger counts or bindings.
   - `WillowBaseStats.IncrementIntStat(name, opt int)` (strict R2): always refuses write-free with typed `NotRead` on a
     non-None receiver (`WillowPlayerStats` or base `WillowBaseStats`) regardless of `HeadlessPresentation`.
5. **Screen-particle and component presentation setters (`§5.1`–`§5.5`, Approved Ruling R3):**
   - `ActorComponent.SetTickGroup(byte)`: full native parity write of `TickGroup`.
   - `PrimitiveComponent.SetAbsolute(opt bool, opt bool, opt bool)`: preserves omitted arguments from current flags;
     ordinary owners (`!bStatic && !bTickIsDisabled` or `bDeleteMe`) and unowned unattached components succeed without
     R3; unloaded owners always return `NotRead`; only refresh-triggering owned/attached calls are gated by R3
     (`HeadlessPresentation` ON commits all four flags + logs; OFF returns `NotPorted`).
   - `PrimitiveComponent.SetOnlyOwnerSee`, `SetIgnoreOwnerHidden`, `SetDepthPriorityGroup`, `SetInWorldForeground`:
     validate args/declarations and dry-run writes before R3 check; commit reflected property + log under
     `HeadlessPresentation`, or refuse write-free with `NotPorted` when disabled.
   - `ParticleSystemComponent.SetMaterialParameter(name, Object)`: full native parity (`'None'` name no-op,
     `MaterialInterface` check, `PSPT_Material (7)` update/append, `bIsViewRelevanceDirty = (old != new)`).
   - `ParticleSystemComponent.SetFloatParameter(name, float)`: classifies `Template` name load-free from the heap
     object's `FName`; full native parity on other templates, and on `Part_DownState_Screen` logs and skips the visual
     lifetime clamp while updating `InstanceParameters` (`PSPT_Scalar (1)`) under `HeadlessPresentation` (`NotPorted`
     when disabled).
6. **Cross-crate wiring (zero duplicates, zero shadows):**
   - `ParticleSystemComponent.SetTemplate` and `ActivateSystem`: exposed as standalone `pub fn` helpers
     (`run_set_template`, `run_activate_system`) in `crates/ow-inventory/src/attach_mesh/particle_activation.rs` and
     bound in `l13_injured_tail::register`.
   - `GearboxFramework.AIComponent.ForceRemoveTarget(Actor)`: no-op when `Target == None` or absent from `CurrentTarget`
     and `Targets`; typed `NotRead` when present.
   - `WillowPlayerController.PlayUIAkEvent` and `GetHUDMovie`: bound in `l13_injured_tail::register` per
     `NATIVE_CONTROLLER_HELPERS.md`, with `crates/ow-mission/src/bridge.rs` reusing already-bound Off handlers via
     `is_bound_unaudited` (`Reference` and standalone `ow-mission` unchanged).
   - `PlayerSkillTree.AllSkillsOfType(byte, out SkillDefinition)`: bound via `vm.register_iterator` yielding matching
     resident `SkillDefinition`s into out-param slot `1`.

## Verification

- **Automated tests (synthetic fixtures only; `UNVERIFIED` in the running game):**
  - `cargo build --workspace -j 8`: succeeded with 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: 4,285 passed, 0 failed, 59 ignored (`ow-combat` lib unit tests: 506
    passed, 0 failed, 2 ignored, including 11 new `l13_injured_tail` tests; `ow-inventory`: 602 passed, 0 failed;
    `ow-mission`: 254 passed, 0 failed; `ow-cli`: 229 passed, 0 failed, 8 ignored).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: verified cleanly with temporary number before
    restoring placeholder `NNN`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors, 0 warnings.
  - `git diff --check origin/main..HEAD`: clean; 0 CR bytes in all committed blobs.
- **Visual validation:** not applicable (headless gameplay/presentation rules).
- **Runtime / real-game validation:** not run (Runner R handles the installed `--slice-gate` run). Every rule stays
  `UNVERIFIED` in the running game.

## Open items

- Live bl-sdk verification of all 13 rules in `NATIVE_L13_INJURED_TAIL.md` (including whether `SetupPostProcessOverlay`
  skips `rand()` when `Min == Max` and whether `bIsViewRelevanceDirty` matches `SetMaterialParameter`).
- Porting `WillowPlayerController.NotifyInstinctSkillAction(ISA_KilledEnemy)` kill-skill timer activation,
  `WillowPlayerStats.IncrementIntStat` (`MapProperty` + challenge manager), and `AIComponent.ForceRemoveTarget`
  target-removal teardown.
