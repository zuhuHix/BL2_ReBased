## 2026-12-07: Host world Off map bring-up, player exposure, and clean-room Matinee runtime (H-WORLD-TICK1)

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

`crates/ow-host/src/world.rs` previously loaded a map via `ow_world::world::mapload::load_map` without running the
Off-mode map bring-up (`bring_up_map_for_play`) or local-player spawn (`spawn_play_actor`) that `ow-cli`'s
`combat::map_route::build` runs, left `World::set_state_step` unset, and had no `SeqAct_Interp` playback runtime, so
tick 1 halted immediately on every Matinee-bound `PHYS_Interpolating` actor (`WillowSpectatorPoint` first on
Sanctuary, recorded in decisions `2026-11-19-22` and `2026-11-19-53`). Meanwhile `crates/ow-defs/src/store/collection/tests.rs:84`
carried one test-only `unused_mut` warning from the Phase 4 baseline.

No dependency was added, no bounds check was loosened, no `NotYet` guard was weakened without a published own-words
`NATIVE_*.md` reading (rule R3), and no real-game session or heavy installed run (`--slice-gate`, `--walk`, `--play`)
was performed in this lane. Every rule implemented below stays `UNVERIFIED` in the running game.

### Decision

1. **Off-mode map bring-up and local-player spawn (`crates/ow-host/src/world.rs`):**
   - `build_installed` in `ParityMode::Off` mirrors `crates/ow-cli/src/cmd/combat/map_route.rs` (`build`) and
     `crates/ow-cli/src/cmd/combat.rs` (`world`): passes `ow_combat::hit::Pack`, `ow_skills::action_skill::manager::Pack`,
     `ow_world::world::pawn_data::Pack`, and `ow_skills::tree::init::Pack` to `World::new`; registers the Off-mode
     native packs and engine services via `register_host_off_packs` (offline engine, PhysX level 0, material
     instances, `AttachComponent`, inventory iterators, `GetInventoryPawn`, `PlayAkEvent`, `RemoveAttributeModifier`,
     `GetBehaviorContext`, starting-value preloads, links 5/13/14 queries and `ResolveContext`, `AddAttributeModifier`,
     special-move natives and `GetSMComponent`, `ow_ai::awareness::vm::Pack`, globals natives, and
     `GetBehaviorKernel`); wires `world.set_state_step(Rc::new(ow_vm::states::process_state))`; instantiates
     `WillowGame.WillowGlobals` with `GD_Globals.General.Globals` and `Engine.LocalPlayer` (both logged transparently
     as `UNVERIFIED` harness inputs); runs `load_map`, `bring_up_play_world` (`bring_up_map_for_play` with
     `RouteMode::EveryActor` and `reset_time: true` over `installed_default_game`, then `spawn_play_actor` with
     `NetIdAnswer::Empty` and `ROLE_SimulatedProxy`).
   - Exposes spawned player controller and possessed pawn metadata via `PlayerActor` on `LoadSummary::player` and
     `WorldFrame::player` (refreshed on `WorldLink::spawn` and after every `step` via `read_player`), plus transparent
     harness lines in `LoadSummary::harness_notes`, while keeping all existing public signatures and `play.rs` /
     `main.rs` callers backwards-compatible.
   - `ParityMode::Reference` keeps the pre-existing `load_map`-only path (`register_host_off_packs` is a no-op,
     `bring_up_play_world` refuses write-free with `NotYet::not_ported`).

2. **Clean-room `SeqAct_Interp` activation and playback runtime (`crates/ow-host/src/world/matinee.rs`,
   `crates/ow-host/src/world/matinee/track.rs`, `crates/ow-host/src/world.rs`):**
   - Implements `MoveTrackInst` (`RigidTransform`, `init_inst`, `rebaseline`, `eval_pose` with `MoveFrame::World`,
     `MoveFrame::RelativeToInitial`, reference axis re-normalization, `BaseTransform` composition, `RotMode::Ignore`,
     and whole-turn winding), `EventTrack` / `EventTrackInst` (half-open intervals with 0.0001 end nudges and
     forward/backward/jump flags), and `TrackGate` (`bDisableTrack`, `bIsRecording`, `ActiveCondition`,
     `TrackPlayDirection`) strictly from `docs/verification/NATIVE_KISMET_MATINEE.md`, with strict scalar/field
     validation (`array_dim == 1`, finite floats, exact `PropKind`).
   - Implements `MatineeRuntime` (`Activated`, `InitInterp`, `UpdateOp`, `StepInterp`, `UpdateInterp`, `Deactivated`,
     and `Input::{Play, Reverse, Stop, Pause, ChangeDir, LastFrame}`) from `NATIVE_KISMET_MATINEE.md`, installed in
     `ParityMode::Off` via `install_physics_with_matinee` (using `ow_world::world::add_tick_hook` under
     `MATINEE_TICK_HOOK_KEY`):
     - **Inactive ops** (`!active && !pending_at_load && !bIsPlaying`) do not move their bound actors and do not block
       `PHYS_Interpolating` physics until activated by an impulse. (`UNVERIFIED`: external `SetPosition` script calls
       and spawn-overlap trigger touches are not wired into `MatineeRuntime::activate` yet.)
     - **Level-load ops** (`Start::AtLoad`) are queued and activated on tick 1 (`Play` or their wired `InputLinkIdx`),
       advancing `Position` and applying `MoveTrack` poses to their bound group actors. (`UNVERIFIED`: intermediate
       Kismet ops such as `SeqAct_Delay` or `SeqCond_*` between the load event and `SeqAct_Interp` are not evaluated
       yet, and `NATIVE_KISMET_MATINEE.md` marks the pose-application runtime dispatch `UNCERTAIN`.)
     - **Unread features stay strictly `NotYet::not_read`** with write-free, load-free preflight (read-only
       `classes.by_path` lookups; `WriteMark::mark_all` prefixes `stopped after partial writes: ` only when a heap
       write or lazy load occurred): `InterpGroupDirector`, any active track class outside `InterpTrackMove` and
       `InterpTrackEvent` (`InterpTrackAkEvent`, `InterpTrackToggle`, `InterpTrackVisibility`, `InterpTrackAnimControl`,
       `InterpTrackFloatProp`, `InterpTrackVectorProp`, `InterpTrackColorProp`, `InterpTrackFloatMaterialParam`,
       `InterpTrackVectorMaterialParam`, `InterpTrackDirector`, `InterpTrackFaceFX`), quaternion interpolation,
       sub-tracks, lookup keys, `IMR_LookAtGroup`, `bIsSkipped`, `bInterpForPathBuilding`, negative `PlayRate`, live
       `Actor.Attached` actors on a Matinee-moved actor, incomplete binding scans or Kismet graphs, unmanaged ops, and
       ops already marked `bIsPlaying` outside `MatineeRuntime`.
   - `ParityMode::Reference` is unchanged: `physics_step_with_matinee` delegates to `physics_rule`, `MatineeRuntime`
     returns `NotYet::not_ported` write-free, and `add_tick_hook` is a no-op.

3. **Host physics modes and `PHYS_Rotating` audit (`crates/ow-host/src/world.rs`):**
   - Audited `docs/verification/NATIVE_ENGINE_CORE.md`, `NATIVE_PLAYER_MOVEMENT.md`, `NATIVE_KISMET_MATINEE.md`,
     `NATIVE_INDEX.md`, and all `docs/verification/NATIVE_*.md` records. The rotating physics step (how
     `RotationRate * DeltaTime` becomes rotator units, `bRotateToDesired`, `DesiredRotation`, `bFixedRotationDir`,
     and collision blocking) has **no** own-words reading in `NATIVE_ENGINE_CORE.md` or any other `NATIVE_*.md` file
     (`NATIVE_ENGINE_CORE.md` only names `PHYS_Rotating` in the `Role == 0` physics list and `Spawn`'s `FindBase` gate).
   - Under rule R3 and the clean-room rule, `PHYS_Rotating` therefore stays strictly `NotYet::not_read` (naming
     `NATIVE_ENGINE_CORE.md`) for both `bRotateToDesired == false` and `true`, leaving `Rotation` untouched, alongside
     `PHYS_Walking`, `PHYS_Falling`, `PHYS_NavMeshWalking`, and `World::tick`'s `Base` guard.

4. **Test warning cleanup (`crates/ow-defs/src/store/collection/tests.rs:84`):**
   - Changed `let mut template =` to `let template =` to clear the 1 remaining workspace `unused_mut` test warning.

### Remaining Sanctuary tick-1 stops (for hub / analyst triage)

Based on the Sanctuary physics and Matinee censuses recorded in decisions `2026-11-19-22` and `2026-11-19-53`
(no new installed run was made by this feature lane), the remaining tick-1 stops after this lane are:

1. **Active load-started Matinee ops with unread track classes (20 `AtLoad` ops on Sanctuary; needs analyst lane):**
   `InterpTrackAkEvent`, `InterpTrackToggle`, `InterpTrackVisibility`, `InterpTrackAnimControl`,
   `InterpTrackFloatProp`, `InterpTrackVectorProp`, `InterpTrackColorProp`, `InterpTrackFloatMaterialParam`,
   `InterpTrackVectorMaterialParam`, `InterpTrackDirector`, `InterpGroupDirector`, and the 1 quaternion
   `InterpTrackMove` (168 of 169 Sanctuary movement tracks decode without quaternions).
2. **`PHYS_Rotating` (2 `InterpActor` placements with `RotationRate` yaw 1,820; needs analyst lane):**
   The rotating physics step has no reading in `NATIVE_ENGINE_CORE.md` (conversion of `RotationRate * DeltaTime` to
   rotator units, `bRotateToDesired`, `DesiredRotation`, `bFixedRotationDir`, and collision blocking).
3. **`World::tick` `Actor.Base` rigid-body guard (23 placed actors on Sanctuary; needs analyst lane):**
   Owned by `ow-world` (`crates/ow-world/src/world.rs`), awaiting a reading of the base rigid-body movement check.
4. **AI walking and nav-mesh walking (9 `PHYS_Walking` + 2 `PHYS_NavMeshWalking` `WillowAIPawn` actors; needs analyst
   lane):** `NATIVE_PLAYER_MOVEMENT.md` leaves the ground walking step unread, and `PHYS_NavMeshWalking` is an unread
   Gearbox mode.
5. **Post-spawn `RemoteRole == 2` / `Tick` script stops (verify on Runner R):** if `bring_up_map_for_play` or
   `spawn_play_actor` leaves any spawned actor with `RemoteRole == 2` or invokes an unbound native during `Tick` /
   `process_state`, Runner R's installed check will surface the exact first stop.

### Verification

- Automated checks run on this branch (synthetic fixtures only; no heavy installed run):
  - `cargo build --workspace -j 8` (with `CARGO_PROFILE_DEV_DEBUG=0`): exited 0, 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast -q` (with `CARGO_PROFILE_DEV_DEBUG=0`): 5,287 passed / 0 failed / 59
    ignored, 0 warnings (baseline 5,280 passed / 0 failed / 59 ignored; +7 new synthetic tests in
    `ow-host::world::tests` covering `MoveTrackInst`/`EventTrackInst`, inactive vs activated Matinee playback and
    reverse/pause/stop/last-frame, level-load Matinee playback via `WorldLink`, unread Matinee feature write-free
    `NotYet` guards, `PHYS_Rotating` strict `NotYet`, Off map bring-up and player exposure in `LoadSummary` /
    `WorldFrame`, and `ParityMode::Reference` invariance; 0 `unused_mut` warnings in `ow-defs`).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: only fails on the literal `NNN` placeholder
    filename requested by the hub (which assigns the final sequence number on land); heading date, slug length,
    `AI-assisted` opener, and baseline integrity all conform.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: verified clean before push.
- Real-game parity and installed host runs: not run (`UNVERIFIED` in the running game; heavy installed runs belong to
  Runner R).
