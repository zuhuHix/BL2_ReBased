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
    and standalone `PlayerController`, delegating networked player controllers to `IsLocalPlayerController`; also
    allow-listed `Engine.PlayerController.IsLocalController` beside `Engine.Controller.IsLocalController` in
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
    absent or empty -> no-op; non-empty -> typed `NotRead`.
  - **`WillowPawn.RefreshPawnGearLikenessComponents`** (§5.14): zeroes `HolsteredWeaponSlotUsed` and
    `CurrentNumOfHolsteredWeaponSlots` when `InvManager`, `Mesh`, `HolsteredWeaponSlots`, and
    `HolsteredWeaponDisplaySlots` are empty; otherwise typed `NotRead`.
  - **`Actor.SetHidden`** (§5.15): unchanged -> no-op; empty `Components` -> commits `bHidden` and `bNetDirty`;
    non-empty `Components` -> typed `NotPorted` before any write when [`HeadlessPresentation`] is off, or commits both
    `bHidden` and `bNetDirty` and logs a harness input when enabled in `Off`.
  - **Headless harness wiring (`crates/ow-cli/src/cmd/slice_gate.rs`):** enables `HeadlessPresentation` and
    `HeadlessNoGeometryTeleport` on the Off combat world setup (default off in unit tests; Reference untouched).
- **Tests (synthetic fixtures):** `crates/ow-combat/src/bleed_natives_tests.rs` covers §7 ("Link 13-14 natives" items
  1 and 3-13) on invented classes; updated superseded placeholder assertions in `crates/ow-combat/src/go_down/tests.rs`.
- **Verified:** automated workspace build and tests, `tests/crate_edges_test.py`, `tools/leak_gate.py`, and
  `tools/decisions_index.py` (counts in the lane hand-back).
- **Not verified:** everything in the running game.
- **Sensitive files:** none.
