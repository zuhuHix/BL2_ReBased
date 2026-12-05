## 2026-12-05: Implement `WillowPawn.TryFullBodyGib` gib test and player override in Off

AI-assisted (Antigravity / Claude Opus 5.5). Lane `IMPL-TRY-FULL-BODY-GIB`, clean-room implementation from
`docs/verification/NATIVE_TRY_FULL_BODY_GIB.md` (PR `#892`, decision `2026-12-05-19`) and
`docs/verification/NATIVE_BOUNDING_CYLINDER_AND_AFTER.md` section 4 alone. No executable, `local/analysis/`, Ghidra, or
REA output was read. No new dependency and no loosened bounds check. **Merge dependency:** docs PR `#892`
(`2026-12-05-19`).

- **Why:** Close the final `NotRead` (`GIB_TEST`) blocking vertical-slice link 13 (`go_down` into link 14
  `bleed_out_respawn`) and non-gibbing link 3 (`kill_enemy`) deaths in `ParityMode::Off`, with zero new Hub rulings
  required.
- **Cooked UPK export check (`ow-package --exports` on `WillowGame.upk`):** verified `WillowPawn.TryFullBodyGib`
  signature `(float Damage, Controller InstigatedBy, class<DamageType> DamageType, WillowDamageTypeDefinition
  DamageTypeDefinition, vector HitLocation, vector Momentum) -> bool`, `WillowPawn.{bGibbed, MyDeathDef,
  bDidServerGibPawn, DeathTime}`, `BodyClassDeathDefinition.GibTriggers`, `BodyHitRegionDefinition.GoreTriggerData`
  (`HealthPctDamageThreshold: FloatProperty`, `DamageTypeTrigger: ObjectProperty`, `DamageSourceTrigger: ClassProperty`),
  and `WillowPawn.CheckGoToDyingState` / `WillowPlayerPawn.injured.CheckGoToDyingState`.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; every rule UNVERIFIED in game):**
  - `crates/ow-combat/src/bcyl_tail.rs`:
    - Replaced `GIB_TEST` in `WillowPawn.TryFullBodyGib` with the full write-free, load-free eligibility test:
      - Keeps `bGibbed || MyDeathDef == None` and alive (`Health > 0.0`) early outs with zero writes and strict scalar
        / residency validation (including `HealthPool` manager/pool residency).
      - Computes `damage_ratio = if MaxHealth <= 0.0 { 1.0 } else { Damage / MaxHealth }` (finite check) and scans
        resident `MyDeathDef.GibTriggers` (`GoreTriggerData`) by object/class identity (`HealthPctDamageThreshold <=
        damage_ratio`, `DamageTypeTrigger == None || == DamageTypeDefinition`, `DamageSourceTrigger == None ||
        (DamageType != None && is_child_of(DamageType, DamageSourceTrigger))`).
      - Checks `|WorldInfo.TimeSeconds - Pawn.DeathTime| < 0.0001`.
      - Returns `Ok(false)` with zero writes whenever either gate fails.
      - When triggered (or `bDidServerGibPawn == true`): on `WillowPlayerPawn`, resolves `CheckGoToDyingState`
        load-free via `Vm::find_loaded_method` (respecting active state override), dispatches it with `#518`
        counter-guarded `after_partial_writes`, and returns `Ok(false)` (`bGibbed` stays `false`); on non-player
        `WillowPawn` / `WillowAIPawn`, keeps typed `NotYet { NotRead }` (`THE_GIB`).
  - `crates/ow-combat/src/bcyl_tail_tests.rs`: added synthetic unit tests covering empty/non-matching `GibTriggers`,
    threshold / `DamageTypeTrigger` / `DamageSourceTrigger` (including subclass match) / `MaxHealth <= 0`, `DeathTime`
    mismatch, `WillowPlayerPawn` `CheckGoToDyingState` + `after_partial_writes`, non-player `THE_GIB` `NotRead`,
    `ParityMode::Reference` unbound, and zero native shadows (`audit_new_vms`).
- **Verification status:** every rule remains **UNVERIFIED** in the running game; verified by synthetic unit tests,
  full workspace build/test suite, `tests/crate_edges_test.py`, and `tools/leak_gate.py`.
