## 2026-12-04: Stage 10 shield penetration, OnShieldDepleted, and ShieldVar fallback in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-SHIELD-PENETRATION-AND-DEPLETED, branched from
`origin/fix/rust-recent-damage-shield` (`244545f`). Clean room: implemented from
`docs/verification/NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` (#831, section 2),
`docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` (#829, section 3) and hub ruling `2026-12-04-07`, and
`docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (#833, section 3) alone; this lane did not read the
executable, `local/analysis/`, Ghidra or REA output. No session was run. Every rule is UNVERIFIED in the running game.
Off only; Reference mode is unchanged. Stage 15 of `shield_stage.rs`, `run.rs`, and link 13-14 bleed natives are
untouched; `damage.rs` in Off checks residency on `pipeline.DamageTypeDef` before stage 4, prepares the reset
`DamageSummary` in memory so preflight refusals (including stage 10 `SHIELD_ABSORBED_AMMO`) remain write-free and
unmarked, and publishes the reset `DamageSummary` after all preflights pass and before commit dispatches callbacks such
as `ShieldPrimedStateChanged`.

- **What was decided**, in `ow-combat` (`shield_depleted.rs`, `shield_stage.rs` stage 10, `skill_event.rs`, `go_down.rs`):
  - **Shield penetration (`ShouldDamageSourcePenetrateShields`, #831 section 2):**
    - Strictly write-free, load-free, RNG-free preflight replacing `SHIELD_PENETRATION`: returns `false` when
      `DamageInstigator` is absent or not a resident `WillowPlayerController`, `DamageSource` is absent or not a
      loaded `WillowDmgSource_Bullet` (or subclass), or `PercentChanceInstigatedBulletDmgIgnoresShields <= 0.001`
      (field identity **UNVERIFIED (fitted)** per #831 section 1).
    - Returns `true` deterministically for `chance >= 100.0` (stage 10 skips absorption, `RecentDamage`,
      `NotifyRecentDamage`, and `OnShieldDepleted`, leaves `IncomingDamage` unchanged, and still runs
      `SetShieldStrength(S_before)` plus the `ShieldResourcePool` primed-state hook when a pool is valid).
    - Refuses `0.001 < chance < 100.0` with typed `NotPorted` (`PENETRATION_ROLL`) before any write or RNG draw
      (open item if a future skill needs a hub-approved `CrtStream` for fractional penetration rolls).
  - **`ShieldResourcePool` value-change primed-state hook and `OnShieldDepleted` (#829 section 3 + hub ruling
    `2026-12-04-07`):**
    - On an authoritative `ShieldResourcePool`, preflights `Definition`, `AssociatedProvider` (`Controller`) -> `Pawn`
      (`WillowPawn`) -> `EquippedItems[0]` (`WillowShield`) -> `ShieldDef`, evaluates `bPrimed` across
      `EShieldPrimeMechanism` `0..=6` via `crate::hit::pools::primed`, dry-runs `bPrimed` via `Heap::check_write_in`,
      and commits `bPrimed` + `ShieldPrimedStateChanged()` immediately after `SetShieldStrength` and before
      `OnShieldDepleted`.
    - Replaces `DEPLETED` with write-free, load-free, dispatch-free `plan_on_shield_depleted` and commit in engine
      order: validates `WillowPawn` receiver; when `WorldInfo.Game` is a `WillowGameInfo` and `ShieldArmor` resolved
      to a valid pool, preflights `GlobalSkillManager` events 10 (`bHasPoolBeenFullSinceLastBeingDepleted`) and 31
      (refusing lazy manager creation, matching active skills, or non-empty `DeferredSkillActivationList` before any
      write) and human-controlled `CombatMusicManager` shield-down threat (gated by `TimeBetweenShieldDownThreats` and
      `#801`'s explicit `ThreatModelNoOp` logged harness setting per hub ruling `2026-12-04-07`); checks cloak
      (`BodyClass`, `bCloaked`, AI `bVehicleBlockingActor`) and AI `BodyClass.LostShieldAnim` along
      `AnimationParentBody`.
    - Binds standalone `WillowDamageSource.ShouldDamageSourcePenetrateShields`, `WillowPawn.OnShieldDepleted`,
      `WillowPlayerPawn.OnShieldDepleted`, and `WillowAIPawn.OnShieldDepleted` in Off via `go_down.rs`, and adds
      events `10`, `31`, and `32` to the read-handler set of `SkillEffectManager.NotifySkillEvent` (`skill_event.rs`,
      per #829 section 3.3).
  - **Stage 10 `ShieldVar` fallback (#833 section 3):**
    - Replaces `SHIELD_VAR`: changes `ShieldPlan.pool` to `Option<ObjRef>`. When `ShieldArmor` resolves to no pool and
      scalar `ShieldVar > 0`, runs identical absorption/carry math, skips the pool write (`SetShieldStrength` never
      writes `ShieldVar`), uses scalar `ShieldMaxVar` as the severity divisor when `absorbed > 0` (refusing
      `ShieldMaxVar <= 0` with `NotRead` before any write), and routes depletion to `OnShieldDepleted` with
      `valid_pool = None`.
- **Pre-review 6-point self-audit (rebased onto `origin/main` `ef0b55b3e`, Lane G):**
  - Rebased onto `origin/main` (`ef0b55b3e`, resolving adjacent `go_down.rs`/`lib.rs` registration lines) and verified
    every cooked UPK class/struct/property/function identifier against installed `Core.upk`/`Engine.upk`/
    `GearboxFramework.upk`/`WillowGame.upk` (`ow-package --exports`) plus zero duplicate bindings or shadowed keys across
    `ow-combat`.
  - Fixed depleting hits with a base `Engine.DamageTypeDefinition`: extract `DamageType` byte from `willow_dt`
    (`WillowGame.WillowDamageTypeDefinition`) instead of `type_definition` so base definitions yield `0` cleanly.
  - Fixed `WillowAIPawn` cloak preflight when `BodyClass == None` and `bCloaked != 0` so `AIClass.OnUncloak` is
    refused with `NotRead(UNCLOAK_ACTIVE)` before any write.
  - Aligned `plan_on_shield_depleted`'s `DeferredSkillActivationList` check with `skill_event.rs` (canonical
    `WillowGame.SkillEffectManager.DeferredSkillActivationData` via `struct_by_path`, stored `Value::Bool` check on
    `bAllowSkillActivation`), added events `10`, `31`, and `32` to `skill_event::is_unread_event`, and enforced strict
    `array_dim == 1` / exact `PropKind::Float` / finite `new_value` across `shield_stage.rs` and `shield_depleted.rs`
    plus `c.has(i)` checks on standalone native calls.
  - Aligned `commit_shield` with native #829 section 3.1/3.3 order (`RecentDamage` + `NotifyRecentDamage` before
    `SetShieldStrength` / `ShieldPrimedStateChanged` before `OnShieldDepleted`) wrapped in `after_counted_writes`,
    removed unused legacy refusal constants (`SHIELD_PENETRATION`, `DEPLETED`, `SHIELD_VAR`), and explicitly marked
    `PercentChanceInstigatedBulletDmgIgnoresShields` as **UNVERIFIED (fitted)**.
- **Tests:** synthetic unit tests in `shield_depleted_tests.rs`, `shield_stage_tests.rs`, `recent_damage_tests.rs`,
  `skill_event_tests.rs`, and `run/tests.rs`.
- **Verified:** automated synthetic unit tests and Rust workspace gates (`cargo build --workspace`,
  `cargo test --workspace`, `tests/crate_edges_test.py`, `tools/decisions_index.py --check --baseline origin/main`,
  `tools/leak_gate.py --range origin/main..HEAD`; CTest and `tools/verify_packages.py` not run for Rust-only
  `crates/ow-combat/` change; visual N/A; `--slice-gate` not run). **Not verified:** everything in the running game.
- **Pre-Sol alignment (`#831` @ `a103e7e8c`, merged `origin/main`):** resolved the `go_down.rs` registration merge with
  `origin/main`, narrowed residency checks in `plan_shield_primed` (`AssociatedProvider`/`Pawn`/`EquippedItems[0]`) and
  `plan_on_shield_depleted` (`WorldInfo.Game` and uncloaked player `BodyClass`) to dereferenced paths only, added
  read-only `ShieldPrimedStateChanged` method-lookup preflight (`find_loaded_method` + `is_bound_unaudited`) in
  `plan_shield_primed`, wrapped `commit_on_shield_depleted` with `after_counted_writes`, and verified 0
  `native_shadows()`.
- **Sensitive files:** none.
