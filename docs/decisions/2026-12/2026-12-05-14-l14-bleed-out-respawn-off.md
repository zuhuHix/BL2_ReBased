## 2026-12-05: Link 14 bleed-out and respawn natives in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-L14-BLEED-OUT-RESPAWN, branched from `origin/main` (`ef0b55b3e3`).
Clean room: implemented solely from the published analyst specification
`docs/verification/NATIVE_L14_BLEED_OUT_RESPAWN.md` and decision `2026-12-05-11` (PR #884, Hub rulings L14-R1,
L14-R2, and L14-R3 Option A); this lane did not read `Borderlands2.exe`, `local/analysis/`, Ghidra, or REA. No
real-game session was run. **Every rule is UNVERIFIED in the running game.** `ParityMode::Reference` is unchanged.

**Merge dependency:** depends on docs PR #884 (`docs/decisions/2026-12/2026-12-05-11-native-l14-bleed-out-respawn.md`
and `docs/verification/NATIVE_L14_BLEED_OUT_RESPAWN.md`), docs PR #831
(`docs/verification/NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` @ `c39bc37e3` §3.1–§3.2), and docs PR #913
(`docs/decisions/2026-12/2026-12-05-40-native-ai-clear-state.md` and `docs/verification/NATIVE_AI_CLEAR_STATE.md` §2)
landing first so every cross-reference resolves on `main`.

- **Problem:** Link 14 (`bleed_out_respawn`, `bleed:50`) still stopped on unread/partial/placeholder natives across the
  bleed-out death camera, ragdoll init/term, resurrection teleport, and respawn dialog path: `Actor.Trace` refused
  `WillowPlayerPawn` at `T3`; `Actor.SetLocation` refused under `HeadlessNoGeometryTeleport` even with no collision
  geometry held; `Pawn.SetAnchor` and `WillowGlobals.GetVehicleLifetimeManager` held placeholder refusals in
  `go_down.rs`; `PrimitiveComponent.SetRBCollidesWithChannel` held a presentation no-op in `death.rs`;
  `WillowPlayerController.GetInjuredDefinition` used the C++ mission-bridge hook in `down.rs`; and the remaining 14
  Link 14 natives were unbound in `ParityMode::Off`.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **`crates/ow-world/src/world/actor_trace.rs` (+ `actor_trace_tests.rs`) & `crates/ow-cli/src/cmd/slice_gate.rs`:**
    extended `T3` to accept `WillowGame.WillowPlayerPawn` (`PLAYER_SOURCE_CLASS`, and script-only children) alongside
    `WillowGame.WillowAIPawn`, preserving `T1` (`NotRead` on unloaded receiver), `T2`, `T4`, and `NATIVE_DESCENDANTS`
    refusals. Added approved Hub ruling **L14-R5** (`UNVERIFIED`, `ParityMode::Off` only): opt-in VM service
    `NoLevelWorldGeometryTraceMiss` (`enable_no_level_world_geometry_trace_miss`, installed only in `run_combat`'s
    mapless `NoLevel` branch in `slice_gate.rs`, leaving `--map` and `ParityMode::Reference` untouched). After all
    preflight checks (T1–T4, query finiteness, `check_out`) and a `Sweep::Clear` level sweep, when
    `bTraceActors == false`, `model.holds_no_geometry() == true`, and `NoLevelWorldGeometryTraceMiss` is enabled,
    `Actor.Trace` skips the actor bounds walk, zeroes `HitLocation`/`HitNormal`, logs
    `NO_LEVEL_WORLD_GEOM_TRACE_MISS_LINE`, and returns `None`; `bTraceActors == true`, any geometry-bearing
    `SpawnCollision`, or leaving the service disabled preserves `NO_BOUNDS`.
  - **`crates/ow-combat/src/bleed_natives.rs` (+ `bleed_natives_tests.rs`):** implemented approved Hub rulings
    `2026-12-04-09` and **L14-R3 Option A** (`2026-12-05-11`, extending `2026-12-04-05`) and aligned `Actor.SetLocation`
    with finalized `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` (PR #831 @ `c39bc37e3` §3.1–§3.2; `UNVERIFIED`):
    - Full `#831` §3.2 preflight (`bStatic`, `bMovable`, `bCollideWorld`, `bCollideWhenPlacing`, `bCollideComplex`,
      `bCollideActors`, `bNoEncroachCheck`, `bCollideAsEncroacher`, `bJustTeleported`, `Physics`, `Location`, `Base`,
      `Attached`, `Touching`), plus shared `is_encroacher` helper (`bCollideActors && (PHYS_RigidBody ||
      PHYS_Interpolating || bCollideAsEncroacher)`).
    - Strict geometry-held partition: `collision_model == None` and `Some(NoLevel)` (`holds_no_geometry() == true`)
      share the exact same write-free `NotRead` outcome when `HeadlessNoGeometryTeleport` is off (`FindTouchingActors`
      overlap query and `SetZone` when `bCollideActors`; `SetZone` when `!bCollideActors`), and both commit + log when
      enabled (provided `Base == None` and `Touching` is empty, moving `Attached` children recursively BEFORE writing
      the parent's `Location` and recomputing eligible `RelativeLocation` between component refresh and touch refresh,
      so children based on the parent observe the parent's pre-move `Location`).
    - When level geometry IS held (`holds_no_geometry() == false`), headless teleport never applies: `world_placement`
      runs shared `ow_world::placement::spot_search` (returning `false` with zero writes on blocked spots),
      `bCollideActors && !bNoEncroachCheck` runs `ow_world::placement::encroachment::check`, and world-only passing
      `FindSpot` (including at an adjusted destination `L`), touch-only (`bCollideActors && bNoEncroachCheck` without
      world placement), colliding, and non-colliding moves all refuse write-free before `FindTouchingActors` /
      `SetZone`.
    Also implemented approved Hub ruling **L14-R6** (extending `2026-12-04-05` `HeadlessPresentation`, Off only,
    `UNVERIFIED`): in `WillowPawn.RefreshPawnGearLikenessComponents`, active `InvManager` / `Mesh` / holstered slots
    continue refusing write-free (`NotRead`) by default, and when `HeadlessPresentation` is enabled they commit
    `HolsteredWeaponSlotUsed := 0` and `CurrentNumOfHolsteredWeaponSlots := 0`, skip 3D holstered gear likeness mesh
    refresh, and log `REFRESH_GEAR_LIKENESS_HEADLESS_LINE`. Extracted `preflight_set_hidden` / `commit_set_hidden`
    helpers for shared write-free preflight.
  - **New module `crates/ow-combat/src/l14_respawn_tail.rs` (`pub mod l14_respawn_tail;` in `lib.rs`, wired into
    `crates/ow-combat/src/go_down.rs`):** binds all 20 Link 14 tail natives in `ParityMode::Off` with write-free,
    load-free preflight and zero `audit_native_shadows()` conflicts:
    1. **Group A (pure gameplay and state bookkeeping):** `Skill.GetSkillState`, `Skill.IsSkillForInstigator`,
       `Object.NotEqual_InterfaceInterface`, `WillowPlayerController.GetInjuredDefinition` (reflected `PlayerClass`,
       `Vehicle.Driver` unwrap, `UseInjuredDefinitionOverride` (`UNVERIFIED (fitted)`),
       `CharacterInjuredDefinitionOverride` / `InjuredDefOverridePath` -> `NotRead` on non-empty path),
       `WillowHUD.GetHUDMovie`, `WillowHUD.StartFade`, `Pawn.SetAnchor` (including `DrivenVehicle.Controller`
       `bIsHumanPlayer` guard and `OldAnchor` cleanup), `WillowGlobals.GetVehicleLifetimeManager` (lazy spawn on
       non-`NM_Client` setting `Initialized = true` and `bNetDirty = true`),
       `VehicleLifetimeManager.NotifySetCinematicMode` (all-or-nothing preflight via shared `SetHidden` contract),
       `WorldInfo.GetStreamingPersistentMapName`, and `WillowPawn.IsSplitScreen` (`NATIVE_AI_CLEAR_STATE.md` §2, PR
       #913 / decision `2026-12-05-40`: ignores `this`, zero writes/loads, returns `local_player_count(vm)? > 1`,
       matching `Engine.Engine.IsSplitScreen`).
    2. **Group B (skeleton and rigid-body channel flags):** `SkeletalMeshComponent.GetBoneLocation` (exact `(0, 0, 0)`
       on `BoneName == None` or `SkeletalMesh == None`; `LayerAbsent` on empty `SpaceBases` by default, or `(0, 0, 0)`
       with `GET_BONE_LOCATION_HEADLESS_LINE` under approved Hub ruling **L14-R1**) and
       `PrimitiveComponent.SetRBCollidesWithChannel` (updates the single channel bool field in `RBCollideWithChannels`,
       refusing `LayerAbsent` if a live physics body is present).
    3. **Group C (material and presentation/audio/coordinated effects):** `MaterialInterface.GetMaterial` (`Material`
       returns self; `MaterialInstance` walks `Parent` iteratively with cycle detection and `Engine.DefaultMaterial`
       fallback without mutating `ReentrantFlag`), `ParticleSystemComponent.DeactivateSystem`, `Emitter.SetTemplate`,
       `EmitterPool.SpawnEmitter`, `WorldSoundManager.StaticPlayWorldAkEvent`, and
       `WillowEffectCoordinator.PushEffect` / `PopEffect` (exact no-op paths always allowed; active paths refuse
       `NotPorted` before writing when `HeadlessPresentation` is off and run logged headless stand-ins under approved
       Hub ruling **L14-R2**).
  - **Single-owner / zero-shadow retirements (`ParityMode::Off` only; `Reference` preserved):**
    - `crates/ow-combat/src/death.rs`: skips `Engine.PrimitiveComponent.SetRBCollidesWithChannel` in
      `bind_presentation_no_ops` when `ParityMode::Off`.
    - `crates/ow-combat/src/down.rs`: gates `WillowGame.WillowPlayerController.GetInjuredDefinition` mission-bridge hook
      binding to `ParityMode::Reference`.
    - `crates/ow-combat/src/go_down.rs` (+ `go_down/tests.rs`): removes the `Pawn.SetAnchor` `NotPorted` placeholder
      and partial `WillowGlobals.GetVehicleLifetimeManager` binding, calling `crate::l14_respawn_tail::register(vm)`.
    - `crates/ow-cli/src/cmd/combat.rs` and `crates/ow-cli/src/cmd/slice_gate.rs` (+ `crates/ow-inventory/src/link6.rs`
      + `link6_tests.rs`, `crates/ow-inventory/src/equip/natives.rs` + `natives/tests.rs`,
      `crates/ow-behavior/src/kernel/run.rs` + `run_tests.rs`): wired existing `ow_inventory::link6::PLAY_AK_EVENT`
      (`register_play_ak_event`, Off only, idempotent with `link6::register`, 0 shadows), existing
      `ow_inventory::equip::natives::REMOVE_MODIFIER` (`register_remove_modifier`, Off only, idempotent with
      `equip::natives::register`, 0 shadows), and `Engine.BehaviorBase.GetBehaviorContext`
      (`ow_behavior::kernel::register_get_behavior_context`, `NATIVE_BEHAVIOR_CONTEXT.md`, Off only, idempotent, 0
      shadows) into `combat::world` and enabled existing `ow_inventory::link6::enable_audio_stand_in` (`AudioStandIn`,
      Hub ruling on `NATIVE_ACTOR_SETBASE.md` §4.2, `UNVERIFIED`) in `slice_gate::run_combat`.
- **Tests (synthetic fixtures):**
  - `crates/ow-combat/src/l14_respawn_tail_tests.rs` (13 tests): covers `NATIVE_L14_BLEED_OUT_RESPAWN.md` §6 test
    groups 1–7 and 9–12, `NATIVE_AI_CLEAR_STATE.md` §2 (`WillowPawn.IsSplitScreen`: `false` for 0/1 local player,
    `true` for 2 local players, zero writes/loads), L14-R1/L14-R2 enabled vs disabled, write-free/load-free refusals,
    `ParityMode::Reference` unbound, and `vm.audit_native_shadows()` == 0 across `ow_combat::hit::Pack`.
  - `crates/ow-world/src/world/actor_trace_tests.rs`: updated `T3` coverage verifying `WillowPlayerPawn` passes `T3`
    (clean miss on empty collision, `T1` `NotRead` when unloaded) and added L14-R5 coverage (default `NoLevel`
    `bTraceActors=false` still refuses `NO_BOUNDS`; enabled `NoLevel` + `bTraceActors=false` zeroes outs, logs
    `NO_LEVEL_WORLD_GEOM_TRACE_MISS_LINE`, returns `None`; `bTraceActors=true` and `holds_no_geometry() == false`
    still refuse `NO_BOUNDS`; `ParityMode::Reference` refuses registration).
  - `crates/ow-combat/src/bleed_natives_tests.rs`: updated §7 item 10 and added
    `set_location_matches_831_no_geometry_held_geometry_and_encroacher_rules` covering finalized `#831` (`c39bc37e3`)
    §6 (`None` vs `Some(NoLevel)` shared `NotRead` when headless teleport is off and shared commit when on, non-empty
    `Touching` refusal, blocked `FindSpot` -> `false` write-free, world-only actor passing `FindSpot` at adjusted
    destination `L` refusing write-free before `SetZone`, touch-only actor skipping `FindSpot`/`CheckEncroachment` and
    refusing write-free, `is_encroacher` predicate, recursive `Attached` move with `RelativeLocation` recomputed
    between component refresh and touch refresh observing parent's pre-move `Location`, static/immovable child subtree
    skip, and write-free error atomicity), plus L14-R6 coverage
    for `RefreshPawnGearLikenessComponents` (active `InvManager`/`Mesh` refuses write-free without
    `HeadlessPresentation`; zeroes counters and logs `REFRESH_GEAR_LIKENESS_HEADLESS_LINE` with it).
  - `crates/ow-inventory/src/link6_tests.rs` & `crates/ow-inventory/src/equip/natives/tests.rs`: added
    `register_play_ak_event_is_off_only_and_idempotent_with_zero_shadows` and
    `register_remove_modifier_is_off_only_and_idempotent_with_zero_shadows` verifying standalone Off registration,
    idempotent composition with zero shadows, and `ParityMode::Reference` unchanged.
  - `crates/ow-behavior/src/kernel/run_tests.rs`: added `get_behavior_context_resolves_selectors_is_idempotent_and_off_only`
    verifying selectors 0/1/2/3/4, Off idempotency with zero shadows, and `ParityMode::Reference` unbound.
- **Verified:** automated `cargo build --workspace` (0 warnings), `cargo test --workspace`, `tests/crate_edges_test.py`,
  `tools/decisions_index.py --check --baseline origin/main`, and `tools/leak_gate.py --range origin/main..HEAD` (0
  errors, 0 warnings); exact counts reported in the lane hand-back.
- **Not verified:** every rule stays UNVERIFIED in the running game; `UseInjuredDefinitionOverride` and
  `ParticleSystemComponent` / `SkeletalMeshComponent` native-shift fields keep `UNVERIFIED (fitted)` from the spec;
  synchronous `InjuredDefOverridePath` loading, skeletal pose evaluation / `SpaceBases` bone transform lookup, live
  PhysX rigid-body filter sync, and non-headless particle/audio/coordinated-effect rendering remain `NotRead` /
  `LayerAbsent` / `NotPorted`.
- **Pre-Sol alignment with finalized PR `#884` (`83de18143`, 2026-12-05):**
  - `GetVehicleLifetimeManager`: resolves `WorldInfo` and checks `NetMode` first (absent world or `NM_Client` returns
    `None` with zero writes without requiring `Actors`), verifies `WillowGame.VehicleLifetimeManager` is an `Engine.Actor`
    subclass on the creation path only, handles `Ok(None)` spawn results cleanly, and tracks `class_code_loads` in
    `after_counted_writes`.
  - `NotifySetCinematicMode`: wraps the commit loop with `after_counted_writes` on top of whole-list write-free
    `preflight_set_hidden` (requiring `HeadlessPresentation` only on vehicles with non-empty `Components`, writing
    `bHidden` + `bNetDirty`).
  - `SetAnchor`: validates `NewAnchor` class load-free without requiring residency on the human-controlled pawn path
    (only requires `NewAnchor` residency when writing `NewAnchor.AnchoredPawn` for non-human pawns).
  - `GetBoneLocation`: drops unconditional `SkeletalMesh` residency, checks `ParentAnimComponent` residency and
    `SpaceBases`, and returns typed `LayerAbsent` on any populated pose (own or parent) while retaining L14-R1
    `(0, 0, 0)` + log on empty `SpaceBases`.
  - `PushEffect`/`PopEffect`: runs load-free target-proxy check before `TheDefinition == None` (proxy + `None` def ->
    write-free `NotRead`), drops residency check on reference-only `Target`, applies the single consistent clamp rule
    (clamping non-finite, negative `EffectDuration`, and `StartingPercent >= 1.0` to `0.0`), and implements tracked-slot
    `PopEffect` (sets `bPendingDelete = true` + logs + returns `true` on matching active slot; returns `false`
    write-free with zero logs on miss; refuses write-free with `NotRead` when slot metadata is untracked).
  - `Emitter.SetTemplate`: preflights and commits conditional `TickGroup = TG_PostUpdateWork` when
    `bPostUpdateTickGroup` is true while keeping the `None`-component `bDestroyOnSystemFinish` write unconditional.
  - `SetRBCollidesWithChannel`: preflights `check_write` before the live rigid-body check and uses exact layer string
    `"a physics layer (rigid bodies)"`.
  - `SetLocation`: retains Lane E's `#831` alignment and adds non-colliding zero-stand-in-log coverage under
    `HeadlessNoGeometryTeleport`.
