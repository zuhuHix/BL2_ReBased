## 2026-12-05: Implement Link 13 injured-state tail natives in ParityMode::Off

AI-assisted (Antigravity). Lane `IMPL-L13-INJURED-TAIL-NATIVES` (clean room: implemented solely from tracked own-words
verification notes and cooked package declarations without reading the executable, `local/analysis/`, Ghidra, or REA
output).
Specification: `docs/verification/NATIVE_L13_INJURED_TAIL.md` (PR #879, decision `2026-12-05-06`, with approved Hub
rulings R1, R2 [strict option], and R3, plus PR #879 Sol r1/r2 spec refinements), plus cross-crate wiring of
already-documented natives from `NATIVE_AI_MELEE.md`, `NATIVE_CONTROLLER_HELPERS.md`, `NATIVE_SKILLS.md`,
`NATIVE_PARTICLE_ACTIVATION.md`, and `NATIVE_ATTACH_MESH_TO_PICKUP.md`.
Status: **UNVERIFIED** in the running game. `ParityMode::Reference` is unchanged.

## Context

Link 13 (`go_down`: `WillowPlayerPawn.injured.BeginState` -> `SetupInjuredState`, `SetBehindView`, `ForceKillSkillsOff`,
`ClearEnemyTargetQueues`, `PostPlayerEvent`, `GoToInjuredAndTargeted`, `ShowScreenParticle`) reached 13 newly read
natives documented in `NATIVE_L13_INJURED_TAIL.md` plus six already-documented cross-crate natives that were either
unbound in `ow-combat` / `ow-skills` or lacked `HeadlessPresentation` coordination. Additionally,
`crates/ow-combat/src/hit.rs` listed `WillowGame.WillowPlayerController.NotifyInstinctSkillAction` inside
`PRESENTATION_NO_OPS` as an unconditional no-op in both `Reference` and `Off`, even though `ISA_KilledEnemy (2)` drives
kill-skill timer activation and refresh.

## Decision

1. **Dedicated Off-only module (`crates/ow-combat/src/l13_injured_tail.rs`, wired from `crates/ow-combat/src/go_down.rs`
   and exported from `crates/ow-combat/src/lib.rs`):**
   - `ParityMode::Reference` binds nothing and stays completely unchanged.
   - Every native checks receiver and referenced-object residency load-free (`NotRead` when unloaded/failed/slotless),
     validates declared property kinds and scalar `array_dim == 1` (`VmError::Script` on mismatch), rejects non-finite
     float arguments (`VmError::Script`), dry-runs every heap write via `Heap::check_write_in` before committing any
     mutation, and marks any unexpected error after a first write in multi-write commits with
     `NotYet::after_partial_writes`.
2. **Post-process overlay natives (`§2.1`–`§2.3`, Approved Ruling R1):**
   - `WillowPlayerController.SetupPostProcessOverlay(int Index, bool bReset)` and
     `UpdatePlayerPostProcessOverlay(float DeltaTime)`: pure in-memory simulation over `PostProcessOverlayList` with
     OOB no-op, `bReset` reset to `PPUPDATEPHASE_None (0)` / `0.0`, hold-forever guard (`SceneInterpolationDuration <
     0.0`), phase transitions (`None -> TransitionIn -> TransitionHold -> TransitionOut -> removal`), queue pruning when
     `ClearOverlayQueueAfterTransition` is set, and atomic array commit. Duration bounds are read lazily per selected
     transition branch so NaN in an unused bound never blocks a valid transition or removal; non-finite
     `SceneInterpolationDuration` (when `!bReset`) or a non-finite selected transition bound returns typed `NotRead` with
     zero writes (matching `§2.1`). When `Min == Max`, uses deterministic `Min` (skipping a C runtime `rand()` draw is
     `UNVERIFIED`); when `Min != Max`, refuses write-free with typed `NotPorted` (matching
     `NATIVE_PARTICLE_ACTIVATION.md` `DELAY_RANGE`).
   - `WillowPlayerController.TickPostProcessChainModifiers(float DeltaTime)`: exact no-op when `WorldInfo == None` or
     `PostProcessChainRecords` is empty regardless of `HeadlessPresentation`; when non-empty, logs
     `TICK_PP_CHAIN_HEADLESS_LINE` and returns `Ok(())` under `HeadlessPresentation` (R1), or refuses write-free with
     typed `NotPorted` when disabled.
3. **Weapon zoom, instance-data visibility, and injured anim-node override (`§3.1`–`§3.3`, Approved Ruling R3):**
   - `WillowWeapon.bZoomed()`: load-free, write-free read of `ZoomState != ZST_NotZoomed (0)`.
   - `PrimitiveComponent.SetOwnerNoSee(bool)` and `WillowPawn.SetInstanceDataOwnerVisibility(bool)`: single
     registration owner in `crates/ow-inventory/src/attach_mesh.rs` (`bind_engine_owner_no_see` +
     `OwnerNoSeeHeadlessPolicy` installed by `ow-combat`, composing with `attach_mesh::register` in either pack order
     with zero duplicates and zero shadows). Uses `plan_flag` so `Owner`, `Scene`, `bNeedsReattach`, and `bOwnerNoSee`
     declarations are validated BEFORE the equality shortcut while reattach field values are read only on the non-equal
     branch; preserves `REATTACH_OWNER_NOT_LOADED` (`NotRead`) and `REATTACH_SCENE` (`NotRead`); bypasses only the
     deferred-reattach owner refresh (`REATTACH_OWNER`) under `HeadlessPresentation` (logging
     `SET_OWNER_NO_SEE_HEADLESS_LINE` and committing `bOwnerNoSee` + `bNeedsReattach = true`, or refusing write-free
     with typed `NotPorted` when disabled in a combat world). `SetInstanceDataOwnerVisibility` preflights every matching
     component atomically before writing any component.
   - `WillowPlayerPawn.UpdateInjuredOverrideAnimNode()`: matches `AnimNode.FindAllAnimNodes`
     (`ow-world/src/world/blend_setters.rs`), requiring `Mesh.Animations.SkelComponent == Some(Mesh)` and non-empty
     `Mesh.AnimTickArray` (`NotRead` `NO_TICK_LIST` otherwise), preflights every matching `'InjuredOverride'`
     `WillowAnimNodeBlendSwitch`, and writes `DesiredSwitch = ChildSwitches[0]` when `UseInjuredDefinitionOverride >= 1`
     else `ChildSwitches[1]`.
4. **Instinct skills, player events, and stats (`§4.1`–`§4.3`, Approved Ruling R2):**
   - `WillowPlayerController.NotifyInstinctSkillAction(byte)`: skipped from `hit.rs`'s `PRESENTATION_NO_OPS` loop in
     `ParityMode::Off` only (`Reference` keeps its unconditional no-op unchanged); in `Off`, returns `Ok(None)` for all
     values `!= ISA_KilledEnemy (2)` and typed `NotRead` for `ISA_KilledEnemy (2)`.
   - `PlayerEventProviderDefinition.OnPlayerEvent(out Handle, byte EventOutput, opt Object, opt Object)`: validates the
     declared `BehaviorConsumerHandle` struct type and scalar `Int` `PID`, runs provider residency immediately after the
     `BehaviorProviderDefinition == None` guard (before kernel/PID checks), treats absent/released/crate-owned PIDs
     without an active kernel consumer as inactive no-ops, and uses link-filtered preflight and dispatch on
     `ow_behavior::kernel::Provider` (`check_payload_for_link` + `fire_event_for_link`) so only event entries matching
     both `"OnPlayerEvent"` and `EventOutput` are checked and fired, payload object paths are resolved before any kernel
     mutation, and absent or refused outputs leave trigger counts and variable bindings untouched.
   - `WillowBaseStats.IncrementIntStat(name, opt int)` (strict R2): always refuses write-free with typed `NotRead` on a
     non-None receiver (`WillowPlayerStats` or base `WillowBaseStats`) regardless of `HeadlessPresentation`.
5. **Screen-particle and component presentation setters (`§5.1`–`§5.5`, Approved Ruling R3):**
   - `ActorComponent.SetTickGroup(byte)`: direct reflected write of `TickGroup` per `§5.1` (no stand-in needed;
     UNVERIFIED).
   - `PrimitiveComponent.SetAbsolute(opt bool, opt bool, opt bool)`: preserves omitted arguments from current flags;
     follows the deferred-transform owner gate settled in decision `2026-12-05-06` / PR #879 r2 (matching
     `NATIVE_ATTACH_MESH_TO_PICKUP.md` §2.1): unloaded owners always return `NotRead`, ordinary live owners
     (`!bStatic && !bTickIsDisabled`), deleting owners (`bDeleteMe`), and unowned unattached components succeed without
     R3, and only branches that would trigger an unread refresh (owned `(bStatic || bTickIsDisabled) && !bDeleteMe`, or
     ownerless `bAttached`) are gated by R3 (`HeadlessPresentation` ON commits all four flags + logs; OFF returns
     `NotPorted`).
   - `PrimitiveComponent.SetOnlyOwnerSee`, `SetIgnoreOwnerHidden`, `SetDepthPriorityGroup`, `SetInWorldForeground`:
     validate args/declarations and dry-run writes before R3 check; commit reflected property + log under
     `HeadlessPresentation`, or refuse write-free with `NotPorted` when disabled.
   - `ParticleSystemComponent.SetMaterialParameter(name, Object)`: direct reflected update per `§5.4` (`'None'` name
     no-op, `MaterialInterface` check, `PSPT_Material (7)` update/append, `bIsViewRelevanceDirty = (old != new)`, no
     stand-in needed; UNVERIFIED).
   - `ParticleSystemComponent.SetFloatParameter(name, float)`: classifies `Template` name load-free from the heap
     object's `FName`; direct `InstanceParameters` (`PSPT_Scalar (1)`) update on other templates, and on
     `Part_DownState_Screen` logs and skips the visual lifetime clamp while updating `InstanceParameters` under
     `HeadlessPresentation` (`NotPorted` when disabled).
6. **Cross-crate wiring (zero duplicates, zero shadows):**
   - `ParticleSystemComponent.SetTemplate` and `ActivateSystem`: exposed as standalone `pub fn` helpers
     (`run_set_template`, `run_activate_system`) in `crates/ow-inventory/src/attach_mesh/particle_activation.rs` (with
     `ActivateSystem`'s step 0 template-object and step 1 `!particles_allowed` / `DetailMode` guards running ahead of
     `Template` resolution) and bound in `l13_injured_tail::register`. `crates/ow-cli/src/cmd/slice_gate.rs` wires the
     approved logged `ParticleEngineFlags::SLICE` input (`#597` ruling 1) into combat slice setup (`Off` only).
   - **Approved Hub Ruling L14-R4 (`ParityMode::Off` only, extending `2026-12-04-05` & `2026-12-05-11` L14-R2,
     UNVERIFIED):** when `HeadlessPresentation` is enabled in `ParityMode::Off` (independent of `ParticleEngineFlags`,
     matching every other `HeadlessPresentation` native in `ow-combat` while leaving `equip_run.rs` untouched since
     `equip_run.rs` never enables `HeadlessPresentation`), `psc_set_template_native` requires a resident
     `ParticleSystemComponent`, validates `NewTemplate` (allowing `None` or unloaded lazy handles without loading, and
     requiring `Engine.ParticleSystem` when resident) and `Template` / optional `bIsViewRelevanceDirty` declarations
     write-free, commits `Template` (and `bIsViewRelevanceDirty = true` if declared), skips particle activation / LOD /
     render reattach, and logs `SET_TEMPLATE_HEADLESS_LINE`; `psc_activate_system_native` requires a resident
     `ParticleSystemComponent`, validates declared scalar bool properties (`bIsActive`, `bSuppressSpawning`,
     `bWasDeactivated`, `bWasCompleted`, and `bJustAttached` when `bFlagAsJustAttached` is true) write-free, commits
     those reflected flags (`true`, `false`, `false`, `false`, and `bJustAttached = true`), skips emitter simulation /
     audio / render reattach, and logs `ACTIVATE_SYSTEM_HEADLESS_LINE`. Whenever `HeadlessPresentation` is disabled,
     both natives delegate unchanged to `run_set_template` and `run_activate_system`. `ParityMode::Reference` remains
     unchanged.
   - `GearboxFramework.AIComponent.ForceRemoveTarget(Actor)`: no-op when `Target == None` or absent from `CurrentTarget`
     and `Targets`; typed `NotRead` when present.
   - `WillowPlayerController.PlayUIAkEvent` and `GetHUDMovie`: single shared registration owner in
     `l13_injured_tail::route_controller_helpers` (`ControllerHelperRoutes`), called by `crates/ow-mission/src/bridge.rs`
     so both pack registration orders compose with zero duplicates and zero shadows while keeping `Reference` and
     standalone `ow-mission` behavior unchanged.
   - `PlayerSkillTree.AllSkillsOfType(byte, out SkillDefinition)`: bound via `ow_skills::tree::register_all_skills_of_type`
     (called idempotently from both `ow_skills::tree::Pack` and `ow_skills::tree::init::Pack` in `Off` only) reading
     initialized trees from `ow_skills::tree::Trees` and enforcing `SkillTree::skills_of_type`'s proficiency policy.

## Verification

- **Automated tests (synthetic fixtures only; `UNVERIFIED` in the running game):**
  - `cargo build --workspace -j 8`: succeeded with 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: 4,287 passed, 0 failed, 59 ignored (`ow-combat` lib unit tests: 507
    passed, 0 failed, 2 ignored, including 12 `l13_injured_tail` tests; `ow-skills`: 198 passed, 0 failed, 3 ignored,
    including `all_skills_of_type_iterates_initialized_trees_and_enforces_proficiency_policy`; `ow-inventory`: 602
    passed, 0 failed; `ow-mission`: 254 passed, 0 failed; `ow-behavior`: 176 passed, 0 failed; `ow-cli`: 229 passed, 0
    failed, 8 ignored).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline 0e7f48d14`: OK.
  - `python -I -S tools/leak_gate.py --range 0e7f48d14..HEAD`: 0 errors, 0 warnings.
  - `git diff --check 0e7f48d14..HEAD`: clean; 0 CR bytes in all committed blobs.
  - `ctest` and `tools/verify_packages.py`: not run on this Rust-only PR (no C++ or package-reader changes).
- **Visual validation:** not applicable (headless gameplay/presentation rules).
- **Runtime / real-game validation:** not run (Runner R handles the installed `--slice-gate` run). Every rule stays
  `UNVERIFIED` in the running game.

## Open items

- Live bl-sdk verification of all 13 rules in `NATIVE_L13_INJURED_TAIL.md` (including whether `SetupPostProcessOverlay`
  skips `rand()` when `Min == Max` and whether `bIsViewRelevanceDirty` matches `SetMaterialParameter`).
- Porting `WillowPlayerController.NotifyInstinctSkillAction(ISA_KilledEnemy)` kill-skill timer activation,
  `WillowPlayerStats.IncrementIntStat` (`MapProperty` + challenge manager), and `AIComponent.ForceRemoveTarget`
  target-removal teardown.
