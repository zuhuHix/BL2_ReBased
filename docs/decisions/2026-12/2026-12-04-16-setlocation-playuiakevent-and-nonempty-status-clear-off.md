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
  `crates/ow-combat/src/reset_ai.rs`, shared `PlayUIAkEvent` presentation gating in
  `crates/ow-combat/src/l13_injured_tail.rs`, read-only `preflight_notify_skill_event` in
  `crates/ow-combat/src/skill_event.rs`, and read-only `preflight_run_behaviors_counted` in
  `crates/ow-behavior/src/kernel/run.rs`, registered in `ParityMode::Off`, keep-existing):
  - **`Actor.SetLocation`** (#831 §3, aligned with finalized `a103e7e8c` + hub ruling `2026-12-04-09`, preserving
    `origin/main`'s recursive `Attached` child-move handling from `#996` / decision `2026-12-05-122` byte-identical):
    - Validates `Touching` (object array), `bCollideComplex` (scalar bool), `bCollideAsEncroacher` (scalar bool), and
      `Physics` (scalar byte) alongside existing actor flags; returns `false` with zero writes for static/immovable
      actors after play began; refuses non-None `Base` or non-empty `Touching` with typed `NotRead` before any write,
      while recursively moving `Attached` children on `origin/main`'s existing subtree path.
    - When no level geometry is held (`collision_model` is `None` or `Some(NoLevel)` where `holds_no_geometry() ==
      true`): under explicit Off `HeadlessNoGeometryTeleport` (and with root `Base == None` and `Touching` empty on
      every moving actor, recursively moving `Attached` children), dry-runs and commits `bJustTeleported := true` and
      `Location := NewLocation`, logs [`SET_LOCATION_HEADLESS_LINE`], and returns `true`; when
      `HeadlessNoGeometryTeleport` is off, both `None` and `Some(NoLevel)` share the exact same write-free typed
      `NotRead` outcome (`FindTouchingActors overlap query and SetZone` when `bCollideActors` is true; `SetZone
      (physics zone update)` when `bCollideActors` is false).
    - When collision geometry IS held (`collision_model` present with `!holds_no_geometry()`):
      `HeadlessNoGeometryTeleport` never applies; runs shared `ow_world::placement::spot_search` when `bCollideWorld` or
      off-client `bCollideWhenPlacing` (returning `false` with zero writes on a blocked spot so `ResurrectAtLocation`
      can fall through to `NoFailSetPawnLocation`), and refuses before any write with typed `NotRead`
      (`FindTouchingActors overlap query and SetZone` when `bCollideActors` is true; `SetZone (physics zone update)`
      when `bCollideActors` is false).
  - **`WillowPlayerController.PlayUIAkEvent` and `WillowPlayerPawn.PlayUIAkEvent`** (#831 §5 + hub ruling `2026-12-04-09`;
    `WillowPlayerController.PlayUIAkEvent` stays owned by `l13_injured_tail::ControllerHelperRoutes` on `origin/main` for
    zero native shadows and delegates its presentation check to the same `bleed_natives` helper):
    - `Event == None` (or on pawn: `Controller == None` or resident non-`WillowPlayerController`) is an exact no-op
      with zero writes and no harness log.
    - Non-None `Event` on a resident `WillowPlayerController` (directly or via pawn's `Controller`, never loading the
      `AkEvent` asset) returns a logged no-op ([`PLAY_UI_AK_EVENT_HEADLESS_LINE`]) when `HeadlessPresentation` is
      enabled, else refuses with typed `NotPorted` before any write.
  - **`StatusEffectsComponent.ClearAllStatusEffects` non-empty path** (#835 §2 + hub ruling `2026-12-04-13`):
    - Non-empty `ActiveEmitters` (any live emitter actor inside cooked `HitRegionEmitters.Emitters` `SocketEmitter`
      structs or simplified object arrays) remains typed `NotRead` before any write.
    - Non-empty `ActiveEffectSounds` skips Wwise audio stop/fade, logs [`CLEAR_STATUS_SOUNDS_HEADLESS_LINE`], and clears
      `ActiveEffectSounds` first at commit (matching `#835` §2.3 step 1) when `HeadlessPresentation` is enabled, else
      refuses with typed `NotRead` before any write (§2.3 step 5).
    - Non-empty `ActiveStatusEffects` preflights every cooked `StatusEffectDefinition` (`StatusEffectType`,
      `OnDurationEnd` behavior residency, behavior kernel presence, and `ApplyBehavior` eligibility via
      `preflight_run_behaviors_counted`), `SkillEffectManager.NotifySkillEvent` (`Vm::check_call` AND production
      `preflight_notify_skill_event` eligibility for active skills and deferred queue), and `WillowAIPawn` den stats
      (`ClearDenStats` via shared unaudited `reset_ai::preflight_remove_den_stats_for_ai_pawn`, preserving `StepLimit`
      / `ServiceBorrowed` with zero `native_shadows()`, plus batch-wide cumulative underflow preflight across pawns
      sharing a den in `ResetAI`), then commits `ActiveEffectSounds` teardown, `OnDurationEnd` via
      `run_behaviors_counted`, deduplicated `NotifySkillEvent(41, None, WPC, ...)` per unique `StatusEffectType`,
      live post-callback `ClearDenStats` derived from current `ActiveStatusEffects` and `Owner`, 7 zeroed
      `OngoingEffects`, live-checked clearing of `ActiveStatusEffects` / `ActiveEmitters` / `ActiveEffectSounds`
      (including entries added by callbacks), and `bStatusEffectsCleared := true`.
    - Preflights `LastPrimaryStatusEffect` writability unconditionally and preflights any initial non-None
      `LastPrimaryStatusEffect` / `OwnerTarget.ReactToPrimaryStatusEffect(None)` up front; at commit step 5 re-reads
      live `LastPrimaryStatusEffect` and resolves the live `OwnerTarget` after callbacks run (clearing to `None` and
      dispatching `ReactToPrimaryStatusEffect(None)` on the current target, marking any post-callback refusal with
      `after_partial_writes`).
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
