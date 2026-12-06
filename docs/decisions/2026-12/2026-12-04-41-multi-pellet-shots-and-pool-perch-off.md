## 2026-12-04: Multi-pellet shots, impact behaviors, and pool/perch closures in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-MULTI-PELLET-AND-IMPACT-SHOTS, rebased onto `origin/main`
(`ef0b55b3e3`). Clean room: implemented solely from the own-words verification notes
`docs/verification/NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md` (PR #845, decision `2026-12-04-23`, sections 1 to 4) and
`docs/verification/NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` (PR #857, decision `2026-12-04-35`, sections 3, 4, 5, and
6, approved hub rulings R1 and R2). This lane did not read `Borderlands2.exe`, `local/analysis/`, Ghidra, or REA. No
real-game session was run. **Every rule is UNVERIFIED in the running game.** `ParityMode::Reference` is unchanged.

- **Problem:**
  1. `crates/ow-combat/src/hit/shot.rs` refused multi-pellet shots (`ProjectilesPerShot > 1`), no-firing-mode shots,
     firing-mode `DamageTypeDefinition` overrides, and `ImpactResponses` / `OnAnyImpact` impact behavior dispatch as
     `NotYet { NotRead }` in `ParityMode::Off`.
  2. `crates/ow-combat/src/hit/pools.rs` refused duplicate-resource `ApplyCharacterClassStartingValues` calls and
     non-authoritative/unspawned pool managers as `NotYet { NotRead }`, refused `IsStaggered` S2 for
     `WillowPlayerPawn`, `WillowAICranePawn`, and `DeployableTurretActor`, and refused `DropCombatPerch` D2 for
     `WillowAICranePawn` / `DeployableTurretActor` and D3 when the perch guard held.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **Multi-pellet shots, firing-mode override, and impact behaviors (`crates/ow-combat/src/hit/shot.rs`):**
    1. `is_player_pawn`: strictly read-only, load-free `Pawn.IsPlayerPawn()` (`WillowPlayerPawn` -> `true`; `Pawn` /
       `WillowPawn` / `WillowAIPawn` -> `Controller != None && Controller.bIsPlayer`).
    2. `get_multi_projectile_damage` and `pellet_damage`: walks `InstantHitDamageModifierStack` (`MT_Scale` 0 into
       `scale_pos`/`scale_neg`, `MT_PreAdd` 1, `MT_PostAdd` 2) to split only bonus damage across `ProjectilesPerShot`
       while keeping full `InstantHitDamageBaseValue * scale_factor` for player multi-pellet `Bullet` shots; keeps full
       `InstantHitDamage` for AI, single-pellet, and `HitScan` shots.
    3. `consume_shot_ammo`, `plan_shot`, and `fire_shot_with_ammo`: deducts `ShotCost` once per trigger pull via
       `AddAmmo(-ShotCost)` (skipping with zero writes when `InvManager.bInfiniteAmmo` is true), returns zero pellets
       (`batch: None`) when `GetFiringModeDefinition()` is `None` while still spending ammo once, and keeps barrel ->
       elemental -> type firing-mode priority.
    4. `damage_type_for_firing_mode` (also wired into `shot::shot` in `Off`): pure override taking
       `FiringModeDef.DamageTypeDefinition` when non-None, else `InstantHitDamageTypeDefinitions[0]`, else `None`.
    5. `damage_surface_type_from_impact`, `impact_response_index`, `run_behaviors_for_impact`, and
       `process_instant_hit_bullet`: resolves surface via read-only `WillowGame.IDamageSurface` check (verified in
       cooked `WillowGame.upk`) and `GetDamageSurfaceTypeFromHit(HitInfo)` (else `SURFACE_Default` `0`), scans
       `ImpactResponses` for the first matching `DamageSurfaceType`, skips `TakeDamage` when
       `bDisableRegularBulletDamage` is true, packs `"ImpactData"` into cooked `Engine.BehaviorBase.BehaviorParameters`
       (`Parameters` array of `BehaviorParameterUnion { ParameterName, ImpactInfoData }`), and dispatches `OnAnyImpact`
       then `ImpactResponses[idx].Behaviors` via `Engine.BehaviorBase.RunBehaviors` (refusing write-free with `NotRead`
       when a non-None `FiringModeDef.ExplosionOverrideDefinition` targets `WillowGame.Behavior_Explode`, whose cooked
       properties do not include an override slot).
    6. All new Off helpers enforce strict read-only/load-free preflight, `array_dim == 1` scalar checks,
       `DefStore::is_skipped_or_inherited` -> write-free typed `NotYet::NotRead` guards, undefined class-stub
       refusals (`!layout.is_defined()`), and finite float checks before mutating state; post-write errors use
       `after_counted_writes`.
  - **Pools, stagger, and combat perch (`crates/ow-combat/src/hit/pools.rs`):**
    1. `apply_class_starting_values`: removes the duplicate-resource and non-authoritative/unspawned manager `NotRead`
       refusals (`bReinitializeExistingPool = false` keeps existing pools and `NextPoolGUID` untouched and writes
       `PoolRef::INVALID` to stored reference fields whose definition is set). Adds opt-in Off headless setting
       `HeadlessPoolOverflowWarning` (`enable_headless_pool_overflow_warning`, hub ruling R2) for the 16-slot overflow
       5-second on-screen debug warning (refusing `NotPorted` before writes when disabled; logging harness input and
       returning `PoolRef::INVALID` when enabled; duplicates do not overflow).
    2. `is_staggered`: closes S2 for `WillowPlayerPawn` (returns `false`) and for `WillowAICranePawn` /
       `DeployableTurretActor` (inherit `WillowAIPawn.IsStaggered` reading scalar `StaggerState.bIsStaggered`), keeping
       S2 for unknown direct `WillowPawn` subclasses and explicit unread-native slices.
    3. `drop_combat_perch`: closes D2 for `WillowAICranePawn` and `DeployableTurretActor` (inherit
       `WillowAIPawn.DropCombatPerch`) and implements the D3 body under opt-in Off headless setting
       `HeadlessPerchDropVisuals` (`enable_headless_perch_drop_visuals`, hub ruling R1; refusing `NotPorted` before
       writes when disabled). Under R1, spawns `PerchProjectile.ProjectileClass` at pawn `Location`/`Rotation` (null
       owner/instigator; returning untouched on null class or failed spawn), clears `PerchState.AttachmentName`, clears
       `bPerchAttached` only when `Mesh != None`, sets `Definition` and `ExpLevel = max(ExpLevel, 1)` (cooked
       `WillowProjectile.ExpLevel`), launches at 100 uu/s along pawn facing (`Velocity`, facing `Rotation`,
       `Acceleration`; `PHYS_RigidBody` with `CollisionComponent != None` refuses `LayerAbsent`), clears
       `PerchProjectile`, and logs the R1 harness input.
- **Tests (synthetic fixtures):**
  - New `crates/ow-combat/src/hit/shot_tests.rs`: multi-pellet player/AI/HitScan/single-pellet damage split, once-per-
    shot ammo deduction + infinite ammo + no-firing-mode zero-pellet shot, pure-override `DamageTypeDefinition`,
    `IDamageSurface` surface lookup + `bDisableRegularBulletDamage` + `RunBehaviorsForImpact` `"ImpactData"` packing
    into `BehaviorParameters.Parameters` + write-free `NotRead` on non-None `ExplosionOverrideDefinition` with
    `WillowGame.Behavior_Explode` + preflight refusal before writes, non-finite float errors, and `Reference`
    invariance.
  - Updated `crates/ow-combat/src/hit/pools/stagger_tests.rs`, `perch_tests.rs`, `tests.rs`: S2 closures, D2/D3
    execution (with/without `Mesh`, null `ProjectileClass`, `AccelRate`, `PHYS_RigidBody` `LayerAbsent`, R1 opt-in and
    `Reference` refusal), duplicate-resource `NextPoolGUID` invariance, and R2 16-slot overflow opt-in & `Reference`
    refusal.
  - Updated superseded `Off` `NotRead` assertions in `crates/ow-combat/src/run/tests.rs` (4 `apply_class_starting_values`
    tests) and `crates/ow-combat/src/run/shots/tests.rs` (1 `Barrel_OwnType` `Off` branch) while keeping `Reference`
    assertions unchanged.
- **Verified:** automated `cargo build --workspace` (0 warnings), `cargo test --workspace`, `tests/crate_edges_test.py`,
  `tools/leak_gate.py`, and `tools/decisions_index.py` (counts reported in the lane hand-back).
- **Not verified:** every rule remains UNVERIFIED in the running game; `Beam`/`Rocket` firing modes, fire modes != 0,
  rigid-body projectile impulse physics, and live `IInstanceData` `"CombatPerch"` visual attachment snapping remain
  unported/unread.
- **Sensitive files:** none.
