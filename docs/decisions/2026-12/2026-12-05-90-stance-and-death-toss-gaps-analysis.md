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
   `Pawn.DesiredRotation = Pawn.Rotation` and calls `Controller.SetRotation(Pawn.Rotation)` (`Actor.SetRotation` /
   `MoveActor`). Non-colliding unattached controllers write `Controller.Rotation = Pawn.Rotation` directly; colliding
   or attachment-bearing controllers reclassify to `NotPorted` until general `MoveActor` sweep is wired.
2. **`WillowAIPawn.SetStance` post-base AI hooks (`stance.rs:629`, ST4a–ST4b):** shared by `WillowAIPawn`,
   `WillowAICranePawn`, and `DeployableTurretActor`. After base `WillowPawn.SetStance` returns `true`, runs four hooks
   in order:
   - Hook 1: if `CurrentStance.bAllowMovementDodges` and `BodyClass != None`, walks `AnimationParentBody` while
     `bDodgeUseParent` is true, reads `MovementDodgeTime` (`Min`, `Max`), and when `Min > 0 && Max > 0 && Min <= Max`
     draws one 15-bit `rand()` for `delay = Min + (Max - Min) * (rand() / 32767.0)` and arms non-looping Actor timer
     `DoMovementDodge` (exact write-free, RNG-free no-op otherwise; timer arming is `NotPorted` until timers are wired);
   - Hook 2: if `MyWillowMind != None`, calls `MyWillowMind.SetFacingPolicy(1, None, (0, 0, 0))`, writing only
     `MyWillowMind.FacingPolicy = 1` (exact no-op when `MyWillowMind == None`);
   - Hook 3: if `SMComponent != None` and the active special move definition `IsA(SpecialMove_Turn)`, calls
     `SMComponent.StopAny()` (exact no-op otherwise; active turn teardown is `NotPorted` until `StopAny` is wired);
   - Hook 4: resolves `GetNavigationHandle()` (`ClientNavigationHandle` on client, `Controller.NavigationHandle`
     otherwise) and refreshes its non-reflected navmesh anchor/obstacle state (exact no-op when `None`; non-None
     navmesh refresh is `NotPorted`).
3. **Host residency and cross-crate boundaries (`stance.rs` ST1a/ST1b/ST3 and `death/toss.rs` DT1–DT6):** binary
   inspection confirms zero lazy object loads across all stance and loot-toss routines, and the real game has a single
   `BehaviorKernel`. Reclassify all 9 residency/CDO/cross-crate boundaries from `NotRead` to `NotPorted`, keeping
   strict write-free / RNG-free preflight order.

### Verification status

- **Verified:** none in the running game (no live bl-sdk session was run).
- **UNVERIFIED:** every binary-derived rule in `NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md`, including the rotation branch,
  the four `WillowAIPawn.SetStance` post-base hooks, `ItemTossSpeed` layout confirmation, and absence of lazy loads.
- **Docs-only scope:** zero production code edits and zero Rust builds in this analyst lane; `ROADMAP.md`,
  `THIRD_PARTY.md`, and `LICENSE` untouched.
