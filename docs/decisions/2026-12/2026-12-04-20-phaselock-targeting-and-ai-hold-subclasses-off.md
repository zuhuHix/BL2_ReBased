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
  - **`Pawn.IsAliveAndWell` and `ITargetable` Phaselock targeting queries (`phaselock_target.rs`, wired from
    `go_down.rs`):**
    - `is_alive_and_well`: `!bDeleteMe && !bIsInjured && !bIsDead`, ignoring `HealthPool`, across `Pawn`,
      `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn` (binds the four subclass keys in `go_down.rs`
      so `ow-skills`'s `Engine.Pawn.IsAliveAndWell` has zero shadow in `pack_wiring_tests`, with a standalone helper
      for combat-only VMs).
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
