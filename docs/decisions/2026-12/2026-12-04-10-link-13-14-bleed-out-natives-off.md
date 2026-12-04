## 2026-12-04: Link 13-14 bleed-out natives (Off)

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-LINK14-BLEED-NATIVES, branched from `origin/main` (`fe092ee45`).
Clean room: implemented strictly from `docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md` (#827, section 5
only, excluding section 5.2 `Skill.NotifySkillEvent` owned by Lane E / #828) and decision `2026-12-04-05` (settled
hub rulings). This lane did not read the executable or `local/analysis/`. No real-game session was run. **Every rule
here is UNVERIFIED in the running game.** `ParityMode::Reference` stays completely unchanged.

- **What was decided**, in `crates/ow-combat/src/bleed_natives.rs` (registered in `ParityMode::Off`, keep-existing,
  called from `go_down::register` ahead of remaining placeholders):
  - **`StatusEffectsComponent.ClearAllStatusEffects`** (§5.1): dispatch-free, write-free, load-free preflight
    validating declarations, empty `ActiveEmitters`/`ActiveEffectSounds`/`ActiveStatusEffects` and `None`
    `LastPrimaryStatusEffect`, dry-running both `OngoingEffects` (7 zeroed `OngoingEffectInfo` structs) and
    `bStatusEffectsCleared := true` via `Heap::check_write_in`, and inspecting `Owner -> Controller -> WorldInfo ->
    Game -> GlobalSkillManager` without calling `GetSkillManager` (refusing lazy creation write-free with typed
    `NotRead`); commits both validated writes on the empty resident path.
  - **`WillowPlayerController.ClearPostProcessOverlayQueue`** (§5.3): edits `PostProcessOverlayList` (struct array)
    with negative clearing all and non-negative keeping only the selected element shifted to index 0 after
    `Heap::check_write_in`.
  - **`WillowPlayerController.PlayCameraAnim` / `StopCameraAnim`** (§5.4): no-op when `CameraAnimPlayer` (by fit) is
    `None`, typed `NotRead` when non-`None`.
  - **`Controller.IsLocalController` / `PlayerController.IsLocalController`** (§5.5): `true` for non-`PlayerController`
    and standalone `PlayerController`, querying read-only `ow_world::world::is_local_player` directly on networked
    player controllers (never loading class code or dispatching `IsLocalPlayerController`); also allow-listed
    `Engine.PlayerController.IsLocalController` beside `Engine.Controller.IsLocalController` in
    `ow_behavior::kernel::run::READ_ONLY_QUERIES`.
  - **`WillowPawn.StopSounds`** (§5.6) and **`WillowPlayerPawn.MarkDLEsForUpdate`** (§5.13): walk `Components`
    checking residency of every non-`None` entry; no-op when no `AkComponent` / `DynamicLightEnvironmentComponent` is
    present; otherwise typed `NotPorted` when [`HeadlessPresentation`] is off, or logged no-op when explicitly enabled
    in `Off` (`death.rs` skips its presentation no-op for `StopSounds` in `Off`, keeping `Reference` unchanged).
  - **`Actor.SetCollision`** (§5.7): no-op when all three optional flags are unchanged; typed `NotRead` before any
    write when `bCollideActors` changes; otherwise dry-runs and commits `bBlockActors`, `bIgnoreEncroachers`,
    `CollisionChanged` (marking any escaping `NotYet` after partial writes), and `bNetDirty := true`.
  - **`Controller.IsUsingVehicleEx`** (§5.8): validates out `Vehicle` via `NativeCall::check_out` before any write;
    `Pawn == None` or non-`Vehicle` `Pawn` with `bCheckDrivenVehicle == false` (without reading `DrivenVehicle`) or
    `DrivenVehicle == None` sets `Vehicle = None` and returns `false`; `Vehicle` pawn or non-`None` `DrivenVehicle`
    returns typed `NotRead` before any out write.
  - **`Pawn.TermRagdoll`** (§5.9): returns `false` with zero writes when `bDeleteMe` is true, `Mesh` is `None`, or
    `Mesh != CollisionComponent`; otherwise typed `NotRead`.
  - **`Actor.SetLocation`, `WillowPlayerController.NoFailSetPawnLocation`, and `Actor.SetRotation`** (§5.10–§5.11):
    `bStatic`/`!bMovable` after play began returns `false`; identical `SetRotation` without `bAlwaysEncroachCheck`
    returns `true` with zero writes; `Actor.SetLocation`'s collision refusal is always preserved (`down.rs` skips its
    C++ `NoFailSetPawnLocation` stand-in in `Off`, keeping `Reference` unchanged); `bCollideActors == true` on
    `NoFailSetPawnLocation` / `SetRotation` commits and logs a harness input ONLY when [`HeadlessNoGeometryTeleport`]
    is enabled and no collision geometry is held (`collision_model` is `None` or `holds_no_geometry()`), and refuses
    with typed `NotRead` whenever geometry is held or the setting is off.
  - **`WillowGameInfo.ResetAI`** (§5.12): checks the [`AiRegistry`] VM service directly (never a live-actor scan);
    explicitly installed and empty -> no-op; absent (unknown membership) or non-empty -> typed `NotRead`.
  - **`WillowPawn.RefreshPawnGearLikenessComponents`** (§5.14): zeroes `HolsteredWeaponSlotUsed` and
    `CurrentNumOfHolsteredWeaponSlots` when `InvManager`, `Mesh`, `HolsteredWeaponSlots`, and
    `HolsteredWeaponDisplaySlots` are empty; otherwise typed `NotRead`.
  - **`Actor.SetHidden`** (§5.15): unchanged -> no-op; empty `Components` -> commits `bHidden` and `bNetDirty`;
    non-empty `Components` -> typed `NotPorted` before any write when [`HeadlessPresentation`] is off, or commits both
    `bHidden` and `bNetDirty` and logs a harness input when enabled in `Off`.
  - **Headless harness wiring (`crates/ow-cli/src/cmd/slice_gate.rs`):** enables `HeadlessPresentation` on the Off
    combat world setup and limits `HeadlessNoGeometryTeleport` to the mapless combat route (`map.is_none()`; default
    off in unit tests; Reference untouched).
- **Tests (synthetic fixtures):** `crates/ow-combat/src/bleed_natives_tests.rs` covers §7 ("Link 13-14 natives" items
  1 and 3-13) on invented classes; updated superseded placeholder assertions in `crates/ow-combat/src/go_down/tests.rs`.
- **Verified:** automated workspace build and tests, `tests/crate_edges_test.py`, `tools/leak_gate.py`, and
  `tools/decisions_index.py` (counts in the lane hand-back).
- **Not verified:** everything in the running game.
- **Sensitive files:** none.
- **Review r1 (#832, 2026-12-04):**
  - Rebased cleanly onto `origin/main` (`ad1c96578`).
  - `is_local_controller`: on networked `PlayerController`, queries `ow_world::world::is_local_player` directly
    (read-only, load-free) instead of `Vm::find_method` / `call_script`, so read-only behavior preflight never loads
    class code or dispatches an unchecked `IsLocalPlayerController` override.
  - `reset_ai`: refuses with typed `NotRead` when no `AiRegistry` service is installed (unknown membership) as well as
    when non-empty; only an explicitly installed empty `AiRegistry` returns `Ok(Value::None)`.
  - `slice_gate.rs`: limited `enable_headless_no_geometry_teleport` to the mapless combat route (`map.is_none()`),
    leaving `--map` worlds without automatic teleport opt-in.
  - `set_collision`: dispatches the exact preflighted `FuncId` returned by `ow_vm::states::find_loaded_event` instead
    of re-looking up via `send_event`, with a test verifying that a failing `CollisionChanged` preserves its typed
    stop and carries `after_partial_writes`.
  - `is_using_vehicle_ex`: requires argument 0 (`bCheckDrivenVehicle`, rejecting omitted or explicit `Value::None`) and
    validates that parameter 1 (`Vehicle`) is declared as a scalar `out` object (`array_dim == 1`,
    `PropKind::Object`) before `check_out`.
  - `far_move` / `set_rotation` / `holstered_slots_all_empty`: reject any non-empty `Attached` array (even all-`None`
    entries) before writes, and require `HolsteredWeaponSlots` / `HolsteredWeaponDisplaySlots` to be declared as
    3-entry fixed arrays (`array_dim == 3`).
  - `bleed_natives_tests.rs`: asserted literal `7` for `OngoingEffects` length and added tests for all review fixes.
- **Review r2 (#832, 2026-12-04):**
  - `bleed_natives_tests.rs`: added `Vm::class_code_loads()` to `counters()` and exercised networked
    `IsLocalController` while the controller's package code is still cold/unloaded before registering the
    `IsLocalPlayerController` spy override, asserting 0 class-code loads and 0 override invocations.
  - Aligned the top summary bullets above with the r1 fixes (`is_local_player`, absent `AiRegistry` -> `NotRead`, and
    mapless-only `HeadlessNoGeometryTeleport` in `slice_gate.rs`).
