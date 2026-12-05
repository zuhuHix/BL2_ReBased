## 2026-12-04: Actor.SetLocation, PlayUIAkEvent, and non-empty ClearAllStatusEffects (Off)

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-SETLOCATION-AND-PLAYUIAKEVENT, rebased onto
`origin/main` (`ef0b55b3e`). Clean room: implemented strictly from
`docs/verification/NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` (#831 §§3, 5; decision `2026-12-04-09`) and
`docs/verification/NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md` (#835 §2; decision `2026-12-04-13`).
**Dependency:** docs PR #831 (`docs/native-shield-penetration-and-setlocation`, decision `2026-12-04-09`) must land so
the referenced `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` record exists on `main`. This lane did not read the
executable or `local/analysis/`. No real-game session was run. **Every rule here is UNVERIFIED in the running game.**
`ParityMode::Reference` stays completely unchanged.

- **What was decided**, in `crates/ow-combat/src/bleed_natives.rs` (with shared `DenRemovalPlan` preflight/commit in
  `crates/ow-combat/src/reset_ai.rs`, registered in `ParityMode::Off`, keep-existing):
  - **`Actor.SetLocation`** (#831 §3, aligned with finalized `a103e7e8c` + hub ruling `2026-12-04-09`):
    - Validates `Touching` (object array), `bCollideComplex` (scalar bool), `bCollideAsEncroacher` (scalar bool), and
      `Physics` (scalar byte) alongside existing actor flags; returns `false` with zero writes for static/immovable
      actors after play began; refuses non-None `Base`, non-empty `Attached`, or non-empty `Touching` with typed
      `NotRead` before any write.
    - When no level geometry is held (`collision_model` is `None` or `Some(NoLevel)` where `holds_no_geometry() ==
      true`): under explicit Off `HeadlessNoGeometryTeleport` (and with `Base == None`, `Attached` empty, `Touching`
      empty), dry-runs and commits `bJustTeleported := true` and `Location := NewLocation`, logs
      [`SET_LOCATION_HEADLESS_LINE`], and returns `true`; when `HeadlessNoGeometryTeleport` is off, both `None` and
      `Some(NoLevel)` share the exact same write-free typed `NotRead` outcome (`FindTouchingActors overlap query and
      SetZone` when `bCollideActors` is true; `SetZone (physics zone update)` when `bCollideActors` is false).
    - When collision geometry IS held (`collision_model` present with `!holds_no_geometry()`):
      `HeadlessNoGeometryTeleport` never applies; runs shared `ow_world::placement::spot_search` when `bCollideWorld` or
      off-client `bCollideWhenPlacing` (returning `false` with zero writes on a blocked spot so `ResurrectAtLocation`
      can fall through to `NoFailSetPawnLocation`), and refuses before any write with typed `NotRead`
      (`FindTouchingActors overlap query and SetZone` when `bCollideActors` is true; `SetZone (physics zone update)`
      when `bCollideActors` is false).
  - **`WillowPlayerPawn.PlayUIAkEvent`** (#831 §5 + hub ruling `2026-12-04-09`; `WillowPlayerController.PlayUIAkEvent`
    is left unbound by `bleed_natives` because `l13_injured_tail::ControllerHelperRoutes` owns it on `origin/main`
    for zero native shadows):
    - `Event == None`, `Controller == None`, or resident non-`WillowPlayerController` is an exact no-op with zero
      writes and no harness log.
    - Non-None `Event` with a resident `WillowPlayerController` (never loading the `AkEvent` asset) returns a logged
      no-op ([`PLAY_UI_AK_EVENT_HEADLESS_LINE`]) when `HeadlessPresentation` is enabled, else refuses with typed
      `NotPorted` before any write.
  - **`StatusEffectsComponent.ClearAllStatusEffects` non-empty path** (#835 §2 + hub ruling `2026-12-04-13`):
    - Non-empty `ActiveEmitters` (any live emitter actor inside cooked `HitRegionEmitters.Emitters` `SocketEmitter`
      structs or simplified object arrays) remains typed `NotRead` before any write.
    - Non-empty `ActiveEffectSounds` skips Wwise audio stop/fade, logs [`CLEAR_STATUS_SOUNDS_HEADLESS_LINE`], and clears
      `ActiveEffectSounds` first at commit (matching `#835` §2.3 step 1) when `HeadlessPresentation` is enabled, else
      refuses with typed `NotPorted` before any write.
    - Non-empty `ActiveStatusEffects` preflights every cooked `StatusEffectDefinition` (`StatusEffectType`,
      `OnDurationEnd` behavior residency), `SkillEffectManager.NotifySkillEvent` (bound/scripted + `Vm::check_call`),
      and `WillowAIPawn` den stats (`ClearDenStats` via shared `reset_ai::preflight_remove_den_stats_for_ai_pawn`), then
      commits `ActiveEffectSounds` teardown, `OnDurationEnd` via `run_behaviors_counted`, deduplicated
      `NotifySkillEvent(41, None, WPC, ...)` per unique `StatusEffectType`, `ClearDenStats` (live-order commit), 7
      zeroed `OngoingEffects`, empty arrays, and `bStatusEffectsCleared := true`.
    - Non-None `LastPrimaryStatusEffect` clears to `None` when `OwnerTarget` is `None`, preflights
      `OwnerTarget.ReactToPrimaryStatusEffect(None)` with `Vm::check_call` and dispatches when bound/scripted (marking
      mid-commit `NotYet` with `after_partial_writes`), or refuses with typed `NotRead`
      (`IStatusEffectTarget.ReactToPrimaryStatusEffect`) before any write when unread/unbound.
- **Tests (synthetic fixtures):** 15 synthetic unit tests in `crates/ow-combat/src/bleed_natives_tests.rs` (including
  production `go_down::register` wiring without shadowing) and updated `crates/ow-combat/src/reset_ai_tests.rs` (16
  tests) covering all three items (no-geometry vs held-geometry/blocked `Actor.SetLocation`, non-empty `Touching`,
  `PlayUIAkEvent` with unloaded `AkEvent`, non-empty `ActiveStatusEffects` / `ActiveEffectSounds` /
  `LastPrimaryStatusEffect` / `OwnerTarget` vs non-empty `ActiveEmitters` `NotRead`, and Reference unchanged).
- **Verified:** `cargo build --workspace -j 8` (0 warnings), `cargo test --workspace -j 8 --no-fail-fast`,
  `python tests/crate_edges_test.py` (19/19 OK), `tools/leak_gate.py --range origin/main..HEAD` (0 errors, 0 warnings),
  and `tools/decisions_index.py --check --baseline origin/main` (OK).
- **Not verified:** everything in the running game.
- **Sensitive files:** none.
