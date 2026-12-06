## 2026-12-05: Close all 12 remaining `NotRead` stops in `ow-combat` `stance.rs` and `death/toss.rs` (`ParityMode::Off`)

AI-assisted (Antigravity).

### Context

`crates/ow-combat/src/stance.rs` had 6 remaining `NotRead` paths (`ST1a`/`ST1b` residency & CDO `NOT_LOADED`, `ST2`
controller rotation `ROTATION`, `ST3` cross-crate consumer `CRATE_OWNED`, and `ST4a`/`ST4b` post-base AI stance hooks
`AI_STANCE_POST_BASE_HOOKS`), and `crates/ow-combat/src/death/toss.rs` had 6 remaining `NotRead` paths (`DT1`–`DT6`,
flowing through `resident()`).

Clean-room specification `docs/verification/NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` (decision `2026-12-05-90`) resolved
all 12 paths from binary inspection.

### Decision

Close all 12/12 remaining `NotRead` paths across `crates/ow-combat/src/stance.rs` (6/6) and
`crates/ow-combat/src/death/toss.rs` (6/6) under `ParityMode::Off` only (`ParityMode::Reference` unchanged, `0`
`native_shadows()`):

1. **`stance.rs` ST1a, ST1b, ST3:** Reclassify `not_loaded()` (`NOT_LOADED`, covering handle residency and missing class
   default object) and `CRATE_OWNED` from `NotYet { NotRead }` to `NotYet { NotPorted }`.
2. **`stance.rs` ST2 (`ROTATION`):** When `Controller != None` and the aim test transitions from `true` to `false`,
   validate residency and scalar rotator declarations (`Pitch`, `Yaw`, `Roll` ints) on `Pawn.Rotation`,
   `Pawn.DesiredRotation`, and `Controller.Rotation`, copy `Pawn.Rotation` into `Pawn.DesiredRotation` and
   `Controller.Rotation` (setting `Controller.bNetDirty = true` when declared and changed) for non-colliding unattached
   controllers, and refuse colliding (`bCollideActors == true`) or attached (`Attached` non-empty) controllers
   write-free with `NotYet { NotPorted }`.
3. **`stance.rs` ST4a & ST4b (`WillowAIPawn.SetDefaultStance` / `WillowAIPawn.SetStance`, covering `WillowAIPawn`,
   `WillowAICranePawn`, and `DeployableTurretActor`):** Execute the full base `WillowPawn.SetStance` plan (including
   ST2) plus write-free preflight of all four ordered post-base AI hooks before committing writes:
   - **Hook 1 (dodge timer):** exact no-op (0 RNG draws) when `!CurrentStance.bAllowMovementDodges` or parent-walked
     (`bDodgeUseParent` / `AnimationParentBody`, cycle- and depth-guarded) `BodyClass.MovementDodgeTime` fails
     `Min > 0 && Max > 0 && Min <= Max`; stops write-free with `NotPorted` only when a valid range would arm
     `Actor.SetTimer(..., 'DoMovementDodge')`.
   - **Hook 2 (`MyWillowMind.SetFacingPolicy`):** writes `MyWillowMind.FacingPolicy = 1` (leaving `FacingActor` /
     `FacingVector` untouched) when `MyWillowMind != None`; exact no-op when `None`.
   - **Hook 3 (`SpecialMove_Turn`):** exact no-op when `SMComponent == None` or `CurrentSMData.SMD` is `None` / not a
     `WillowGame.SpecialMove_Turn`; stops write-free with `NotPorted` only when an active `SpecialMove_Turn` needs
     `SMComponent.StopAny()`.
   - **Hook 4 (`GetNavigationHandle`):** exact no-op on standalone/server (`WorldInfo.NetMode != 3`) when
     `Controller == None` or `Controller.NavigationHandle == None`; stops write-free with `NotPorted` only on
     `NM_Client` (`NetMode == 3`) or non-None `Controller.NavigationHandle`.
4. **`death/toss.rs` DT1–DT6:** Reclassify `resident()` from `NotYet { NotRead }` to `NotYet { NotPorted }` across all
   6 residency sites (`WillowPlayerPawn.Controller`, `WillowAIPawn` receiver, `ItemTossTargetActors` entries,
   `WorldInfo`, `WillowPawn` receiver, and `ai_pawn_toss_native` receiver), matching binary confirmation of zero lazy
   loads while preserving write-free and RNG-free preflight.
5. **Pre-Sol skip, finite, class-stub, and partial-write hardening:**
   - Guarded `stance.rs::read` and `death/toss.rs::scalar_prop` with `DefStore::is_skipped_or_inherited` (direct,
     nested-struct, and inherited CDO/archetype skips refuse write-free with `NotYet { NotRead }`).
   - Refused undefined class stubs (`!is_defined()`) with `NotYet { NotPorted }` in `stance.rs::is_a`, rejected
     non-finite `MovementDodgeTime.{Min,Max}` with `VmError::Script`, and included `vm.class_code_loads()` in
     `stance.rs::marks`.

### Verification Status

- **UNVERIFIED in the running game:** Every binary-derived rule above (ST2 controller rotation, ST4a/ST4b AI post-base
  hooks, zero lazy loads in stance and loot-toss natives) comes from executable inspection in
  `NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` and has not been confirmed in a live bl-sdk session.
- **Automated tests:** Synthetic unit tests in `crates/ow-combat/src/stance_tests.rs` and
  `crates/ow-combat/src/death/toss.rs` verify all 12 closed paths, write-free/RNG-free refusals, scalar/`array_dim == 1`
  checks, direct/nested/inherited skipped-decode `NotRead` guards, undefined class-stub `NotPorted` refusal, non-finite
  `MovementDodgeTime` script error, and `ow-combat`/`ow-cli` tests.
