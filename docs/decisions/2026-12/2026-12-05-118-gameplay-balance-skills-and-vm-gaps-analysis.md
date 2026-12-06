## 2026-12-05: Gameplay, balance, skills, and VM native gaps analysis

AI-assisted (Antigravity). Clean-room native analysis (decision `2026-12-05-118`, lane
`ANALYST-GAMEPLAY-BALANCE-SKILLS-AND-VM-GAPS`) documenting native and script behavior for the 13 listed
`NotYet::not_read` stops (plus confirming load-free residency at `default_physics.rs:105` and documenting the shared
`WeaponTypeAttributeValueResolver` caller of `manufacturer.rs:37`) across `ow-attr`, `ow-balance`, `ow-combat`,
`ow-mission`, `ow-skills`, and `ow-vm` on `origin/main` (`67c36a1af`), recorded in
[NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md](../../verification/NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md). This
branch is docs-only: analysis is complete for the 13 listed stops, while the corresponding runtime `NotYet::not_read`
refusals remain present on `main` until follow-up implementer PRs land, and other stops outside this list stay tracked
separately (`ow-balance`'s Off playthrough modifier has since landed on `main` in `#872` while `ParityMode::Reference`
remains untouched).

### Summary of findings (all UNVERIFIED in the running game)

1. **`ow-attr` value resolvers (`manufacturer.rs:37`, shared by `weapon_type.rs:31`; `player_skill.rs:34`):**
   - `ManufacturerAttributeValueResolver` evaluates `ValueIfNotMatched` first (and saves that fallback result), checks
     whether the context is a `WillowInventory`, and invokes virtual `GetManufacturer()` (the abstract base triggers a
     pure-virtual fatal error and yields no manufacturer; `WillowWeapon` and `WillowItem` return
     `DefinitionData.ManufacturerDefinition`). Non-`WillowInventory` contexts, null manufacturers, and misses all return
     the saved `ValueIfNotMatched` value. `WeaponTypeAttributeValueResolver` likewise evaluates `ValueIfNotMatched` first,
     checks whether the context is a `WillowWeapon`, reads `DefinitionData.WeaponTypeDefinition.WeaponType`, and returns
     the saved `ValueIfNotMatched` value on non-`WillowWeapon` contexts, null type definitions, or misses. Recommended
     `ParityMode::Off` behavior evaluates `ValueIfNotMatched` once before matching and returns that saved value on a miss
     so RNG draw counts match when fallback data is randomized.
   - `PlayerSkillAttributeValueResolver` checks whether the context is a `WillowPlayerController` with a skill tree,
     queries `PlayerSkillTree.GetSkillState` for `AssociatedSkill`, and returns the resulting skill grade (stored in
     `PlayerSkillTreeSkillData.Grade`) as a float, or `0.0` on a miss. `GetSkillState` hashes `AssociatedSkill`
     straight into `SkillDefinitionToIndex` with no null special case, so an absent `AssociatedSkill` misses and
     returns `0.0`.
2. **`ow-balance` caps, XP curve, and DLC region stage (`cap.rs:73`, `curve.rs:52`, `stage.rs:200`):**
   - UVHM item stage cap calls `cap = GetMaxExpLevel(local_pc)` (`clamp(50 + sum(owned DLC LevelCapIncrease), 50, 80)`).
     Only when `cap == 80` (all three level-cap packs) does it add `min(OverpowerLevelModifier, 10)` (when non-negative);
     every partial pack subset (`50`, `58`, `61`, `69`, `72`) returns `cap` directly with zero Overpower bonus.
   - `WillowPlayerController.GetExpPointsRequiredForLevel` evaluates positive requested levels (including level `1`) on a
     **warm** call (writing the requested level to global slot `0` and evaluating the full
     `GlobalsDefinition.ExpPointsRequiredForLevel` initialization data against `WorldInfo`), truncates toward zero to a
     32-bit signed integer, and subtracts cached level-1 (clamping `< 0` to `0`) only when cached level-1 is greater than
     `0`. On a **cold or dirty** call, it refreshes the cached level-1 baseline first (writing `1.0` to global slot `0`
     and evaluating level `1`), and for requested levels above `1` proceeds to evaluate the requested level; behavior for
     non-positive requests (`level <= 0`, cold or warm), whether a cold call specifically requesting level `1` performs a
     second evaluation or reuses the freshly cached baseline, and full dirty-flag triggers beyond globals reloads remain
     open/`UNVERIFIED`.
   - `WillowRegionDefinition.GetRegionGameStage` (outside UVHM) clamps the 0-based playthrough index against
     `GlobalsDefinition.RegionBalanceData.Num() - 1`, then reads `region.DlcExpansion.RegionBalanceData` (identical
     `Array<PlayThroughData>` layout) when `DlcExpansion != None`, bounds-checks the chosen table, and scans
     `BalanceDefinitions` identically to base-game regions.
3. **`ow-combat` physics and starting values (`default_physics.rs:105, 142, 219, 230`, `starting_values.rs:196`):**
   - `default_physics.rs:105` is confirmed load-free (reclassify from `NotRead` to `LayerAbsent("ow-defs")`).
   - Complete 5-class `WillowPawn` census: `WillowPawn` and `WillowPlayerPawn` return `archetype.Physics` when `ObjectArchetype`
     is a `Pawn` with `Physics != PHYS_None`, else `PHYS_Falling`; `WillowAIPawn`, `WillowAICranePawn`, and
     `DeployableTurretActor` all share the existing `WillowAIPawn` rule.
   - `WillowPawn.SetDefaultPhysics` casts `ObjectArchetype` to `Pawn` and returns immediately as an exact no-op when null
     or not a `Pawn`.
   - `Actor.SetCollision` is an exact no-op when all three requested flags match; otherwise updates `bCollideActors`,
     `bBlockActors`, and `bIgnoreEncroachers`, fires `CollisionChanged`, and marks `bNetDirty` true. Disabling
     `bCollideActors` drains `Touching` and delivers `UnTouch` to both the initiating actor and touching neighbors and
     clears cached collision state on attached collidable `PrimitiveComponent`s before storing the new flags
     (one-sided/null `Touching` entries and Kismet touch events remain open/`UNVERIFIED`), then refreshes attached
     components on live non-CDO actors after storing the flags and before `CollisionChanged` (scoping any headless no-op
     strictly to physics-scene work, not world/actor component teardown or refresh); enabling `bCollideActors` runs the
     spatial overlap query (`LayerAbsent("spatial collision")` when headless).
   - `AttributeStartingValuesNew` is pure UnrealScript (`WillowPawn.GetAttributeStartingValuesFromCharacterClass`): each
     `WillowCharacterClassDefinition.AttributeCategory` holds a `Category` string (ignored at runtime) and an `Attributes`
     array of `AttributeBaseValueData`, walked per class in parent-first order right after `AttributeStartingValues`.
4. **`ow-mission` (`side_missions.rs:138`) and `ow-skills` (`manager.rs:126`):**
   - Complete 9-UPK census shows `WillowPendingLevelPlayerController` is the sole subclass of `WillowPlayerController`; it
     is pure UnrealScript with zero overrides of `GetCurrentPlaythrough`, so removing the `class != base` `NotRead` is safe.
   - `SkillEffectManager.DeactivateAllSkillsForInstigator` walks `ActiveSkills` with a live index and calls
     `Skill.Deactivate` (resolved name `"Deactivate"`, zero arguments) on each non-null skill whose `SkillInstigator`
     equals the argument (including when both are absent).
5. **`ow-vm` string-to-float and local delegates (`convert.rs:174`, `delegate.rs:183`):**
   - String-to-float calls `MSVCR100.DLL::_wtof` (VS2010 CRT), which does not parse C99 hex floats or `inf`/`nan`:
     a zero-x-prefixed hex-float string parses `"0"` and returns `0.0`. `ParityMode::Off` should parse decimal prefixes
     only (no `NotRead`); `ParityMode::Reference` can implement IEEE-754 hex float parsing or reclassify to `NotPorted`.
   - Opcode 66 decimal (`DelegateFunction`) keeps `ow-vm`'s decoded operand roles (`e.bytes[0]` local flag, `e.names[0]`
     delegate slot/property name, `e.refs[0]` declared fallback function reference), selects either the active frame's
     local delegate slot or the context object's instance delegate slot, and then follows one unified dispatch behavior:
     a bound live object invokes the stored function name on that object in its class and current state; a pending-kill
     bound object logs a warning, clears the stored slot in place, and falls through; an unbound delegate invokes its
     stored function name on the context object when non-empty, else logs a warning and skips arguments (when linked to a
     source delegate) or invokes the declared fallback function on the context object. `ParityMode::Off` can drop
     `delegate.rs:183`'s `NotRead` for live bound local delegates, align pending-kill clearing and unbound non-empty
     function-name dispatch, and invoke the declared fallback only when the delegate slot is known to have no source
     link — refusing or deferring unbound calls with unknown linkage metadata before evaluating arguments rather than
     silently falling back to `declared`.

### Verification

- Docs-only change; no Rust or C++ code changed, no `ROADMAP.md`, `THIRD_PARTY.md`, or `LICENSE` edits.
- All findings are `UNVERIFIED` in the running game (no live bl-sdk session granted); confirmation plan is recorded in
  `NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` section 7.
- Clean-room gates (`decisions_index.py --check`, `leak_gate.py`, `git diff --check`, `git merge-tree`, LF/BOM/prose
  hygiene, and `NATIVE_INDEX.md` 7-pipe check) verified on `HEAD`.
