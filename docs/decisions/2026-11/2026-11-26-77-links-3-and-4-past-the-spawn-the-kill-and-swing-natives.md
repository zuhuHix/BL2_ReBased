## 2026-11-26: Links 3 and 4 past the spawn: the kill's and the swing's natives

AI-assisted (Claude Code, Claude Opus 5.5). Lane IMPL-LINKS-3-4-TAIL, on fix/rust-spawn-setbasevalue (#815 at
15a2953), so the gate can measure it. Clean room: implemented from docs/verification/NATIVE_LINKS_3_4_TAIL.md (#812 as
landed) and, for the plain reads, NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md section 4.2, with the stage rules of
NATIVE_DAMAGE_DEATH.md section 1 and NATIVE_DOWN_TIMERS.md, alone; this lane did not read the executable. No session
was run. Every rule is UNVERIFIED in the running game. Off only; Reference unchanged.

- **What was decided**, in `ow-combat`:
  - **the plain reads** (`links34_tail`): `DamagePipeline.GetBarrelSourceTime`, `GetPlantSourceTime`,
    `GetCanInflictFriendlyFire`, `Pawn.IsUsingWalkingPhysics` (the `EPhysics` names `PHYS_Walking` and
    `PHYS_NavMeshWalking`) and `SpecialMoveComponent.IsPlayingAny` (`CurrentSMData.SMD` set), each a declared field, else
    `VmError::Script`. `IsPlayingAny` was unbound in Off before; `ow-skills`' special-move test now expects the read;
  - **`GameInfo.IsFriendlyFire`'s interface argument** (#812 section 3, a hub question): option (B), in its own commit so
    it can be swapped: an `Object` whose class implements the declared interface is accepted (`Vm::implements_read_only`;
    a table that would need resolving first is `NotRead`). Option (A), the VM-wide conversion, is not done. **Hub ruling (2026-12-04):** option (B) approved (Off only, UNVERIFIED, no VM-wide conversion);
  - **`AdjustDamage`'s hit-region cap** (stage 13, `hit_region_cap`): `AddDamageToHitRegion` as section 4 reads it, a
    read-only plan that makes every refusal (the consumer of a non-Willow pawn, the Kismet event, a reaction that would
    fire, the region's death with behaviours or provider sequences, the damage-number notification, an object not
    resident, a field not declared) before one write of the helper's record list. The capped damage goes on through the
    pipeline, and `HitRegionCapReduction` is what the cap took. A reaction whose other conditions hold is refused
    whatever its `DamageTriggers` say (their fields are not named);
  - **`GetDisplayNameAtGrade`, `NotifyKilledEnemy`'s gates, `IsActionSkillRunning` and the dialog globals' `Get`** in the
    combat world (`links34_tail`), read-only, as sections 5 to 8 propose. `Get` is bound only where no pack bound it
    first; the mission bridge keeps its own;
  - **the shield stage and the protection timer** (stages 10 and 15, `shield_stage`): stage 10's plan computes the
    absorbed damage and the remainder; the pool's write waits until after stage 15's decision at the end of the pass, so
    a refusal in either writes nothing of both. Refused in the plan: a player instigator (its controller's damage-number
    notification and the penetration roll), a shield that would reach 0 (`OnShieldDepleted`), and **any absorbed damage**,
    because the victim's recent-damage record of the shield side names a tracker field the note does not name (the
    packages hold several candidates; none is picked). Stage 15: a player victim of an AI, the globals definition
    resident, its three fields declared; the timer's start is `NotRead`; an active timer keeps
    `MinimumHealthMaintainedByProtectionTimer`, with `ProtectionTimerReduction` written;
  - **the combat set-up preloads the globals definition's `Dialog`** when it is a handle the store has not loaded, logged
    as a harness input (UNVERIFIED; the shape of #808's manager-input preload).
- **Link 4's row 6** (section 9): `DoForceFeedbackWaveform` checks the waveform's `Scale` declaration on its class
  (loading nothing) and requires the waveform resident only past the gates, where `Scale` is written (`bcyl_tail`).
- **Not done:** row 4 (Maya's class-level resistance) needs #796's deferred `PlayerPawnDuringSetUp`.
- **Tests** (invented classes and the combat run's fixture): the hit-region cap (`hit_region_cap_tests.rs`: nothing for
  a clear flag or no helper, an unlimited region summed, a limit of 0.5 capping 60 to 50 and then 0, an independent region
  0 with its refusal, an allowed-type list, the death's behaviours and an unloaded provider refused before any write, a
  reaction that would fire, the Kismet event and a non-Willow victim, a mistyped list, NaN/overflow inputs and totals);
  the natives (`links34_tail_tests.rs`: the pipeline reads, `GetDisplayNameAtGrade`'s playthrough source and its
  refusals, `NotifyKilledEnemy`'s gates including `PlayerStats` None on cold globals and `PlayerStats` set refusing on
  cold globals, `IsActionSkillRunning`, the dialog globals and `route_dialog_globals` in both registration orders);
  stages 10 and 15 (`shield_stage_tests.rs`: pool residency before `PoolGUID`, constant-only `ShieldDamageModifier`,
  zero-factor commit no-op, commit preflight, `ShieldVar` fallback, NaN/overflow, protection timer); end-to-end
  `AdjustDamage` (`run/tests.rs`: summary schema preflight, stage-15 gate for unpossessed `WillowPlayerPawn` and
  `AIController`, shield pool and hit-region tracker unchanged on stage-15 refusal, 60-point hit capped at 50 removing
  50 health with `HitRegionCapReduction = 10`); `IsFriendlyFire`'s object case (`link34_tests.rs`); an unloaded waveform
  before and past the gates (`bcyl_tail_tests.rs`).
- **Review of #822, r1 (2026-12-04):**
  - **Hub ruling (keep `TRACKER` as `NotRead`):** kept `shield_stage::TRACKER` as `NotRead` because no tracked doc
    names `RecentDamageTracker`'s shield-side fields (clean room and rule 4);
  - **stage 10 read-only plan & residency** (`shield_stage.rs`): slot pool residency is checked before reading
    `PoolGUID` (`resolve_resident`); `ShieldDamageModifier` is read as a constant (`BaseValueConstant` ×
    `BaseValueScaleConstant`) and refuses with `SHIELD_FACTOR` (`NotRead`) if it names an attribute or initialization
    definition, loading/writing/drawing nothing; when `ShieldArmor` resolves to no pool, `ShieldVar` is checked
    read-only (int, declared) and > 0 refuses with `SHIELD_VAR` (`NotRead`);
  - **stage 10 & 13 commits** (`shield_stage.rs`, `hit_region_cap.rs`, `damage.rs`, `ow-world/src/pools.rs`):
    `commit_shield` skips `set_current` when `absorbed == 0.0` and preflights pool hook (`pools::current_hook_refusal`),
    resource definition residency, `WorldInfo.TimeSeconds`, and destination slots before writing; both `commit_shield`
    and `commit_cap` run only after stage 15 succeeds, so a stage-15 refusal leaves shield and tracker unchanged;
  - **summary schema preflight** (`damage.rs`): `check_stage_fields` validates `ShieldReduction`, `DamageDealtToShields`,
    `HitRegionCapReduction`, and `ProtectionTimerReduction` as declared floats on `DamageEventSummary` before
    `reset_summary` or stages 10/13/15 write anything (`VmError::Script` otherwise);
  - **non-finite guards** (`hit_region_cap.rs`, `shield_stage.rs`, `links34_tail.rs`): all numeric inputs and computed
    totals are checked finite (`VmError::Script`) before comparisons or writes;
  - **stage 15 gate** (`damage.rs`): `protection_applies` checks resident-only class metadata (`WillowPlayerPawn`,
    without requiring a possessing controller, and `Engine.AIController` instigator);
  - **`NotifyKilledEnemy` gate order** (`links34_tail.rs`): checks `PlayerStats.is_none()` (after declarations) before
    probing `WorldInfo`/`TheGlobalsDefinition` residency;
  - **`WillowDialogGlobalsDefinition.Get` single owner** (`links34_tail.rs`, `ow-mission/src/bridge.rs`): owned once by
    `ow-combat` with `route_dialog_globals` for the mission bridge's body, so either registration order works without a
    duplicate-key error (and a duplicate mission route or third-party owner still refuses).
- **Review r2 (#822, 2026-12-04):**
  - `dialog_get_native` (`links34_tail.rs`): in `Off`, whenever `WorldQuery` is present, prefers the resident load-free
    world lookup (`dialog_globals`) over the routed mission callback so a combined Off world never triggers lazy loads;
    mission callback remains active for Reference and standalone mission worlds without `WorldQuery` (tested for zero
    loads in both registration orders);
  - atomic commit preflight (`damage.rs`, `hit_region_cap.rs`, `shield_stage.rs`): before committing stage 10 or 13,
    dry-runs `check_commit` and `Heap::check_write_in` on both `HitRegionDamageList` and `pipeline.DamageSummary` (with
    `FinalDamage` populated) so a mistyped `FinalDamage` or incompatible record fails before either stage writes;
  - `preflight_commit` (`shield_stage.rs`): validates `CurrentValue`, `MaxValue`, `MinValue`, `PoolIdleDelayStartTime`,
    `RateRemainder` (if integer-only), and `TimeSeconds` with `finite(...)`;
  - `check_stage_fields` (`damage.rs`): requires `array_dim == 1` on all four `STAGE_FIELDS`;
  - `resolve_resident` (`shield_stage.rs`): checks `r.index >= POOL_SLOTS` before manager residency so an out-of-range
    index on a cold manager reaches the `ShieldVar` fallback;
  - tests (`run/tests.rs`, `shield_stage_tests.rs`, `links34_tail_tests.rs`): drives the 60-to-50 capped hit through
    `TakeDamage` (`hit_with_type`), verifies stage-15 refusal leaves both shield and tracker unchanged while flipping
    the timer flag lets the same plan commit, and covers `FinalDamage: Int`, `array_dim == 2`, cold out-of-range
    manager, non-finite pool slots, and Off zero-load `Dialog.Get` in both orders.
- **c72 runner catch (2026-12-04):** Fire driver `unlock_setup` (`crates/ow-cli/src/cmd/slice.rs`) preloads `Dialog` in Off (`ow_combat::links34_tail::preload_dialog_globals`), so L10–L12 `use` has `GD_Globals.Dialog.DialogGlobals` resident.
- **Measured:** see the GATES row of this lane.
- **Verified:** the tests on invented data. **Not verified:** everything in the running game.
- **Sensitive files:** none.
