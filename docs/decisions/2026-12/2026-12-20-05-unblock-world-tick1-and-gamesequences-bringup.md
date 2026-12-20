## 2026-12-20: Phase 2A — Unblock `ow-world` Tick 1–60 in Live `Off` & Retain `PersistentLevel.GameSequences[]`

AI-assisted (Antigravity / Gemini 4 Neon; reviewed by Gemini Helium).

## Context

In live `ow-host --play` (`ParityMode::Off`), `ow-world` previously halted on Tick 1 on `Glacial_P` because:

1. `read_op_variables` (`crates/ow-host/src/world.rs`) only decoded plain `Engine.SeqVar_Object`, marking `Engine.SeqVar_ObjectList`, `Engine.SeqVar_ObjectVolume`, `Engine.SeqVar_Named`, `Engine.SeqVar_Player`, and `Engine.SeqVar_External` as unreadable (`unreadable += 1`), which poisoned `MatineeBindings::complete()` for every unbound `PHYS_Interpolating` actor (such as `WillowSpectatorPoint`).
2. `decode_level_list_refs` (`crates/ow-world/src/world/nav_join.rs`) skipped `PersistentLevel.GameSequences[]` during map load, leaving `Engine.WorldInfo.GetGameSequence()` returning `None` and giving Phase 2B's Kismet runtime no root `Main_Sequence` handles or bring-up hook.
3. Live maps surfaced additional Tick 1 and player-spawn blockers in `ParityMode::Off`: `PHYS_RigidBody` on placed `Engine.KActor`s (`Glacial_P`), `Engine.Actor.SetRotation` on actors with `Attached` children when spawning Maya on a rotated `PlayerStart` (`SouthernShelf_P`), and `Engine.Sequence.FindSeqObjectsByClass` / `SeqAct_Interp.AddPlayerToDirectorTracks` / `SequenceEvent.CheckActivate` invoked by live `PostLogin` / `RestartPlayer` UnrealScript once `GetGameSequence()` returned `Main_Sequence`.

## Decision

1. **Retain `PersistentLevel.GameSequences[]` & Wire `WorldInfo.GetGameSequence()` (`crates/ow-world`)**:
   - Extract strict, bounds-checked `decode_level_game_sequences` in `nav_join.rs` (sharing the `ULevel::Serialize` tail prefix with `decode_level_list_refs`; rejecting truncated tails, negative counts, overflow, import references, and out-of-bounds exports).
   - Resolve `GameSequences[]` during `mapload::load_map`, verifying each resolved export derives from `Engine.Sequence` before storing it on `World` (`World::game_sequences(&self) -> &[ObjRef]`, `World::primary_game_sequence(&self) -> Option<ObjRef>`), `MapReport::game_sequences`, and the `GameSequences` VM service. Any tail decode, resolution, or class-mismatch error is logged explicitly to `vm.log`.
   - Wire `Engine.WorldInfo.GetGameSequence()` to return `GameSequences::primary()`.
   - Add an Off-only `LevelSequenceBringup` / `SequenceBringupEvent` hook point invoked from both `bring_up_for_play` (`BeginPlay`) and `WorldInfo.NotifyMatchStarted` (`MatchStarted`), plus keep-existing Off-only bindings for `Sequence.FindSeqObjectsByClass(class,bool,array)`, `SeqAct_Interp.AddPlayerToDirectorTracks(object)`, and `SequenceEvent.CheckActivate(object,object,bool,array,bool)` with strict argument type validation.
2. **Decode `SeqVar_*` in `ParityMode::Off` & Preserve Strict `ParityMode::Reference` (`crates/ow-host`)**:
   - In `ParityMode::Off`, decode `Engine.SeqVar_ObjectList` (`ObjList` + `ObjValue`), `Engine.SeqVar_ObjectVolume` (`ObjList` + `ObjValue`), `Engine.SeqVar_Named` (sequence-scoped `FindVarName`), `Engine.SeqVar_Player`, and `Engine.SeqVar_External` across both `read_op_variables` and `matinee.rs`. Keep `ParityMode::Reference` strictly conservative so `MatineeBindings::complete()` remains `false` on subclasses and unresolved variables.
   - Add `WorldTickDiagnostics` (with `MAX_DIAG_KEYS = 256` per map rolling excess keys into `"<overflow>"`) exposed via `LoadSummary::diagnostics`, `WorldFrame::diagnostics`, and `WorldLink::diagnostics()`.
   - Add opt-in `MatineeRuntime::with_live_play_diagnostics(true)` for live `ParityMode::Off`: prevents unrelated scan/graph incompleteness from poisoning unbound `PHYS_Interpolating` actors and degrades unsupported track classes, `bIsSkipped`, `bInterpForPathBuilding`, `SubTracks`, `LookupTrack`, `IMR_LookAtGroup`, and root-motion animation tracks with structured diagnostic counts while keeping `ParityMode::Reference` and strict default tests invariant.
3. **Unblock Remaining Live `ParityMode::Off` Tick 1–60 & Spawn Paths**:
   - Add opt-in Off-only `LivePlayTickPolicy` in `ow-world` (refused in `ParityMode::Reference`) that treats `RemoteRole == 2` as authoritative only when `WorldInfo` is resident, live, and confirmed `NetMode == 0` (`NM_Standalone`, failing closed on missing/unloaded/tainted/wrong-type/non-zero `NetMode`), logging capped per-class diagnostics.
   - Defer unported physics `NotYet`s in live-play `ParityMode::Off` (`run_physics_step_with_matinee` when `runtime.is_live_play_diagnostics()`) into `WorldTickDiagnostics::deferred_physics` (leaving `ParityMode::Reference` and strict default tests unchanged).
   - Register `HostLiveSetRotationPack` ahead of keep-existing `ow_combat::hit::Pack` inside `build_installed_with_packages` (`ParityMode::Off` only): validates residency, non-skipped defaults, and `PropKind::Float`/`Int` struct fields, and propagates rotation and location across multi-depth, cycle-safe resident non-skeletal `Attached` hierarchies (skipping `bDeleteMe`/destroyed actors and honoring `bIgnoreBaseRotation`).

## Verified vs `UNVERIFIED`

- **Verified by automated tests & real-install host proof (`--release`):**
  - Synthetic unit tests in `ow-world` (`nav_join_tests`, `player_login_tests`) and `ow-host` (`world::*`, `world_tick_real_maps_e2e`) covering `GameSequences[]` decode/truncation/overflow/import/OOB rejection, `WorldInfo.GetGameSequence()`, `Sequence.FindSeqObjectsByClass`, `LevelSequenceBringup`, `SeqVar_*` Off vs `Reference` parity, `LivePlayTickPolicy` fail-closed `NetMode`, `HostLiveSetRotationPack` multi-depth cycle safety & `Reference` refusal, and `MAX_DIAG_KEYS` capping.
  - Real-install `--release` 60-tick E2E proof (`world_tick_real_maps_e2e`) on `Glacial_P` (`8` sequences, `60/60` ticks, `5` Matinee activations, `240` deferred `PHYS_RigidBody` on `Engine.KActor`), `SouthernShelf_P` (`11` sequences, `60/60` ticks, `7` Matinee activations, `0` deferrals), and `Sanctuary_P` (`10` sequences, `60/60` ticks, `18` Matinee activations, `0` deferrals), all with `0` unreadable vars, `0` unresolved classes, `0` skipped Matinee tracks, and `0` deferred actor ticks.
- **`UNVERIFIED` in the running game (`Borderlands2.exe`):**
  - `decode_level_game_sequences` level tail layout, `WorldInfo.GetGameSequence()` / `NotifyMatchStarted` / `Sequence.FindSeqObjectsByClass` / `SeqAct_Interp.AddPlayerToDirectorTracks` / `SequenceEvent.CheckActivate` Phase 2A semantics, `SeqVar_Player` / `SeqVar_External` / `SeqVar_ObjectVolume` resolution, `LivePlayTickPolicy` standalone `RemoteRole == 2` handling, `HostLiveSetRotationPack` attached-child propagation, and live-play physics/Matinee diagnostic deferrals remain `UNVERIFIED` until observed in the running game.
