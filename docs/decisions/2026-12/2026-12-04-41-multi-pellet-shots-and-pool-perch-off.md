## 2026-12-04: Multi-pellet shots, impact behaviors, and pool/perch closures in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-MULTI-PELLET-AND-IMPACT-SHOTS (merged with `origin/main`
`032d78a49b` and hardened for Sol `high` r1, Sol `medium` r2, and Sol `medium` r3). Clean room: implemented solely from
the own-words verification notes `docs/verification/NATIVE_RESOURCE_POOL_GAPS.md` (landed on `main`, sections 2.3 to
2.5, 4.2, and 4.3) together with the companion unmerged analyst notes `docs/verification/NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md` (PR
#845, decision `2026-12-04-23`, sections 1 to 4) and `docs/verification/NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` (PR
#857, decision `2026-12-04-35`, sections 3, 4, 5, and 6, approved hub rulings R1 and R2). This lane did not read
`Borderlands2.exe`, `local/analysis/`, Ghidra, or REA. No real-game session was run. **Every rule is UNVERIFIED in the
running game.** `ParityMode::Reference` is unchanged.

- **Problem:**
  1. `crates/ow-combat/src/hit/shot.rs` and `crates/ow-combat/src/run/shots.rs` refused multi-pellet shots
     (`ProjectilesPerShot > 1`), no-firing-mode shots, firing-mode `DamageTypeDefinition` overrides, and
     `ImpactResponses` / `OnAnyImpact` impact behavior dispatch as `NotYet { NotRead }` in `ParityMode::Off`.
  2. `crates/ow-combat/src/hit/pools.rs` refused duplicate-resource `ApplyCharacterClassStartingValues` calls and
     non-authoritative/unspawned pool managers as `NotYet { NotRead }`, refused `IsStaggered` S2 for
     `WillowPlayerPawn`, `WillowAICranePawn`, and `DeployableTurretActor`, and refused `DropCombatPerch` D2 for
     `WillowAICranePawn` / `DeployableTurretActor` and D3 when the perch guard held.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **Multi-pellet shots, firing-mode override, impact behaviors, and `fire:<pawn>` (`crates/ow-combat/src/hit/shot.rs`,
    `crates/ow-combat/src/run/shots.rs`, `crates/ow-combat/src/run.rs`):**
    1. `is_player_pawn`: strictly read-only, load-free `Pawn.IsPlayerPawn()` (`WillowPlayerPawn` -> `true`; `Pawn` /
       `WillowPawn` / `WillowAIPawn` -> `Controller != None && Controller.bIsPlayer`).
    2. `get_multi_projectile_damage` and `pellet_damage`: walks `InstantHitDamageModifierStack` (`MT_Scale` 0 into
       `scale_pos`/`scale_neg`, `MT_PreAdd` 1, `MT_PostAdd` 2) to split only bonus damage across `ProjectilesPerShot`
       while keeping full `InstantHitDamageBaseValue * scale_factor` for player multi-pellet `Bullet` shots; keeps full
       `InstantHitDamage` for AI, single-pellet, and `HitScan` shots.
    3. `consume_shot_ammo`, `plan_shot`, `fire_shot_with_ammo`, `fire_instant_shot`, and `fire_instant_shot_with_after`:
       deducts `ShotCost` once per trigger pull via `AddAmmo(-ShotCost)` (checking `InvManager.bInfiniteAmmo` first so
       infinite ammo skips reading `ShotCost` and makes zero writes), returns zero pellets (`batch: None` /
       `pellets_fired: 0`) when `GetFiringModeDefinition()` is `None` while still spending ammo once, guards
       `ProjectilesPerShot` against host work/allocation budget `MAX_PELLETS_PER_SHOT` (`256`) before allocating or
       tracing, collects ALL pellet traces (with `FiringSpread` RNG draws when `Spread > 0`) BEFORE applying any damage
       or impact behaviors so earlier pellets cannot alter what later pellet traces observe, preserves the fire-time
       `Shot` snapshot for each `Bullet` pellet so mid-flight amp removal does not alter already-fired pellet damage,
       enforces trace-before-damage ordering for `HitScan` (`fire_type == 3`) so missed pellets never read
       `InstantHitDamage`, invokes an optional per-pellet post-impact callback, and stops immediately if a terminal
       combat stop (`partial_commit_stop`) is latched.
    4. `run/shots.rs::fire` (`fire:<pawn>`): wired in `ParityMode::Off` to `shot::fire_instant_shot_with_after`
       (multi-pellet loop, absent firing mode returning `{"pellets":0}`, `HitScan`, and `ImpactResponses` /
       `OnAnyImpact`), supplying a typed harness `ImpactRecord` (`TraceHitInfo` and `ImpactInfo` with `HitActor` /
       `HitInfo` when declared so parameterized `IDamageSurface.GetDamageSurfaceTypeFromHit` and `"ImpactData"`
       behaviors receive typed hit data), propagating latched terminal combat stops (`StepLimit` /
       `partial_commit_stop`) immediately even in bridged runs and latching `StepLimit` at the shot boundary whenever
       earlier pellets or writes already mutated combat state (so `Run::apply` skips scripted snapshots and blocks
       later steps), and draining kills & loot after each pellet's full impact dispatch (including pellets with
       `bDisableRegularBulletDamage = true`) while retaining loot JSON in the fire result. `ParityMode::Reference` is
       unchanged and single-pellet regular-damage JSON stays identical to `hit`.
    5. `damage_type_for_firing_mode` (also wired into `shot::shot` in `Off`): pure override checking
       `FiringModeDef.DamageTypeDefinition` first (without reading `InstantHitDamageTypeDefinitions` when the override
       is taken), else `InstantHitDamageTypeDefinitions[0]`, else `None`.
    6. `damage_surface_type_from_impact`, `impact_response_index`, `run_behaviors_for_impact`, and
       `process_instant_hit_bullet`: accepts the fire-time `Option<&Shot>` (never recomputing `plan_shot` at impact),
       preflights all candidate behavior batches (`OnAnyImpact` + `ImpactResponses`, including `ExplosionOverrideDefinition`
       checks and `ow_behavior::kernel::run::preflight_run_behaviors_counted` for `BehaviorKernel` presence) BEFORE
       invoking `GetDamageSurfaceTypeFromHit` and BEFORE `TakeDamage`, re-reads live `ImpactResponses` after the surface
       callback if one ran, skips `TakeDamage` when `bDisableRegularBulletDamage` is true, packs `"ImpactData"` into
       cooked `Engine.BehaviorBase.BehaviorParameters`, and dispatches the prepared behavior batches directly after
       `TakeDamage` without stale-index re-reads.
    7. All new Off helpers enforce strict read-only/load-free preflight, `array_dim == 1` scalar checks,
       `DefStore::is_skipped_or_inherited` -> write-free typed `NotYet::NotRead` guards, undefined class-stub
       refusals (`!layout.is_defined()`), finite float checks before mutating state, and safe `space.names.get(id)`
       residency diagnostics; post-write errors use `after_counted_writes`.
  - **Pools, stagger, and combat perch (`crates/ow-combat/src/hit/pools.rs`):**
    1. `apply_class_starting_values`: removes the duplicate-resource and non-authoritative/unspawned manager `NotRead`
       refusals (`bReinitializeExistingPool = false` keeps existing pools and `NextPoolGUID` untouched and writes
       `PoolRef::INVALID` to stored reference fields whose definition is set). Checks `ResourcePools` with
       `is_skipped_or_inherited` BEFORE deleting existing pools (`NotRead`, write-free), and checks manager authority
       BEFORE eagerly loading cold pool definition handles. Adds opt-in Off headless setting
       `HeadlessPoolOverflowWarning` (`enable_headless_pool_overflow_warning`, hub ruling R2) for the 16-slot overflow
       5-second on-screen debug warning (refusing `NotPorted` before writes when disabled; logging harness input and
       returning `PoolRef::INVALID` when enabled; duplicates do not overflow).
    2. `is_staggered`: per landed `docs/verification/NATIVE_RESOURCE_POOL_GAPS.md` §4.2 (complete 5-class `WillowPawn`
       census), removes the `S2` refusal across the hierarchy (`WillowAIPawn`, `WillowAICranePawn`,
       `DeployableTurretActor`, and their subclasses read scalar `StaggerState.bIsStaggered`; `WillowPawn` and
       `WillowPlayerPawn` return `false`); `is_staggered_with` keeps explicit unread-native slice refusal for callers
       testing unknown native overrides.
    3. `drop_combat_perch`: closes D2 for `WillowAICranePawn` and `DeployableTurretActor` (inherit
       `WillowAIPawn.DropCombatPerch`). When all three perch guards hold (D3), per landed
       `docs/verification/NATIVE_RESOURCE_POOL_GAPS.md` §4.3 evaluates `PerchProjectile.ProjectileClass` directly in
       default Off (without requiring the R1 `HeadlessPerchDropVisuals` opt-in, since both paths terminate before
       visuals are involved): returns write-free `Ok(())` on `ProjectileClass == None`, and refuses active projectile
       drops write-free with typed `Missing::LayerAbsent("projectile initialization")` BEFORE spawning any actor or
       running begin-play callbacks while `WillowProjectile.InitFromDefinition` / `Init` remain unported. Residency
       diagnostics use safe `space.names.get(id)` formatting.
- **Tests (synthetic fixtures):**
  - `crates/ow-combat/src/hit/shot_tests.rs`: multi-pellet player/AI/HitScan/single-pellet damage split, once-per-shot
    ammo deduction + infinite ammo + no-firing-mode zero-pellet shot, pure-override `DamageTypeDefinition`,
    `IDamageSurface` surface lookup + `bDisableRegularBulletDamage` + `RunBehaviorsForImpact` `"ImpactData"` packing,
    `fire_instant_shot` pellet loop / `FiringSpread` RNG draws / all-pellet-traces-before-first-damage ordering for
    `HitScan` and `Bullet`, mid-flight amp removal invariance, write-free preflight before surface callback &
    `TakeDamage` (`ExplosionOverrideDefinition`, missing `BehaviorKernel`, live `ImpactResponses` re-read, prepared
    batch dispatch after shrinking `ImpactResponses`), untaken-branch skip tolerance (`DamageTypeDefinition` override
    and `bInfiniteAmmo`), foreign `NameId` safe residency diagnostics, non-finite float errors, and `Reference`
    invariance.
  - `crates/ow-combat/src/run/shots/tests.rs`: end-to-end `fire:<pawn>` tests in `Off` for multi-pellet `Bullet`,
    absent firing mode (`Type_NoMode`), `HitScan` (`Barrel_Suppress`), `ImpactResponses` (`Barrel_Responses` with
    `bDisableRegularBulletDamage`), typed harness `HitInfo`/`ImpactInfo` with parameterized
    `IDamageSurface.GetDamageSurfaceTypeFromHit` and `"ImpactData"` dispatch, bridged multi-pellet immediate stop on
    latched `StepLimit` (0 impact behaviors, 0 subsequent pellets), per-pellet multi-pellet loot attribution & result
    retention, plus `Reference` invariance.
  - `crates/ow-combat/src/hit/pools/stagger_tests.rs`, `perch_tests.rs`, `tests.rs`: §4.2 S2 census removal, default-Off
    D2/D3 null `ProjectileClass` write-free no-op and active-drop write-free `LayerAbsent("projectile initialization")`
    refusal (zero spawned actors / zero writes / zero `PreBeginPlay` callbacks, without visual opt-in), stale
    `WorldInfo`, skipped `ResourcePools` pre-deletion `NotRead` guard, non-authoritative/absent manager cold-load
    avoidance, foreign `NameId` safe residency diagnostics, duplicate-resource `NextPoolGUID` invariance, and R2
    16-slot overflow opt-in & `Reference` refusal.
  - Updated superseded `Off` `NotRead` assertions in `crates/ow-combat/src/run/tests.rs` (4 `apply_class_starting_values`
    tests) and `crates/ow-combat/src/run/shots/tests.rs` (1 `Barrel_OwnType` `Off` branch) while keeping `Reference`
    assertions unchanged.
- **Verified:** automated `cargo test -p ow-combat -p ow-cli` (0 warnings, 0 failures: `ow-combat` 744 passed / 2
  ignored, `ow-cli` 239 passed / 8 ignored; 983 passed / 0 failed / 10 ignored total), `python tests/crate_edges_test.py`
  (19/19 OK), `git diff --check`, `git merge-tree --write-tree origin/main HEAD`, `tools/decisions_index.py --check`,
  and `tools/leak_gate.py`.
- **Not verified:** every rule remains UNVERIFIED in the running game; `Beam`/`Rocket` firing modes, fire modes != 0,
  `DropCombatPerch` D3 projectile gameplay initialization (`WillowProjectile.InitFromDefinition` / `Init`), rigid-body
  projectile impulse physics, and live `IInstanceData` `"CombatPerch"` visual attachment snapping remain
  unported/unread.
- **Sensitive files:** none.
