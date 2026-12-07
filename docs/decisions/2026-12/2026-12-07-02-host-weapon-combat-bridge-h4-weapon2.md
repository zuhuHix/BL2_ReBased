## 2026-12-07: Host weapon firing mechanics and combat dispatch bridge (H4-WEAPON2)

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Lane H4-WEAPON (decision `2026-11-16-61`) added a single-ray hit-scan trigger in `crates/ow-host/src/weapon.rs` that
only read a weapon from `--weapon FILE`, always fired automatically with zero spread and unlimited ammo, traced only
against H4 static `CollisionWorld` brushes, and returned `NotYet` for both the player's equipped weapon and target
damage. Advancing the `ow-host --play` vertical slice (Links 3, 5, and 8 in `docs/rust-port/SLICE_RUN_PLAN.md`
sections 4-6) needs world-inventory weapon lookup, `ow_combat::firing` trigger/spread/pellet/ammo/reload rules,
composed wall-and-pawn raycasting, and a bridge into `ow-combat`'s hit/damage/kill pipeline while keeping `play.rs`
and `main.rs` compiling untouched.

### Decision

Upgrade `crates/ow-host/src/weapon.rs` and `crates/ow-host/src/weapon/tests.rs` only, keeping all existing H4-WEAPON
public types, constants, and method signatures (`WeaponStats::new`, `Gun::new`, `Gun::step`, `evaluate`,
`equipped_weapon`, `target_damage`, `parse_spec`, `definition_data`, `record_notification`, `Shot`, `ShotHit`,
`RangeSource`, `RECORD`, `PROBE_RANGE`, `WEAPON_CLASS`) backwards-compatible:

1. **World-inventory equipped weapon resolution (`resolve_equipped_weapon`, `resolve_weapon_with_override`,
   `resolve_or_override`):**
   - Strictly read-only and load-free (`&World`): zero heap writes, zero lazy package loads, and zero RNG draws.
   - Under `ParityMode::Reference`, returns `Err(VmError::NotYet(equipped_weapon()))` so Reference behaviour stays
     identical to H4-WEAPON (rule R3).
   - Under `ParityMode::Off`, validates receiver class (`Engine.Pawn`), liveness (`!destroyed`), and residency, then
     checks `Pawn.Weapon` (`EquippedWeaponSource::PawnWeapon`) and falls back to the first readied `WillowWeapon`
     (`bReadied == true`) along `Pawn.InvManager.InventoryChain` (`EquippedWeaponSource::InventoryChainReadied`,
     with cycle detection and `ow_inventory::manager::MAX_CHAIN` bound). When no active or readied weapon exists,
     answers `Err(VmError::NotYet(equipped_weapon()))` per rule R3.
   - Strictly validates every scalar field (`array_dim == 1`, exact `PropKind`, finite floats, decode-skip taint check
     via `DefStore::is_skipped_or_inherited`) for `InstantHitDamage`, `FireInterval`, `ProjectilesPerShot`,
     `WeaponRange`, `Spread`, `bDisableWeaponSpread`, `AutomaticBurstCount`, `BurstInterval`, `ClipSize`, `ShotCost`,
     `ReloadTime`, `ReloadCnt`, `StoredAmmo`, `AmmoPool` (with residency checks on both `PoolManager` and resolved
     `ResourcePool`), `InvManager.bInfiniteAmmo`, and `DefinitionData.WeaponTypeDefinition.ReloadCompletePercent`.
   - `--weapon FILE` override (`resolve_weapon_with_override` / `resolve_or_override`) keeps precedence over
     world-inventory resolution.
2. **Firing mechanics wired to `ow_combat::firing` (`Gun::step_combat`, `Gun::begin_reload`, `Gun::abort_reload`):**
   - Trigger and burst gating wired to `ow_combat::firing::Burst`, `fire_interval` (spin-up still unread here), and
     `burst_interval`: `AutomaticBurstCount == 0` fires automatically while held, `1` fires semi-automatically (one
     shot per press), and `N > 1` completes an `N`-round burst and waits `burst_interval` before the next press
     (`NATIVE_WEAPON_FIRING.md` section 1.5, UNVERIFIED).
   - Multi-pellet spread: traces `ProjectilesPerShot` pellets (clamped to `1..=MAX_HOST_PELLETS`, 256) per trigger
     pull; when `spread_degrees > 0.0`, each pellet draws two floats from `GameRng::crt(CrtStream::FiringSpread)` via
     `frand_f32` and applies `ow_combat::firing::spread_offset` in the aim's local frame (`apply_spread_to_aim` using
     `ow_core::num::{cos_f64, sin_f64}`). When `spread_degrees == 0.0`, zero RNG draws occur.
   - Magazine ammo and reload (`AmmoState`, `ReloadState`): deducts `shot_cost` once per trigger pull regardless of
     pellet count (`NATIVE_WEAPON_TRIGGER_AMMO.md` section 2, UNVERIFIED). Emptying the clip with spare ammo arms
     auto-reload on the next refire tick (`AbortRefireShared`), refilling the clip at `ReloadTime *
     ReloadCompletePercent` (`DEFAULT_RELOAD_TIME = 2.1`, `DEFAULT_RELOAD_COMPLETE_PERCENT = 0.75`) and finishing at
     `ReloadTime`; `abort_reload` keeps refilled ammo only if `AmmoReloaded` already passed (`NATIVE_WEAPON_TRIGGER_AMMO.md`
     section 7, UNVERIFIED). Legacy `WeaponStats::new` defaults to `clip_size: None`, `automatic_burst_count: 0`, and
     `spread_degrees: 0.0`, preserving existing `play.rs` and `main.rs` behaviour and digests.
3. **Composed wall-vs-pawn raycasting (`PawnTarget`, `ray_intersect_shape`, `trace_world_and_pawns`,
   `collect_world_pawn_targets`):**
   - Exact `f64` ray intersection against vertical `Shape::Cylinder` and `Shape::Capsule` bounds (using
     `ow_core::num::sqrt_f64`) composed with H4 `CollisionWorld::trace` (nearest impact wins; wall wins exact ties;
     earlier slice entry wins pawn-vs-pawn ties).
   - Tracks `PawnShotHit::is_crit` and optional `bone_name` using an upper height-band stand-in
     (`DEFAULT_HEAD_ZONE_FRACTION = 0.22`, host stand-in, UNVERIFIED as the game's skeletal per-bone hit-region trace).
   - `collect_world_pawn_targets` reads live non-destroyed `Engine.Pawn` actors' `Location` and optional
     `CylinderComponent` (`CollisionRadius`, `CollisionHeight`) from `&World` read-only and skips pawns without bounds
     unless the caller passes an explicit `fallback_shape`.
4. **Combat hit dispatch bridge (`CombatHitContext`, `PawnHitDispatch`, `dispatch_pawn_hit`, `dispatch_combat_shot`):**
   - Strictly write-free, load-free preflight checks damage/geometry finiteness, `CombatState` service presence
     (`NotYet::LayerAbsent`), victim liveness (`!destroyed`), residency of victim and context objects in Off,
     `WillowGame.WillowDamagePipeline` layout presence, and loaded `TakeDamage` / `GetHealth` methods before any write.
   - Routes through `ow_combat::hit::shot::plan_shot` + `process_instant_hit_bullet` -> `ow_combat::hit::hit_with` when
     a `WillowWeapon` firing-mode route is supplied (in Off, `firing_mode == None` returns cleanly with zero writes per
     `NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md` section 3.1; in Reference, preserves `reference_shot`'s `NotYet::NotRead`
     refusal unchanged), or directly through `ow_combat::hit::hit_with` when a `damage_source` class is supplied without
     a firing mode.
   - Wraps any post-write Off refusal with `"stopped after partial writes: "` via
     `ow_world::pools::after_counted_writes`. Does not fabricate crit-damage multipliers (`ow_combat::hit::hit_with`
     currently passes zeroed `HitInfo`).

### Verification Status

- **UNVERIFIED in the running game:** Every game rule and host stand-in here (inventory resolution order, trigger/burst
  gating, local-frame spread composition, reload timing and abort rule, cylinder/capsule bounds, `0.22` head/crit band
  stand-in, and combat bridge wiring) is derived from existing clean-room records and is UNVERIFIED in a live bl-sdk
  session. (Only the spread-disc formula itself in `ow_combat::firing::spread_offset` was previously confirmed live in
  `docs/verification/WEAPON_PROJECTILES.md` section 10.)
- **Automated tests (synthetic fixtures only, AGENTS.md rule 9):** 20 unit tests in `crates/ow-host/src/weapon/tests.rs`
  (5 existing H4-WEAPON tests preserved plus 15 new H4-WEAPON2 tests covering inventory weapon lookup, chain fallback
  and cycle rejection, `--weapon` override precedence, strict scalar/finite-float validation, `ParityMode::Reference`
  invariance, semi-auto and multi-round burst gating, multi-pellet `GameRng` determinism, magazine depletion and
  reload/abort timing, cylinder/capsule wall-vs-pawn raycasting with crit-zone flagging, world pawn target collection,
  combat damage/kill dispatch, write-free preflight and partial-write prefixing, and end-to-end inventory-to-kill
  dispatch). No heavy installed runs (`--slice-gate`, `--walk`, `--play` window) were run by this feature lane.
