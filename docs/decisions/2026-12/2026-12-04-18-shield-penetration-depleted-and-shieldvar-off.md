## 2026-12-04: Stage 10 shield penetration, OnShieldDepleted, and ShieldVar fallback in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-SHIELD-PENETRATION-AND-DEPLETED, branched from
`origin/fix/rust-recent-damage-shield` (`244545f`). Clean room: implemented from
`docs/verification/NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` (#831, section 2),
`docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` (#829, section 3) and hub ruling `2026-12-04-07`, and
`docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (#833, section 3) alone; this lane did not read the
executable, `local/analysis/`, Ghidra or REA output. No session was run. Every rule is UNVERIFIED in the running game.
Off only; Reference mode is unchanged. Stage 15 of `shield_stage.rs`, `damage.rs`, `run.rs`, and link 13-14 bleed
natives are untouched.

- **What was decided**, in `ow-combat` (`shield_depleted.rs`, `shield_stage.rs` stage 10, `go_down.rs`):
  - **Shield penetration (`ShouldDamageSourcePenetrateShields`, #831 section 2):**
    - Strictly write-free, load-free, RNG-free preflight replacing `SHIELD_PENETRATION`: returns `false` when
      `DamageInstigator` is absent or not a resident `WillowPlayerController`, `DamageSource` is absent or not a
      loaded `WillowDmgSource_Bullet` (or subclass), or `PercentChanceInstigatedBulletDmgIgnoresShields <= 0.001`.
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
      `WillowPlayerPawn.OnShieldDepleted`, and `WillowAIPawn.OnShieldDepleted` in Off via `go_down.rs`.
  - **Stage 10 `ShieldVar` fallback (#833 section 3):**
    - Replaces `SHIELD_VAR`: changes `ShieldPlan.pool` to `Option<ObjRef>`. When `ShieldArmor` resolves to no pool and
      scalar `ShieldVar > 0`, runs identical absorption/carry math, skips the pool write (`SetShieldStrength` never
      writes `ShieldVar`), uses scalar `ShieldMaxVar` as the severity divisor when `absorbed > 0` (refusing
      `ShieldMaxVar <= 0` with `NotRead` before any write), and routes depletion to `OnShieldDepleted` with
      `valid_pool = None`.
- **Tests:** synthetic unit tests in `shield_depleted_tests.rs`, `shield_stage_tests.rs`, `recent_damage_tests.rs`,
  and `run/tests.rs`.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game.
- **Sensitive files:** none.
