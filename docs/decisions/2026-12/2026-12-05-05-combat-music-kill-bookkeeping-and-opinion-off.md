## 2026-12-05: Combat music, kill bookkeeping, balance display names, opinion, and WillowAIPawn IPlayerMaster in Off

AI-assisted (Antigravity / Claude Opus 5.5). Lane `IMPL-COMBAT-MUSIC-KILL-BOOKKEEPING-AND-OPINION`, rebased onto
`origin/main` (`ef0b55b3e`). Clean room: implemented solely from the analyst verification record
`docs/verification/NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md` (PR #877, decision `2026-12-05-04`, with
Approved Hub Rulings R1 and R2 extending `2026-12-04-05`); this lane did not read `Borderlands2.exe`,
`local/analysis/`, Ghidra, or REA. No real-game session was run. **Every rule is UNVERIFIED in the running game.**
`ParityMode::Reference` is unchanged.

- **Problem:** Twelve Off-mode `NotYet::NotRead` sites remained across four `crates/ow-combat` modules:
  `combat_music.rs` (`PAWN_QUERY`, `MATERIAL_SLOTS`, `MANAGER_CLASS`, `DAMAGE_DEFAULT`, `THREAT_MODEL`),
  `links34_tail.rs` (`OTHER_BALANCE`, `NAME_FIXUP`, `KILL_BOOKKEEPING`), `hit/opinion.rs` (non-`WillowPawn` pawns,
  non-pawn / non-`PawnAllegiance` / non-`Controller` `Other`, and `Value::Class(Some(_))`), and `pawn_interface.rs`
  (`WillowAIPawn.QueryInterface(IPlayerMaster)`).
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **`crates/ow-combat/src/combat_music.rs`:**
    1. `PAWN_QUERY`: `AIPawnBalanceDefinition.ApplyGradeCustomizations` returns `false` with no error log and zero
       behaviors when the actor argument is not an `Engine.Pawn` subclass (`Actor.GetAPawn()` returns `None`).
    2. `MATERIAL_SLOTS` (Approved Hub Ruling R1): once validation gates pass and `MeshMaterial != None`,
       `WillowAIPawn.UpdatePlayThroughMaterial` emits `UPDATE_MATERIAL_HEADLESS_LINE` and returns `Ok(())` when
       `crate::bleed_natives::HeadlessPresentation` is enabled, or refuses write-free with typed `Missing::NotPorted`
       when disabled; `MeshMaterial == None` stays a silent `Ok(())`.
    3. `MANAGER_CLASS`: `preload_manager_inputs` also preloads `WillowGame.CombatMusicManager` and
       `WillowGame.CombatMusicParameters` into the resident class table when absent; `manager_plan` keeps its
       load-free class-residency check.
    4. `DAMAGE_DEFAULT`: `PlayerDamagedByEnemy` lazily materializes uncached package `DamageType` CDOs via
       `DefStore::class_default` (matching `Class.GetDefaultObject(false)`) and walks superclasses for purely
       synthetic classes, validating `bCausedByWorld` (`array_dim == 1`, `PropKind::Bool`).
    5. `THREAT_MODEL`: `PlayerDamagedByEnemy` executes `calculate_threat` (`PopulationMaster.MaxActorCost * 0.01`
       clamped to `[0.75, 1.0]`, plus `EnemyExpLevel - PlayerExpLevel` multipliers across `<= -5 .. >= +5` via
       `IBalancedActor`) and `add_threat` (`TimeOfNewCombatAction`, strict `>` moratorium check,
       `bCombatMusicManagerEnabled` gating positive deltas only, `HighestThreatAllowed` upper clamp,
       `RequiredThreatValueIfTargeted` lower clamp when `TargetedPlayerStates` is non-empty, zero floor clearing
       `TimeOfNewCombatAction`, and `UpdateThreatDelta` surge accumulation), with full write-free preflight and
       `after_partial_writes` guard. Existing opt-in `ThreatModelNoOp` remains supported when installed.
  - **`crates/ow-combat/src/links34_tail.rs`:**
    1. `OTHER_BALANCE`: `BaseBalanceDefinition.GetDisplayNameAtGrade(GradeIndex)` dispatches across all 8 census
       subclasses (`InteractiveObjectBalanceDefinition` grade display name with `DefaultDisplayName` fallback;
       `VehicleBalanceDefinition` grade display name or `""`; `InventoryBalanceDefinition`, `WeaponBalanceDefinition`,
       `MissionWeaponBalanceDefinition`, `ItemBalanceDefinition`, `ClassModBalanceDefinition`, and base
       `BaseBalanceDefinition` pure-virtual log + `""`; unknown subclasses outside the 8 keep `NotRead`), and also
       binds `InteractiveObjectBalanceDefinition.GetDisplayNameAtGrade` and
       `VehicleBalanceDefinition.GetDisplayNameAtGrade`.
    2. `NAME_FIXUP`: `AIPawnBalanceDefinition.GetDisplayNameAtGrade` at playthrough `>= 2` queries
       `WillowGlobals.PlayThroughBasedBalanceModifiers[2].NewAIPawnNamesForThisPlayThrough`, caches case-insensitive
       `PathName()` matches into `FixupAIPawnNameIndex` / `HasLookedUpFixupIndex` (wrapped in `after_partial_writes`),
       returns non-empty fixup `DisplayName`, and falls through to `PlayThroughs[clamped].DisplayName` otherwise.
    3. `KILL_BOOKKEEPING` (Approved Hub Ruling R2): `WillowPlayerController.NotifyKilledEnemy(EnemyName)` executes
       Stage 1 (active action skill -> `STAT_PLAYER_KILLS_ACTION_SKILL` + `AUT_ActionSkillKill` scan), Stage 2
       (`RecentKillHistory` prepend + 25-entry cap + `CurrKillingSpree` against strict `< MaxTimeBetweenSpreeKills` +
       `STAT_PLAYER_KILLS_HIGHEST_SPREE` high-water mark), and Stage 3 (`AUT_SpeedyKills` `Count-EnemyName` timed
       multi-kill scan), routing `ClientUnlockAchievement` through `HeadlessPresentation` (or refusing write-free with
       `Missing::NotPorted` when disabled and an achievement unlocks) and refusing write-free with `Missing::NotPorted`
       (`PLAYER_STATS_STORAGE`) if `PlayerStats` does not declare `StatProperties`.
  - **`crates/ow-combat/src/hit/opinion.rs`:**
    1. `Value::Class(Some(_))` passed as `Other` resolves `B = None` -> `OPINION_Neutral` (`IsFriendly == false`).
    2. `other_allegiance` resolves `Allegiance` for all `Engine.Pawn` subclasses (including non-`WillowPawn` vehicles
       and weapon pawns), `WillowGame.WillowInteractiveObject`, and `WillowGame.WillowProjectile`, follows
       `Engine.ActorComponent.Owner` to an `ITargetable` owner (with cycle/depth guard), returns `Some(other)` for
       `Engine.PawnAllegiance`, and returns `Ok(None)` (`OPINION_Neutral`) for all other classes.
    3. Also binds `WillowGame.WillowInteractiveObject.GetOpinion` and `WillowGame.WillowProjectile.GetOpinion` in Off.
  - **`crates/ow-combat/src/pawn_interface.rs` & `pawn_interface/read_only.rs`:**
    1. `willow_ai_pawn_answer` and `willow_ai_pawn_read_only` add a per-class reentrancy guard keyed by `pawn` across
       any interface, run `Pawn`'s rule first, and only when that declines and the asked class is exact
       `WillowGame.IPlayerMaster`, read `WillowAIPawn.PlayerMaster` (`UNVERIFIED (fitted)`) and forward through
       `QueryInterface`.
  - **Pre-Sol skipped-decode, residency, stub, and method-lookup hardening (Off only):**
    1. Guarded Off semantic property reads across `combat_music.rs`, `links34_tail.rs`, `hit/opinion.rs`,
       `pawn_interface.rs`, and `pawn_interface/read_only.rs` with `DefStore::is_skipped_or_inherited` -> write-free
       typed `NotYet::NotRead`.
    2. Strengthened residency and `is_a` helpers across `combat_music.rs`, `links34_tail.rs`, `pawn_interface.rs`, and
       `pawn_interface/read_only.rs` to reject undefined class stubs (`!layout.is_defined()`), and checked class
       ancestry before residency on `GRI` (`playthrough_index`, `display_playthrough`) and `Dialog` (`dialog_globals`).
    3. Used `Vm::find_loaded_method` fast path before `Vm::find_method` in `links34_tail.rs::resolve_action_skill` (with
       `Vm::check_call` under `outer_entry = marks(vm)` tracking `vm.class_code_loads()`) and `hit/opinion.rs::call_virtual`.
- **Verification:** Automated synthetic unit tests across `combat_music_tests.rs`, `links34_tail_tests.rs`,
  `opinion_tests.rs`, `pawn_interface/tests.rs`, `pawn_interface/read_only_tests.rs`, and the downstream plain-`Pawn`
  expectation in `crates/ow-skills/src/action_skill/special_move_tests.rs`; `cargo build --workspace` (0 warnings),
  `cargo test --workspace`, `tests/crate_edges_test.py` (19/19), `tools/decisions_index.py --check --baseline origin/main`,
  and `tools/leak_gate.py --range origin/main..HEAD`. CTest and `tools/verify_packages.py` not run (Rust-only change).
  Visual validation N/A. `--slice-gate` and real-game session not run; all rules remain **UNVERIFIED** in the running
  game until checked with a dedicated bl-sdk session.
- **Reversibility:** Self-contained in four `crates/ow-combat` modules, their unit tests, one downstream test
  expectation in `crates/ow-skills/src/action_skill/special_move_tests.rs`, and this decision file; cleanly revertible.
