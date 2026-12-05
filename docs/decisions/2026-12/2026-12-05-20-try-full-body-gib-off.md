## 2026-12-05: Implement `WillowPawn.TryFullBodyGib` gib test, player override, and `FullBodyGib` execution in Off

AI-assisted (Antigravity / Claude Opus 5.5). Lane `IMPL-TRY-FULL-BODY-GIB`, clean-room implementation from
`docs/verification/NATIVE_TRY_FULL_BODY_GIB.md` (PR `#892`, decision `2026-12-05-19`, including §1.5 `FullBodyGib`
execution addendum) and `docs/verification/NATIVE_BOUNDING_CYLINDER_AND_AFTER.md` section 4 alone. No executable,
`local/analysis/`, Ghidra, or REA output was read. No new dependency and no loosened bounds check. **Merge dependency:**
docs PR `#892` (`2026-12-05-19`).

- **Why:** Close both `GIB_TEST` (blocking vertical-slice link 13 `go_down` into link 14 `bleed_out_respawn`) and
  `THE_GIB` (blocking link 3 `kill_enemy` overkill gibs into link 5 `loot_drop_on_kill`) in `ParityMode::Off`, with zero
  new Hub rulings required.
- **Cooked UPK export check (`ow-package --exports` / `parse_package` on `WillowGame.upk`, `GearboxFramework.upk`, and
  `Engine.upk`):** verified `WillowPawn.TryFullBodyGib` signature `(float Damage, Controller InstigatedBy,
  class<DamageType> DamageType, WillowDamageTypeDefinition DamageTypeDefinition, vector HitLocation, vector Momentum) ->
  bool`, subclass hierarchy (`WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`, `WillowPlayerPawn` all under
  `WillowPawn`), `WillowPawn.{bGibbed, MyDeathDef, bDidServerGibPawn, DeathTime, ConsumerHandle, CheckGoToDyingState}`,
  `BodyClassDeathDefinition.{GibTriggers, bCensorGibs, BehaviorProviderDefinition, OnDeathGib}`,
  `BodyHitRegionDefinition.GoreTriggerData` (`HealthPctDamageThreshold: FloatProperty`, `DamageTypeTrigger:
  ObjectProperty`, `DamageSourceTrigger: ClassProperty`), `GearboxPawn.DyingScream` (`Engine.AkEvent.AkPlayingInfo`:
  `SourceComponent: ComponentProperty`, `AkPlayingId: IntProperty`), `Actor.{bHidden, bNetDirty, bSkipHiddenReplication,
  Components}`, `WorldInfo.{TimeSeconds, NetMode}`, `GameInfo.GoreLevel` (`IntProperty`),
  `GearboxEngineGlobals.TheTargetableList`, `TargetableList.{FullTargetableList: ArrayProperty, TargetableAllegianceMap:
  StructProperty}`, and `WillowPlayerController.PlayerStats`.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; every rule UNVERIFIED in game):**
  - `crates/ow-combat/src/bcyl_tail.rs`:
    - Replaced `GIB_TEST` in `WillowPawn.TryFullBodyGib` with the write-free, load-free eligibility test:
      - Keeps `bGibbed || MyDeathDef == None` early returns **before** validating `bDidServerGibPawn` and the first
        four arguments, and alive (`Health > 0.0`) early out with zero writes and strict scalar / residency validation
        (including `HealthPool` manager/pool residency).
      - Computes `damage_ratio = if MaxHealth <= 0.0 { 1.0 } else { Damage / MaxHealth }` (finite check) and scans
        resident `MyDeathDef.GibTriggers` (`GoreTriggerData`) by object/class identity (`HealthPctDamageThreshold <=
        damage_ratio`, `DamageTypeTrigger == None || == DamageTypeDefinition`, `DamageSourceTrigger == None ||
        (DamageType != None && is_child_of(DamageType, DamageSourceTrigger))`).
      - Checks `|WorldInfo.TimeSeconds - Pawn.DeathTime| < 0.0001`.
      - Returns `Ok(false)` with zero writes whenever either gate fails.
    - When triggered (or `bDidServerGibPawn == true`):
      - On `WillowPlayerPawn`: resolves `CheckGoToDyingState` load-free via `Vm::find_loaded_method` and dispatches it
        **twice** in sequence (re-resolving against the live post-first-dispatch state for the second call), with
        counter-guarded `after_partial_writes` on any post-mutation error, returning `bGibbed` (`false`).
      - On non-player `WillowPawn` (`WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor` and
        script subclasses), retiring `THE_GIB` with branch-scoped write-free preflight (censored gibs do not reject on
        `Components`, `TheTargetableList`, or `DyingScream`) + dry-run writes + post-`OnDeathGib` live re-checks +
        general `after_partial_writes` for every error after any committed mutation on either branch:
        1. Gore censorship gate (`MyDeathDef.bCensorGibs && Default__GameInfo.GoreLevel > 0`, load-free CDO lookup;
           `false` by default in headless).
        2. Uncensored block: writes `bGibbed = true`, dispatches `OnDeathGib` via `CombatState.on_behavior_event` when
           `MyDeathDef.BehaviorProviderDefinition != None` (no-op when `None`), commits `Actor.SetHidden(true)`
           (`bHidden = true`, `bNetDirty = true`, governed by `HeadlessPresentation` `2026-12-04-05` when `Components`
           is non-empty), checks `GearboxEngineGlobals.TheTargetableList` (`2026-12-05-07`: no-op when absent/empty on
           both `FullTargetableList` and `TargetableAllegianceMap`, strict `NotRead` when populated), and checks
           `GearboxPawn.DyingScream` (exact native no-op when empty; refuses with typed `NotPorted` under **either**
           `HeadlessPresentation` setting when active, without extending `2026-12-04-05`).
        3. Runs even when censored: off-client (`WorldInfo != None && NetMode != NM_Client (3)`) sets
           `bDidServerGibPawn = true`, `bNetDirty = true`, and `bSkipHiddenReplication = true`; checks `InstigatedBy`
           (`WillowPlayerController.PlayerStats == None` no-op; `PlayerStats != None` strict `NotRead` unconditionally
           per Approved Hub Ruling R2 `2026-12-05-06`).
        4. Dispatches trailing script `WillowPawn.CheckGoToDyingState()` and returns `WillowPawn.bGibbed`.
  - `crates/ow-combat/src/bcyl_tail_tests.rs`: added synthetic unit tests covering native early-return order before
    `bDidServerGibPawn`/arg validation, eligibility gates, `WillowAIPawn` / `WillowAICranePawn` /
    `DeployableTurretActor` full-body gib execution, `SetHidden` / `HeadlessPresentation` ON & OFF, `DyingScream` empty
    no-op & active `NotPorted` under both `HeadlessPresentation` settings, `TheTargetableList` empty / list-populated /
    map-populated, `OnDeathGib` dispatch + post-write `after_partial_writes`, `NM_Client`, `PlayerStats` R2 refusal,
    branch-scoped gore censorship (plus censored `after_partial_writes`), `WillowPlayerPawn` dual state-aware
    `CheckGoToDyingState` dispatches across separate starting states (including state change during the first dispatch),
    `ParityMode::Reference` unbound, and zero native shadows (`audit_new_vms`).
- **Verification status:** every rule remains **UNVERIFIED** in the running game; verified by synthetic unit tests,
  full workspace build/test suite, `tests/crate_edges_test.py`, and `tools/leak_gate.py`.
