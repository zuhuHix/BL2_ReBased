## 2026-12-05: Clean-room analysis of remaining NotRead stops in ow-combat stance and death/toss

AI-assisted (Antigravity). Lane `ANALYST-STANCE-AND-DEATH-TOSS-GAPS`.

### Context

Two combat modules on `origin/main` (`221bff25f`) still carried `NotRead` stops:
- `crates/ow-combat/src/stance.rs` (6 `NotRead` paths across 4 call sites: `NOT_LOADED` for player/AI residency and
  missing CDO, `ROTATION` for the `WillowPawn.SetStance` aim-disable branch, `CRATE_OWNED` for cross-crate
  `BehaviorKernel` consumers, and `AI_STANCE_POST_BASE_HOOKS` for `WillowAIPawn.SetStance`);
- `crates/ow-combat/src/death/toss.rs` (6 `NotRead` call sites flowing through `resident`: unloaded `Controller`,
  `WillowAIPawn` receiver, `ItemTossTargetActors` entries, `WorldInfo`, and `WillowPawn` receiver).

### Decision

Record the clean-room analysis for the 12 listed `NotRead` stops in
[docs/verification/NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md](../../verification/NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md) so a
separate implementer lane can replace those stops in both files (this branch is docs-only; the runtime `NotRead`
refusals remain present on `main` until an implementer PR lands):

1. **`WillowPawn.SetStance` aim-disable rotation branch (`stance.rs:402`, ST2):** when `Controller != None` and
   the aim test (`NATIVE_MAYA9_AND_AFTER.md` section 3.1) transitions from `true` to `false`, copies
   `Pawn.DesiredRotation = Pawn.Rotation` and invokes `Controller.SetRotation(Pawn.Rotation)` (`Actor.SetRotation`,
   preserving all landed outcomes in `crates/ow-combat/src/bleed_natives.rs:1799-1852`, `:474-492`: `bDeleteMe` /
   static / immovable-after-`Actors::begun_play()` rejection, equal-rotation early success before
   attachment/encroacher/collision checks, direct rotation write on live non-colliding unattached controllers as well
   as unattached non-encroaching colliding controllers under the headless no-geometry service, and write-free refusal
   for attached, encroacher, or unsupported colliding controllers).
2. **`WillowAIPawn.SetStance` post-base AI hooks (`stance.rs:629`, ST4a–ST4b):** shared by `WillowAIPawn`,
   `WillowAICranePawn`, and `DeployableTurretActor`. After base `WillowPawn.SetStance` returns `true`, runs four hooks
   in order (preflighting pre-commit hook inputs before the first write and wrapping any post-`OnExitStance`/
   `OnEnterStance` event-mutated hook refusal with `after_partial_writes`):
   - Hook 1: if `CurrentStance.bAllowMovementDodges` and `BodyClass != None`, walks `AnimationParentBody` while
     `bDodgeUseParent` is true, reads `MovementDodgeTime` (`Min`, `Max`), and when `Min > 0 && Max > 0 && Min <= Max`
     draws one 15-bit `rand()` for `delay = Min + (Max - Min) * (rand() / 32767.0)` and arms non-looping Actor timer
     `DoMovementDodge` (exact write-free, RNG-free no-op otherwise; timer arming is `LayerAbsent("actor timers")`);
   - Hook 2: if `MyWillowMind != None`, calls `MyWillowMind.SetFacingPolicy(1, None, (0, 0, 0))`, writing only
     `MyWillowMind.FacingPolicy = 1` (exact no-op when `MyWillowMind == None`);
   - Hook 3: if `SMComponent != None` and the active special move definition `IsA(SpecialMove_Turn)`, calls
     `SMComponent.StopAny()` (`GearboxFramework.SpecialMoveComponent.StopAny` is already bound in
     `crates/ow-combat/src/death.rs:75-86` as a presentation no-op; exact no-op when idle/non-turn, and
     `LayerAbsent("special moves")` when an active `SpecialMove_Turn` requires real teardown);
   - Hook 4: resolves `GetNavigationHandle()` (creating `ClientNavigationHandle` on demand on `NM_Client`, reading
     `Controller.NavigationHandle` otherwise) and refreshes its non-reflected navmesh anchor/obstacle state (exact
     no-op when `None`; client handle creation and non-None navmesh refresh classify as `LayerAbsent("navmesh")`).
3. **Host residency and cross-crate boundaries (`stance.rs` ST1a/ST1b/ST3 and `death/toss.rs` DT1–DT6):** binary
   inspection confirms zero package or on-demand asset loads across all stance and loot-toss routines (distinct from
   Hook 4's on-demand `ClientNavigationHandle` creation on `NM_Client`), and the real game has a single
   `BehaviorKernel`. Reclassify residency/CDO stops from `NotRead` to `LayerAbsent("ow-defs")` and `CRATE_OWNED` from
   `NotRead` to `LayerAbsent("ow-behavior")`, keeping strict write-free / RNG-free preflight order.

### Verification status

- **Verified:** none in the running game (no live bl-sdk session was run).
- **UNVERIFIED:** every binary-derived rule in `NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md`, including the rotation branch,
  the four `WillowAIPawn.SetStance` post-base hooks, `ItemTossSpeed` layout confirmation, and absence of package or
  on-demand asset loads (distinct from Hook 4's on-demand `ClientNavigationHandle` creation on `NM_Client`).
- **Docs-only scope:** zero production code edits and zero Rust builds in this analyst lane; `ROADMAP.md`,
  `THIRD_PARTY.md`, and `LICENSE` untouched.
