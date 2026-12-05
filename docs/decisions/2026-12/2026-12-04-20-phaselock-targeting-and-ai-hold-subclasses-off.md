## 2026-12-04: Phaselock targeting queries and WillowAIComponent subclass holds in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-PHASELOCK-TARGETING-AND-HOLDS, branched from `origin/main`
(`8bda5b94f`). Clean room: implemented from `docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` (#839,
sections 3, 4, 5.2, 5.3, and 6), `docs/verification/NATIVE_PHASELOCK_TARGETING.md`, `docs/verification/NATIVE_DOWN_TIMERS.md`,
and hub ruling 2 of `2026-12-04-17` alone; this lane did not read the executable, `local/analysis/`, Ghidra or REA
output. No session was run. Every rule is UNVERIFIED in the running game. Off only; `ParityMode::Reference` is
unchanged. `ow-behavior`, `ow-world`, `damage.rs`, `shield_stage.rs`, `run.rs`, and `bleed_natives.rs` are untouched.

- **What was decided**, in `ow-combat`:
  - **`WillowAIComponent` subclass holds (`holds.rs`):**
    - Admitted the three verified cooked-package subclasses (`WillowAIBlackboardComponent`, `WillowAIDenComponent`,
      `WillowAIEncounterComponent`) identically to `WillowAIComponent` across `PhaseLockOnHold`, `HoldPhaseLock`,
      `ReleasePhaseLock`, `HeadLookOnHold`, and the `AIComponent` typed hold natives (`Movement`, `Demigod`, `God`,
      `Dialog`), while keeping unknown subclasses refused as `NotRead`.
    - Bound `WillowAIComponent.HoldPhaseLock`, `ReleasePhaseLock`, and `HeadLookOnHold` in Off with load-free,
      write-free preflight and strict scalar (`array_dim == 1`) array checks.
  - **`Pawn.IsAliveAndWell` (wired from `go_down.rs` and shared with `ow-skills`) and standalone `ITargetable`
    Phaselock targeting helper queries (`phaselock_target.rs`, no production caller yet):**
    - `is_alive_and_well`: `!bDeleteMe && !bIsInjured && !bIsDead`, ignoring `HealthPool`, across `Pawn`,
      `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn` (one single strict, load-free owner
      `ow_combat::phaselock_target::alive_native` bound on `Engine.Pawn.IsAliveAndWell` from `go_down.rs` and shared by
      `ow-skills::action_skill::special_move` so combined, combat-only, and Phaselock-only worlds all run the exact
      same load-free body).
    - `is_auto_aim_target`: checks `bAutoAimTarget` (plus `!bHidden` on `WillowAIPawn`) and refuses `NotRead` when
      `DrivenVehicle` is non-None.
    - `is_targetable(bIgnoreCloak)`: on `WillowAIPawn`, walks `BodyClass` along `AnimationParentBody` while
      `bCloakUseParentData` is set (cycle-guarded, refusing `NotRead` on a cycle) checking `CloakStyle` against
      `CLOAKSTYLE_VisibleHUD` resolved by enum name, then `!bDeleteMe && !bIsDead` (no injured fallback); on
      `GearboxPawn` / `WillowPawn` / `WillowPlayerPawn`, `!bDeleteMe && !bIsDead`, else `bIsInjured` (and
      `InjuredDeadState == INJUREDDEAD_None` on `WillowPawn` / `WillowPlayerPawn`).
    - `auto_aim_center` / `auto_aim_radius`: applies `WillowAIPawn` `bOverrideAutoAimOrigin` (rotated by UE3
      `Actor.Rotation` `GetAxes` matrix + `Actor.Location`) and `bOverrideAutoAimRange` overrides first, else
      `Mesh.Bounds.Origin` / `SphereRadius` when `Mesh` is non-None, else `Actor.Location` / `0.0`.
    - `los_aim_point`: returns `Actor.Location + (0, 0, BaseEyeHeight)` on `Pawn` / `GearboxPawn` and on `WillowPawn`
      when `Mesh` or `BodyClass` is None; refuses `NotRead` (`LOS_SOCKET_LOOKUP`) when both `Mesh` and `BodyClass` are
      non-None.
    - Hub ruling 2 (`2026-12-04-17`): added explicit Off-only `HeadlessTargetBoundsHarness` service with logged
      `set_headless_mesh_bounds` and `set_headless_auto_aim_range_override` helpers (never bypassing
      `LOS_SOCKET_LOOKUP`).
- **Tests:** synthetic unit tests in `phaselock_target_tests.rs` and `holds/tests.rs`.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game.
- **Sensitive files:** none.
- **Review r1 (#842):** updated `HoldPhaseLock` and `ReleasePhaseLock` in `holds.rs` to operate on `array<AIHoldData>`
  (`HoldName`, `Tag`) matching `NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md:64`, using `c.has(0)` / `c.has(1)` to reject
  omitted arguments distinctly from explicit `None`; unified `Engine.Pawn.IsAliveAndWell` onto one strict, load-free
  implementation (`ow_combat::phaselock_target::alive_native`) bound from `go_down.rs` and shared by
  `ow-skills::action_skill::special_move`; shared load-free, resident, scalar (`array_dim == 1`), exact-class
  `typed_hold_query_off` across all five Off typed hold queries (`Movement`, `Demigod`, `God`, `Dialog`, and
  `TargetOnHold` in `ow-ai`); moved non-`None` `DrivenVehicle` -> `NotRead` ahead of hidden / `!bAutoAimTarget` checks
  in `is_auto_aim_target`; guarded `is_targetable` cloak reads behind `!bIgnoreCloak` and `bCloakUseParentData` and
  returned `NotRead` (`CLOAK_MISSING_FIELD`) on missing cloak fields per `#839` section 5.2; restricted
  `HeadlessTargetBoundsHarness` (`set_headless_mesh_bounds` and `set_headless_auto_aim_range_override`) strictly to
  `Mesh == None` (unattached mesh) with strict scalar (`array_dim == 1`) nested field validation; and clarified above
  that the five `ITargetable` queries are standalone helpers. Reference remains unchanged; every rule stays UNVERIFIED
  in the running game.
