# Native gameplay, balance, skills, and VM gaps (`ow-attr`, `ow-balance`, `ow-combat`, `ow-mission`, `ow-skills`, `ow-vm`) (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-GAMEPLAY-BALANCE-SKILLS-AND-VM-GAPS` (decision `2026-12-05-118`).
Read from `Borderlands2.exe` with headless Ghidra 12.1.4 (read-only), checked against the installed nine core cooked
packages with `tools/ghidra/class_layout.py` and `research/script_disasm.py`, and written in our own words; no
decompiler or disassembler output, pseudo-code, addresses, offsets, or listing structure is reproduced here. Raw analysis
notes stay under ignored `local/analysis/gameplay_balance_skills_vm/`. **Every binary-derived rule below is UNVERIFIED
in the running game** until confirmed with a live bl-sdk session.

This record documents native and script behavior for **the 13 listed `NotYet::not_read` stops** (plus confirms load-free
residency at `default_physics.rs:105`, and also covers the shared `WeaponTypeAttributeValueResolver` caller of
`manufacturer.rs:37`) across eleven Rust files on `origin/main` (`67c36a1af`):

- `crates/ow-attr/src/value_resolvers/manufacturer.rs:37` (and shared caller `weapon_type.rs:31`)
- `crates/ow-attr/src/value_resolvers/player_skill.rs:34`
- `crates/ow-balance/src/cap.rs:73`
- `crates/ow-balance/src/curve.rs:52`
- `crates/ow-balance/src/stage.rs:200`
- `crates/ow-combat/src/default_physics.rs:105, 142, 219, 230`
- `crates/ow-combat/src/starting_values.rs:196`
- `crates/ow-mission/src/side_missions.rs:138`
- `crates/ow-skills/src/action_skill/manager.rs:126`
- `crates/ow-vm/src/interp/convert.rs:174`
- `crates/ow-vm/src/interp/delegate.rs:183`

This branch is docs-only: analysis is complete for the 13 listed stops, while the corresponding runtime
`NotYet::not_read` refusals remain present on `main` until follow-up implementer PRs land. Other stops outside this list
stay tracked separately (for example, `ow-balance`'s Off playthrough modifier has since landed on `main` in `#872` while
`ParityMode::Reference` remains untouched).

All recommendations in sections 1-5 and section 6.2 apply to `ParityMode::Off` only, leaving `ParityMode::Reference` untouched; section 6.1 separately notes the `ParityMode::Reference` UCRT hex-float handling.

## Summary matrix (`origin/main` `67c36a1af`)

| `origin/main` site | Question / stop | Native or script finding (own words) | Recommended `ParityMode::Off` change | Confidence | Status |
|---|---|---|---|---|---|
| `crates/ow-attr/src/value_resolvers/manufacturer.rs:37` (shared by `weapon_type.rs:31`) | `ManufacturerAttributeValueResolver` (and `WeaponTypeAttributeValueResolver`) on a context without `DefinitionData` | `ManufacturerAttributeValueResolver` evaluates `ValueIfNotMatched` first, then checks whether the context is a `WillowInventory` and calls `GetManufacturer()` (the abstract base triggers a pure-virtual fatal error and yields no manufacturer; `WillowWeapon` and `WillowItem` return `DefinitionData.ManufacturerDefinition`). If the context is not a `WillowInventory`, `GetManufacturer()` yields nothing, or no `Manufacturers` entry matches the manufacturer's name, it returns the saved `ValueIfNotMatched` value. `WeaponTypeAttributeValueResolver` likewise evaluates `ValueIfNotMatched` first, checks whether the context is a `WillowWeapon`, reads `DefinitionData.WeaponTypeDefinition.WeaponType`, and returns the saved `ValueIfNotMatched` value on non-weapon contexts, missing type definitions, or table misses. | Evaluate `ValueIfNotMatched` once before checking the context class or table entries, then return `Ok(None)` from `definition_data_object` when the context is not a `WillowInventory` (manufacturer) or `WillowWeapon` (weapon type) or lacks `DefinitionData`, returning the saved fallback value on a miss and the matched entry's value on a hit. | high | UNVERIFIED |
| `crates/ow-attr/src/value_resolvers/player_skill.rs:34` | `PlayerSkillAttributeValueResolver` with `AssociatedSkill == None` | Checks whether the context is a `WillowPlayerController` with a non-null `PlayerSkillTree`; if so, queries `PlayerSkillTree.GetSkillState` for `AssociatedSkill` and returns the skill's `SkillGrade` as a float when found, else `0.0`. `GetSkillState` looks up `AssociatedSkill` directly in `SkillDefinitionToIndex` with no special `None` branch; a null key matches no entry, `GetSkillState` returns `false`, and the resolver returns `0.0`. | Replace `NotRead` on `AssociatedSkill == None` with `Ok(0.0)`. (Also note `GetSkillState` reads `PlayerSkillTreeSkillData.Grade` from the tree's `Skills` array.) | high | UNVERIFIED |
| `crates/ow-balance/src/cap.rs:73` | UVHM item stage cap with partial level-cap packs (`upgrades != LevelCapUpgrades::ALL`) | Outside UVHM (`CurrentPlaythrough != 2`) or without a local `WillowPlayerController` at `GamePlayers[0]`, returns `50`. In UVHM, computes `GetMaxExpLevel` as `50` plus the sum of owned DLC `LevelCapIncrease` values clamped to `[50, 80]` (missing packs contribute `0`). **Only when that cap equals `80`** (all three packs: `+11`, `+11`, `+8`) does it add `min(OverpowerLevelModifier, 10)` (when non-negative). For every partial subset (`50`, `58`, `61`, `69`, or `72`), it returns the cap directly with zero Overpower bonus. | Replace `NotRead` with: when `max_exp_level(upgrades)` is `80`, return `80 + min(op, 10)`; otherwise return `max_exp_level(upgrades)` with no Overpower bonus. | high | UNVERIFIED |
| `crates/ow-balance/src/curve.rs:52` | `ExpPointsRequiredForLevel` with constant, attribute, scale != 1, or no `InitializationDefinition` | On a **warm** call for a positive level (including level `1`), `WillowPlayerController.GetExpPointsRequiredForLevel` writes the requested level to global slot `0`, evaluates the full `GlobalsDefinition.ExpPointsRequiredForLevel` initialization data against `WorldInfo` (constant, attribute, formula/conditional, variance, scale, clamp, rounding), truncates toward zero to a 32-bit signed integer, and subtracts the cached level-1 baseline (clamping negatives to `0`) **only when cached level-1 is greater than `0`**. On a **cold or dirty** call, it refreshes the cached level-1 baseline first (writing `1.0` to global slot `0` and evaluating level `1`) and, for requested levels above `1`, runs the warm evaluation for the requested level; behavior for non-positive requests (`level <= 0`, cold or warm) and whether a cold call requesting level `1` runs a second evaluation or reuses the freshly cached baseline (plus full dirty-flag triggers beyond globals reloads) remain open/`UNVERIFIED`. | Drop the narrow `curve_definition` gate and evaluate the full `InitData` from `GlobalsDefinition.ExpPointsRequiredForLevel` through `ow_attr::AttributeSystem::evaluate_init` (with `WorldInfo` as context), evaluating positive levels (including level `1`) on warm calls, refreshing level `1` first on cold/dirty calls before evaluating levels above `1` (leaving cold `level == 1` reuse vs second evaluation and all non-positive `level <= 0` requests explicitly open/`UNVERIFIED`), and preserving the cached-level-1 greater-than-zero shift-and-clamp rule. | high | UNVERIFIED |
| `crates/ow-balance/src/stage.rs:200` | DLC expansion region game stage table (`DownloadableExpansionDefinition`) | Outside UVHM, `WillowRegionDefinition.GetRegionGameStage` (and `GetDefaultRegionGameStage`) clamps the 0-based playthrough index to `[0, GlobalsDefinition.RegionBalanceData.Num() - 1]` (even for DLC regions), then chooses `GlobalsDefinition.RegionBalanceData` if `DlcExpansion == None` or **`DlcExpansion.RegionBalanceData`** (`Array<PlayThroughData>`, identical layout) if `DlcExpansion != None`. Bounds-checks the clamped index against the chosen table (falling back to default stage 1 / awesome 1 if out of bounds), then scans that playthrough's `BalanceDefinitions` identically to base-game regions. | Replace `NotRead` by reading `RegionBalanceData` from `region.DlcExpansion` (refusing an unloaded expansion definition as `LayerAbsent("ow-defs")`), clamping against `GlobalsDefinition.RegionBalanceData.len()`, bounds-checking the chosen table, and running the shared scan. | high | UNVERIFIED |
| `crates/ow-combat/src/default_physics.rs:105` | Residency guard (`NOT_LOADED`) | Confirmed **load-free**: neither `WillowPawn.SetDefaultPhysics` nor `Actor.SetCollision` triggers package or object loading; all referenced objects are expected to be resident. | Reclassify from `NotYet::not_read` to `NotYet::layer_absent("ow-defs", ...)`. | high | UNVERIFIED |
| `crates/ow-combat/src/default_physics.rs:142` | `WillowPawn.GetDefaultPhysics` on non-`WillowAIPawn` | Complete 9-UPK 5-class `WillowPawn` census: `WillowPawn` and `WillowPlayerPawn` share one implementation (check `ObjectArchetype` as a `Pawn`; if present and its `Physics` is not `PHYS_None`, return it, else return `PHYS_Falling`); `WillowAIPawn`, `WillowAICranePawn`, and `DeployableTurretActor` all share the existing `WillowAIPawn` implementation. | Replace `NotRead` for non-`WillowAIPawn` with the archetype-physics fallback (`archetype.Physics` when non-`PHYS_None`, else `PHYS_Falling`). | high | UNVERIFIED |
| `crates/ow-combat/src/default_physics.rs:219` | `WillowPawn.SetDefaultPhysics` with missing / non-`Pawn` `ObjectArchetype` | `WillowPawn.SetDefaultPhysics` checks whether `ObjectArchetype` is a `Pawn` at entry; if missing or not a `Pawn`, it returns immediately as an **exact no-op** (writes nothing). | Replace `NotRead` with returning `Ok(())` (no-op) when no `Pawn` archetype is available. | high | UNVERIFIED |
| `crates/ow-combat/src/default_physics.rs:230` | `Actor.SetCollision` when any collision flag changes | Exact no-op when all three requested booleans match `bCollideActors`, `bBlockActors`, and `bIgnoreEncroachers`. When any flag changes, updates those three booleans, fires `CollisionChanged`, and marks `bNetDirty` true; toggling `bCollideActors` off drains `Touching` and delivers `UnTouch` callbacks to both the actor and touching neighbors before storing the new flags (one-sided/null `Touching` entries and Kismet touch events remain open/`UNVERIFIED`), toggling `bCollideActors` clears cached collidable-component state before storing the new flags and refreshes attached components on live non-CDO actors after storing the flags and before `CollisionChanged`, and toggling `bCollideActors` on runs the spatial overlap query after storing the flags. | Implement unchanged no-op, flag updates, collision-disable `Touching` drain + `UnTouch` notifications, pre-store cached component collision-state clear and post-store live attached-component refresh before `CollisionChanged` (scoping any headless no-op strictly to physics-scene work, not world/actor component teardown or refresh), `CollisionChanged`, and `bNetDirty = true` in Off; map enabling `bCollideActors` (spatial overlap query and physics re-registration) to `NotYet::layer_absent("spatial collision")` when no collision service is present. | high | UNVERIFIED |
| `crates/ow-combat/src/starting_values.rs:196` | `AttributeStartingValuesNew` starting-value categories layout | Pure UnrealScript (`WillowGame.WillowPawn.GetAttributeStartingValuesFromCharacterClass`; only `WillowCharacterClassDefinition` declares `AttributeStartingValuesNew` across all 9 UPKs). Each `AttributeCategory` element holds a `Category` string (ignored at runtime) and an `Attributes` array of `AttributeBaseValueData`. For each class in parent-first order, walks `AttributeStartingValues`, then walks each category's `Attributes` array and calls `AttributeInitializationDefinition.SetBaseValue` on every entry. | Replace `NotRead` by walking each category's `Attributes` array (`AttributeBaseValueData`: `Attribute`, `BaseValue`) right after `AttributeStartingValues` per class in parent-first order and preloading its definitions. | high | UNVERIFIED |
| `crates/ow-mission/src/side_missions.rs:138` | `MissionTracker.AllExpansionSideMissionsComplete` on `WillowPlayerController` subclass | Complete 9-UPK census: `WillowPendingLevelPlayerController` is the **only** subclass of `WillowPlayerController` in the game; it is pure UnrealScript (no native C++ class) with 7 script functions and **zero** overrides of `GetCurrentPlaythrough`. `AllExpansionSideMissionsComplete` invokes `WillowPlayerController`'s virtual `GetCurrentPlaythrough`, which every subclass inherits unchanged. | Remove the `if class != base` `NotRead` while keeping the `is_child_of(class, base)` type check. | high | UNVERIFIED |
| `crates/ow-skills/src/action_skill/manager.rs:126` | `SkillEffectManager.DeactivateAllSkillsForInstigator`: script function called on matching skills | Walks `ActiveSkills` from index 0 upward while re-reading the live array length and current slot on each step. For every non-null skill whose `SkillInstigator` matches the passed controller (including `None == None`), invokes the script function named **`Deactivate`** (`Skill.Deactivate()`) with zero arguments. | Replace `NotRead` by calling `Skill.Deactivate()` (zero arguments) in a live-index pass over `ActiveSkills`. | high | UNVERIFIED |
| `crates/ow-vm/src/interp/convert.rs:174` | String-to-float cast (`c_strtod`) on hexadecimal float strings | The VM's string-to-float primitive cast calls **`MSVCR100.DLL::_wtof`** (Visual Studio 2010 CRT, not modern UCRT). VS2010 `_wtof` does **not** parse C99 hexadecimal floats or `inf`/`nan`: on a C99 hex-float string starting with zero-x, it stops at `'x'`, parses `"0"`, and returns **`0.0`**. | In `ParityMode::Off`, parse decimal prefixes only (hex-prefixed strings yield `0.0`, no hex float or `inf`/`nan`), removing `NotRead`. In `ParityMode::Reference` (matching C++ `src/` under UCRT `strtod`), implement standard IEEE-754 hex-float parsing or reclassify to `NotYet::not_ported`. | high | UNVERIFIED |
| `crates/ow-vm/src/interp/delegate.rs:183` | Calling a bound delegate held in a local variable (`DelegateFunction`, opcode 66) | Opcode 66 (`DelegateFunction`) selects either the current frame's local delegate slot or the context object's instance delegate slot, then executes **one shared dispatch path** identical for local and instance delegates: a bound live object invokes the stored function name on that object in its class and current state; a pending-kill bound object logs a warning, clears the stored slot in place, and falls through; an unbound delegate invokes its stored function name on the context object when non-empty, else logs and skips arguments (when linked to a source delegate) or invokes the declared fallback function on the context object. | In `ParityMode::Off`, return `Ok(value)` from `local_delegate` (removing line 183's `NotRead`) so bound live local delegates share the instance-delegate dispatch path, align pending-kill slot clearing and unbound non-empty function-name dispatch, and invoke the declared fallback only when the delegate slot is known to have no source link — refusing or deferring unbound calls with unknown linkage metadata before evaluating arguments rather than silently falling back to `declared`. | high | UNVERIFIED |

---

## 1. Attribute value resolvers (`crates/ow-attr/src/value_resolvers/`)

### 1.1 `ManufacturerAttributeValueResolver` and `WeaponTypeAttributeValueResolver` (`manufacturer.rs:37`, shared by `weapon_type.rs:31`)

**Why `weapon_type.rs` is included:** `crates/ow-attr/src/value_resolvers/manufacturer.rs:29-45` defines the shared helper
`definition_data_object`, called by both `ManufacturerAttributeValueResolver` (`manufacturer.rs:84`) and
`WeaponTypeAttributeValueResolver` (`weapon_type.rs:31`). Both native resolvers were read from `Borderlands2.exe`.

- **`ManufacturerAttributeValueResolver` value getter** (UNVERIFIED in game):
  1. Evaluates `ValueIfNotMatched` first against `Context` — unconditionally, before checking `Context`'s class or table
     entries — and saves that fallback result.
  2. Checks whether `Context` is a `WillowInventory`.
  3. If it is, invokes the virtual method `WillowInventory.GetManufacturer()` on `Context`:
     - On the abstract `WillowInventory` base class itself: triggers a pure-virtual fatal error and yields no manufacturer.
     - On `WillowWeapon`: returns `DefinitionData.ManufacturerDefinition`.
     - On `WillowItem`: returns `DefinitionData.ManufacturerDefinition`.
  4. If the returned `ManufacturerDefinition` is present:
     - Uses the manufacturer object's name (or an uninitialized sentinel name if its object index is unset at `-1`).
     - Walks `Manufacturers` in index order, matching both name index and instance number against each entry's
       `AssociatedManufacturerName`.
     - On the first match, evaluates and returns that entry's `ValueIfMatched` against `Context`.
  5. Otherwise — when `Context` is null, when `Context` is **not** a `WillowInventory` (any context lacking `DefinitionData`),
     when `GetManufacturer()` yields nothing, or when no entry matches — returns the saved **`ValueIfNotMatched`** value.

- **`WeaponTypeAttributeValueResolver` value getter** (UNVERIFIED in game):
  1. Evaluates `ValueIfNotMatched` first against `Context` and saves that fallback result.
  2. Checks whether `Context` is a **`WillowWeapon`** (not any other `WillowInventory`).
  3. If `Context` is a `WillowWeapon` and its `DefinitionData.WeaponTypeDefinition` is present:
     - Reads `WeaponTypeDefinition.WeaponType` (a byte `EWeaponType`).
     - Walks `WeaponTypes` in index order; on the first entry whose `WeaponType` byte matches, evaluates and returns that
       entry's `ValueIfMatched` against `Context`.
  4. Otherwise — when `Context` is null, when `Context` is **not** a `WillowWeapon` (including a `WillowItem` or any non-item
     object lacking `DefinitionData`), when `WeaponTypeDefinition` is null, or when no entry matches — returns the
     saved **`ValueIfNotMatched`** value.

- **Recommended `ParityMode::Off` implementation:**
  - Evaluate `ValueIfNotMatched` once **before** checking the context class or matching entries, and save that evaluated
    value so randomized fallback data consumes the same RNG draws on a match as in the native game.
  - Replace the `NotRead` in `definition_data_object` (`manufacturer.rs:37`) by checking the expected base class
    (`WillowGame.WillowInventory` for `ManufacturerAttributeValueResolver`, `WillowGame.WillowWeapon` for
    `WeaponTypeAttributeValueResolver`) and returning `Ok(None)` whenever `Context` does not inherit from that class or
    lacks `DefinitionData`, returning the saved `ValueIfNotMatched` result on any miss and the matched entry's
    `ValueIfMatched` evaluation on a hit.

### 1.2 `PlayerSkillAttributeValueResolver` (`player_skill.rs:34`)

- **Native value getter** (UNVERIFIED in game):
  1. Checks whether `Context` is a `WillowPlayerController`.
  2. If it is and `Controller.PlayerSkillTree` is present:
     - Calls `PlayerSkillTree.GetSkillState` for `AssociatedSkill`, receiving a `PlayerSkillTree.SkillTreeSkillStateData`
       struct (fields `SkillDefinition`, `ParentBranchDefinition`, `TierNumber`, `SkillGrade`, `bIsUnlocked`).
     - Inside `PlayerSkillTree.GetSkillState`, `AssociatedSkill` is looked up directly in
       `PlayerSkillTree.SkillDefinitionToIndex` (a pointer-keyed hash map from skill definitions to indices) with **no
       special check for `AssociatedSkill == None`**. When `AssociatedSkill` is `None`, the null key matches no entry in
       the map, `GetSkillState` returns `false`, and the resolver falls through to `0.0`.
     - When `GetSkillState` returns `true`, `SkillState.SkillGrade` is populated from
       `PlayerSkillTree.Skills[index].Grade` (`PlayerSkillTreeSkillData.Grade`), and the resolver returns that grade as a
       float.
  3. Otherwise (context is not a `WillowPlayerController`, `PlayerSkillTree` is null, `AssociatedSkill` is `None`, or the
     skill is absent from the tree), returns **`0.0`**.

- **Recommended `ParityMode::Off` implementation:**
  - Replace the `NotRead` at `player_skill.rs:34` when `AssociatedSkill` is `None` with returning `Ok(0.0)` immediately
    (before querying `EngineQuery::PlayerSkill`).
  - Secondary accuracy note for future skill-tree wiring: `PlayerSkillAttributeValueResolver` reads the tree's stored
    `PlayerSkillTreeSkillData.Grade` (returned as `SkillTreeSkillStateData.SkillGrade`), not a live `Skill` actor's
    `Grade` attribute directly.

---

## 2. Balance, level caps, XP curve, and DLC region tables (`crates/ow-balance/`)

### 2.1 UVHM item stage cap with partial level-cap packs (`cap.rs:73`)

All four item-stage cap callers in `Borderlands2.exe` (item pool spawn, inventory balance spawn, mission reward roll, and
the shared loot stage helper) call one internal cap routine (UNVERIFIED in game):

1. Checks the world's `GameReplicationInfo` (`WillowGameReplicationInfo`):
   - If `CurrentPlaythrough != 2` (i.e. anything other than Playthrough 3 / UVHM), returns **`50`**.
2. In UVHM (`CurrentPlaythrough == 2`):
   - Looks up the first local player's `WillowPlayerController` from the engine's local-player list (`GamePlayers[0]`). If null, returns **`50`**.
   - Calls `cap = WillowPlayerController.GetMaxExpLevel()`, which computes
     `clamp(50 + sum(dlc.LevelCapIncrease for owned DLCs), 50, 80)` — each missing DLC pack contributes `0`.
   - **Exact branch on `cap`:**
     - **If `cap == 80`** (meaning all three level-cap packs are owned: `+11`, `+11`, `+8` = `+30`):
       reads `op = GRI.OverpowerLevelModifier`. If `op >= 0`, returns **`80 + min(op, 10)`**; otherwise returns **`80`**.
     - **If `cap != 80`** (every partial subset of level-cap packs: `50`, `58`, `61`, `69`, or `72`):
       **skips the Overpower check completely** and returns **`cap` directly** with zero Overpower bonus.

- **Recommended `ParityMode::Off` implementation (`crates/ow-balance/src/cap.rs:73`):**
  - Remove the `NotRead` for `upgrades != LevelCapUpgrades::ALL`.
  - Compute `cap = max_exp_level(upgrades).get()`.
  - If `cap == 80`, return `GameStage(80 + i32::from(op.get()).min(i32::from(OpLevel::MAX)))`; otherwise return
    `GameStage(cap)` directly (no Overpower bonus when `cap < 80`).

### 2.2 Experience curve `ExpPointsRequiredForLevel` (`curve.rs:52`)

`WillowPlayerController.GetExpPointsRequiredForLevel` delegates to an internal helper that evaluates the full
`GlobalsDefinition.ExpPointsRequiredForLevel` initialization data against `WorldInfo` (UNVERIFIED in game).

- **Cold or dirty path (when the cached level-1 baseline is uninitialized, marked dirty, or in editor):**
  1. Writes `1.0` into global attribute slot `0` (`ExperiencePointTestLevel`).
  2. Evaluates the full `GlobalsDefinition.ExpPointsRequiredForLevel` `AttributeInitializationData` with `WorldInfo` as
     context (supporting `BaseValueConstant`, `BaseValueAttribute`, `InitializationDefinition` formulas or conditionals,
     optional random variance, `BaseValueScaleConstant`, clamping, and rounding) and truncates the returned float toward
     zero to a 32-bit signed integer.
  3. Stores that truncated integer as the cached level-1 baseline and clears the dirty state; for requested levels above
     `1`, proceeds immediately through the warm path below for the requested level (leaving global attribute slot `0`
     holding the requested level afterward).
  - *Open / UNVERIFIED static detail:*
    - On a **cold** call specifically requesting level `1`, whether a second evaluation runs or the freshly cached baseline
      is reused (for deterministic formulas both yield the same integer result; randomized variance or custom resolvers
      could differ) remains open and `UNVERIFIED`.
    - For **non-positive requested levels (`level <= 0`: level `0` and negative levels)** — on both cold/dirty calls and
      warm calls, noting that `ow_balance::types::ExpLevel` accepts any `i32` — whether the game runs the warm evaluation
      with the non-positive level written to global slot `0` or treats `level <= 1` specially on a cold call was not
      separately confirmed and remains open and `UNVERIFIED`.
    - The complete set of triggers that mark the cache dirty beyond globals reloads also remains open and `UNVERIFIED`.

- **Warm path (once the cached level-1 baseline is populated and clean; positive requested levels including level `1`):**
  1. Writes the requested level — **including level `1`** — (converted to float) into global attribute slot `0`
     (`ExperiencePointTestLevel`).
  2. Evaluates the full `GlobalsDefinition.ExpPointsRequiredForLevel` `AttributeInitializationData` with `WorldInfo` as
     context and truncates the returned float toward zero to a 32-bit signed integer.
  3. Applies the baseline shift and clamp:
     - When the cached level-1 integer is strictly greater than `0`, subtracts it from the truncated result and clamps any
       negative difference up to `0`.
     - When the cached level-1 integer is `0` or negative, skips both subtraction and clamping and returns the truncated
       result unchanged.

- **Recommended `ParityMode::Off` implementation (`crates/ow-balance/src/curve.rs:52`):**
  - Replace `curve_definition`'s narrow shape check and `NotRead` with reading the full `InitData` of
    `GlobalsDefinition.ExpPointsRequiredForLevel` and evaluating it directly through
    `ow_attr::AttributeSystem::evaluate_init` with `WorldInfo` as context.
  - On warm calls for positive levels (including level `1`), evaluate the requested level; on cold or dirty calls, refresh
    the level-1 baseline first and then run the warm path for requested levels above `1`. Leave cold `level == 1` reuse vs
    second evaluation and all non-positive requests (`level <= 0`, cold or warm) explicitly noted as open/`UNVERIFIED`.
    Subtract and clamp to `0` only when the cached level-1 integer is greater than `0`.

### 2.3 DLC expansion region game stage table (`stage.rs:200`)

`WillowRegionDefinition.GetRegionGameStage` and `WillowRegionDefinition.GetDefaultRegionGameStage` share the exact same
table selection logic (UNVERIFIED in game):

1. In UVHM (`CurrentPlaythrough == 2`): sets the stage from the UVHM player/OP stage helper (clamped to
   `[50, item_stage_cap]`; already covered separately at `stage.rs:188`).
2. Outside UVHM:
   - Reads the 0-based `playthrough` index and clamps it to `[0, GlobalsDefinition.RegionBalanceData.Num() - 1]` — **note:**
     the clamp upper bound is always `GlobalsDefinition.RegionBalanceData.Num() - 1`, even when the region belongs to a
     DLC expansion.
   - Selects the balance table:
     - If `region.DlcExpansion == None`: selects `GlobalsDefinition.RegionBalanceData`.
     - If `region.DlcExpansion != None`: selects **`region.DlcExpansion.RegionBalanceData`** on
       `DownloadableExpansionDefinition`.
   - Layout check (`tools/ghidra/class_layout.py` on `WillowGame.DownloadableExpansionDefinition`):
     `DownloadableExpansionDefinition.RegionBalanceData` is `ArrayProperty` of `GlobalsDefinition.PlayThroughData` — the
     exact same struct type and field layout as `GlobalsDefinition.RegionBalanceData`.
   - Bounds-checks `0 <= idx < selected_table.Num()` (returning false / default stage `1`, awesome level `1` if the
     clamped index is out of bounds for the selected table).
   - Scans `selected_table[idx].BalanceDefinitions` in order for the entry referencing `region`, then applies the exact
     same stored-stage, `MissionOverrides`, boost, and player-level clamping rules already implemented for base-game regions.

- **Recommended `ParityMode::Off` implementation (`crates/ow-balance/src/stage.rs:200`):**
  - Remove the `NotRead` on non-null `DlcExpansion`.
  - When `region.DlcExpansion` is `Some(expansion)`:
    - Refuse with `NotYet::layer_absent("ow-defs", ...)` if `expansion` is not loaded (or load via `defs` per caller policy).
    - Clamp the playthrough index using `GlobalsDefinition.RegionBalanceData.len()` (matching native).
    - Read `expansion.RegionBalanceData`; if `idx >= dlc_rows.len()`, return `Ok(RegionStage::DEFAULT)`; otherwise scan
      `dlc_rows[idx].BalanceDefinitions` with the existing code.

---

## 3. Combat physics and character-class starting values (`crates/ow-combat/`)

### 3.1 `WillowPawn.SetDefaultPhysics`, `GetDefaultPhysics`, and `Actor.SetCollision` (`default_physics.rs:105, 142, 219, 230`)

Four sites in `crates/ow-combat/src/default_physics.rs` were investigated (all UNVERIFIED in game):

1. **Residency guard (`default_physics.rs:105`, `NOT_LOADED`):**
   - Confirmed **load-free**: neither `WillowPawn.SetDefaultPhysics`, `WillowPawn.GetDefaultPhysics`,
     `WillowAIPawn.GetDefaultPhysics`, nor `Actor.SetCollision` triggers package or object loading. Every object
     referenced (`ObjectArchetype`, `AIClass`, `MyWillowMind`, `WillowNav`, `BodyClass`, `ShieldArmor` manager/pool) is
     assumed resident.
   - **Recommended Off action:** reclassify `default_physics.rs:105` from `NotYet::not_read` to
     `NotYet::layer_absent("ow-defs", ...)` so it is tracked as a residency/loader guard rather than an unread native rule.

2. **`GetDefaultPhysics` on non-`WillowAIPawn` (`default_physics.rs:142`):**
   - Complete 9-core-UPK subclass census of `WillowPawn` shows exactly **five** classes in the entire game:
     - `WillowGame.WillowPawn`
     - `WillowGame.WillowPlayerPawn` (direct child of `WillowPawn`)
     - `WillowGame.WillowAIPawn` (direct child of `WillowPawn`)
     - `WillowGame.WillowAICranePawn` (child of `WillowAIPawn`)
     - `WillowGame.DeployableTurretActor` (child of `WillowAIPawn`)
   - Native virtual implementations of `GetDefaultPhysics` across all five classes:
     - **`WillowPawn` and `WillowPlayerPawn`** share one implementation:
       1. Casts `this.ObjectArchetype` to `Engine.Pawn`.
       2. If non-null and `archetype.Physics != PHYS_None` (enum value `0`), returns `archetype.Physics`.
       3. Otherwise returns **`PHYS_Falling`** (enum value `2`).
     - **`WillowAIPawn`, `WillowAICranePawn`, and `DeployableTurretActor`** all share the exact same `WillowAIPawn`
       implementation already ported in `default_physics.rs:144-166`.
   - **Recommended Off action:** replace `default_physics.rs:142`'s `NotRead` for non-`WillowAIPawn` pawns with the
     archetype-physics rule (`archetype.Physics` if non-`PHYS_None`, else `PHYS_Falling`).

3. **Missing / non-`Pawn` `ObjectArchetype` (`default_physics.rs:219`, `NO_ARCHETYPE`):**
   - At entry, `WillowPawn.SetDefaultPhysics` checks whether `ObjectArchetype` is a `Pawn`.
   - If it is missing or not a `Pawn`, `SetDefaultPhysics` **returns immediately as an exact no-op** — writing neither
     `Physics`, `bCollideWorld`, nor any collision flags, and calling neither `SetPhysics` nor `SetCollision`.
   - Context note: in UE3, actors spawned without an explicit template receive their class's default object
     (`Default__<Class>`) as `ObjectArchetype`; the null/non-`Pawn` path only triggers if `ObjectArchetype` is unset or
     points to a non-`Pawn` object.
   - **Recommended Off action:** replace `default_physics.rs:219`'s `NotRead` with returning `Ok(())` (exact no-op) when
     `archetype_of(vm, pawn)` is `None` or not a `Pawn`.

4. **`Actor.SetCollision` (`default_physics.rs:230`):**
   - **Inputs:** three requested booleans (`bCollideActors`, `bBlockActors`, `bIgnoreEncroachers`), together with the
     actor's current collision flags, `Touching` list, attached primitive components, and lifecycle flags (`bDeleteMe`,
     pending-kill state, class-default-object status).
   - **Observable results:**
     - **No-op when unchanged:** if all three requested booleans already equal the actor's current `bCollideActors`,
       `bBlockActors`, and `bIgnoreEncroachers`, no properties are modified, no components are updated, and no callbacks
       run.
     - **Updated state when any flag changes:** `bCollideActors`, `bBlockActors`, and `bIgnoreEncroachers` take the
       requested values, and `bNetDirty` becomes `true`.
   - **Side effects and observable ordering constraints:**
     - **Disabling actor collision (`bCollideActors` true -> false):** untouch cleanup happens *before* the updated
       collision flags are written to the actor. The actor's `Touching` list is cleared, the actor is removed from each
       touching neighbor's `Touching` list, and `UnTouch` callbacks are delivered to **both** the initiating actor and each
       touching neighbor. (This differs from `DestroyActor` in `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md`, which
       suppresses the destroyed actor's own `UnTouch` and skips non-reciprocal entries.) Exact handling of one-sided /
       non-reciprocal `Touching` entries (where a neighbor's `Touching` list does not contain the initiating actor), null
       `Touching` entries, probe-disabled state frames, and `SeqEvent_Touch` Kismet callbacks during `SetCollision` was not
       separately verified and remains **open / `UNVERIFIED`**.
     - **Component collision teardown and refresh (`bCollideActors` changed):** cached collision state on attached
       collidable `PrimitiveComponent`s is cleared before the new flags are stored; after the flags are stored, live actors
       (neither `bDeleteMe`, pending kill, nor a class default object) refresh their attached components.
     - **Enabling actor collision (`bCollideActors` false -> true):** after the new flags are stored and live components
       are refreshed, the spatial collision-hash overlap query runs to register overlapping actors in `Touching` and
       deliver touch/untouch notifications.
     - **Notification and replication:** the actor's `CollisionChanged` script callback runs after the collision flags are
       written and any enable/disable collision work completes, and `bNetDirty` is set to `true`.
   - **Recommended Off action (`default_physics.rs:230`):**
     - Remove `NotRead` and bind/invoke `Actor.SetCollision`:
       - When `bCollideActors` does not change (only `bBlockActors` and/or `bIgnoreEncroachers` change): write the flags,
         dispatch `CollisionChanged`, and set `bNetDirty` to true (zero spatial queries needed).
       - When `bCollideActors` transitions from enabled to disabled:
         - *Write-free preflight first:* before draining `Touching`, delivering `UnTouch`, or storing the new collision
           flags (matching the write-free preflight in `crates/ow-combat/src/bleed_natives.rs:702`), verify that any
           required world/actor-layer component collision-state teardown and live attached-component refresh operations
           are available; if any required world-layer operation is unavailable, refuse write-free with
           `NotYet::not_ported` / `LayerAbsent` so collision is never left partially disabled and
           `CollisionChanged`/`bNetDirty` are never skipped after partial writes.
         - *Before storing the new flags:* drain `Touching`, deliver `UnTouch` to both the initiating actor and each
           touching neighbor (keeping one-sided/Kismet edge behavior marked `UNVERIFIED`), and clear cached collision
           state on attached collidable `PrimitiveComponent`s.
         - *Store the flags and refresh components:* write the new `bCollideActors`, `bBlockActors`, and
           `bIgnoreEncroachers` flags, then refresh live attached components for live actors (neither `bDeleteMe`,
           pending kill, nor a class default object) *before* dispatching `CollisionChanged` and setting `bNetDirty` to
           true.
         - *Headless scope:* scope any headless no-op strictly to work that requires the physics scene, not to component
           collision-state teardown or live-component refresh in the world/actor layer.
       - When `bCollideActors` transitions from disabled to enabled and no spatial collision hash service is present:
         refuse with `NotYet::layer_absent("spatial collision", ...)` (not `NotRead`), or run the spatial overlap query
         when the collision service is active.

### 3.2 `AttributeStartingValuesNew` categories layout (`starting_values.rs:196`)

This rule is **pure UnrealScript**, read directly from `WillowGame.upk` via `research/script_disasm.py` and verified by
a full 9-UPK property census (UNVERIFIED in live game execution):

- **Property census:** Across all nine core packages, **`WillowGame.WillowCharacterClassDefinition`** is the only class
  declaring `AttributeStartingValuesNew` (inherited by `PlayerClassDefinition` and `AIClassDefinition`).
- **Struct layout (`tools/ghidra/class_layout.py`):**
  - `WillowCharacterClassDefinition.AttributeStartingValuesNew`: `ArrayProperty` of
    `WillowCharacterClassDefinition.AttributeCategory`.
  - `WillowCharacterClassDefinition.AttributeCategory`:
    - `Category`: `StrProperty` (editor/organizational label; **ignored at runtime**)
    - `Attributes`: `ArrayProperty` of `Engine.AttributeInitializationDefinition.AttributeBaseValueData` (the exact same
      struct holding `Attribute` (`AttributeDefinition`) and `BaseValue` (`AttributeInitializationData`) used by
      `AttributeStartingValues`).
- **Behavioral contract (`WillowPawn.GetAttributeStartingValuesFromCharacterClass`):**
  - **Inputs:** the target pawn, a `WillowCharacterClassDefinition` (with its optional `AttributeParentClass` ancestry
    chain), and the pawn's `Controller`.
  - **Observable results:** when the character-class definition is absent, the call is a no-op. Otherwise, every
    `AttributeBaseValueData` entry across the class ancestry — from both `AttributeStartingValues` and each category's
    `Attributes` list in `AttributeStartingValuesNew` (with `AttributeCategory.Category` labels ignored) — sets the base
    value of its `Attribute` from its `BaseValue` initialization data using the pawn as both target and context, and each
    class's `DesignerFlagStartingValues` are applied against the pawn's `Controller`.
  - **Side effects and observable ordering constraints:**
    - Ancestor definitions apply **parent-first**, so a child class's entries override a parent class's entries for the
      same attribute.
    - Within each character-class definition, all entries of `AttributeStartingValues` apply **before** that class's
      categorized `AttributeStartingValuesNew` entries (preserving category order and per-category entry order), followed
      by that class's `DesignerFlagStartingValues`.

- **Recommended `ParityMode::Off` implementation (`crates/ow-combat/src/starting_values.rs:196`):**
  - Remove the non-empty `NotRead` stop at `starting_values.rs:196`.
  - In Step 3 (walking `chain.iter().rev()`, parent-first), right after extending `found` with `entries(vm, c)`
    (`AttributeStartingValues`), also walk each `AttributeCategory` struct in `c.AttributeStartingValuesNew`, read its
    `Attributes` array, and extract `(Attribute, BaseValue)` with the same helper used for `AttributeStartingValues` so
    all referenced attributes, definitions, and resolvers enter the preload closure.

---

## 4. Mission tracker subclass check (`crates/ow-mission/src/side_missions.rs:138`)

- **Complete 9-UPK subclass census of `WillowPlayerController`:**
  - Across all nine core packages, there is **exactly one** subclass of `WillowGame.WillowPlayerController`:
    **`WillowGame.WillowPendingLevelPlayerController`**.
- **Native and script verification** (UNVERIFIED in game):
  - `WillowPendingLevelPlayerController` has **no native C++ class** in `Borderlands2.exe` (pure UnrealScript subclass), so
    it inherits `WillowPlayerController`'s native virtual methods unmodified, including `GetCurrentPlaythrough`.
  - Its `WillowGame.upk` export children contain only seven UnrealScript functions, with **zero** overrides of
    `GetCurrentPlaythrough`.
  - Therefore no subclass of `WillowPlayerController` anywhere in Borderlands 2 overrides `GetCurrentPlaythrough` as
    called by `MissionTracker.AllExpansionSideMissionsComplete`.

- **Recommended `ParityMode::Off` implementation (`crates/ow-mission/src/side_missions.rs:138`):**
  - Remove the `if class != base` `NotRead` guard at `side_missions.rs:138` while retaining `is_child_of(class, base)` so
    `WillowPlayerController` and `WillowPendingLevelPlayerController` (and any script-only subclass) both use the shared
    `WillowPlayerController` playthrough query.

---

## 5. Skill effect manager (`crates/ow-skills/src/action_skill/manager.rs:126`)

- **`SkillEffectManager.DeactivateAllSkillsForInstigator`** (UNVERIFIED in game):
  - Iterates over `ActiveSkills` from index `0` upward using a live index, re-checking the current array length and reading
    the current entry at each step rather than taking an upfront snapshot of the array.
  - For each non-null skill entry whose `SkillInstigator` equals the passed controller (including when both are `None`):
    - Looks up the script function named **`Deactivate`** on that skill (resolving the previously unread global name noted
      in `NATIVE_SKILL_MANAGER.md`).
    - Invokes **`Skill.Deactivate()`** with zero arguments.
  - Behavioral consequence of live indexing: if a skill's `Deactivate` synchronously compacts `ActiveSkills` by removing
    its own entry, the following entry shifts into the current slot and advancing the index skips it on that pass; if
    `Deactivate` does not remove synchronously, live indexing visits the same entries as a snapshot.

- **Recommended `ParityMode::Off` implementation (`crates/ow-skills/src/action_skill/manager.rs:126`):**
  - Replace `NotRead` at `manager.rs:126` with a live-index traversal over `ActiveSkills` that re-checks the current length
    on each step, matches `SkillInstigator` against the passed controller, and invokes `Skill.Deactivate()` with zero
    arguments.

---

## 6. VM string-to-float cast and local delegate calls (`crates/ow-vm/src/interp/`)

### 6.1 String-to-float cast on hexadecimal floats (`convert.rs:174`)

- **Native string-to-float cast** (`EX_PrimitiveCast`, `CST_StringToFloat`) (UNVERIFIED in game):
  - Calls **`MSVCR100.DLL::_wtof`** directly on the string's wide-character buffer (the game is linked against Visual Studio
    2010's `MSVCR100.DLL`, **not** modern Windows UCRT).
  - Visual Studio 2010 `MSVCR100.DLL::_wtof` implements pre-C99 floating-point parsing: it recognizes optional leading
    whitespace, optional `+`/`-`, decimal digits, decimal point, and `e`/`E` exponent — and does **not** recognize C99
    hexadecimal floats (zero-x prefix with `p`/`P` binary exponent) or `inf`/`infinity`/`nan`.
  - Consequently, on a C99 hexadecimal float string starting with zero-x, `MSVCR100.DLL::_wtof` parses the leading `"0"`,
    stops at `'x'`, and returns **`0.0`**. (Similarly, `"inf"` and `"nan"` return `0.0` in the game, whereas C++ `src/`
    built with modern UCRT `strtod` parses `inf`, `nan`, and hex floats.)

- **Recommended implementation (`crates/ow-vm/src/interp/convert.rs:174`):**
  - **`ParityMode::Off` (game behavior):** parse decimal floating-point prefixes only (matching `MSVCR100.DLL::_wtof`),
    returning `0.0` for hex-prefixed strings (and `"inf"`/`"nan"`) with no `NotRead`.
  - **`ParityMode::Reference` (matching C++ `src/` compiled against UCRT `strtod`):** either implement standard IEEE-754
    hexadecimal float parsing or reclassify the refusal from `NotYet::not_read` to `NotYet::not_ported`
    (the native game rule is now known; only UCRT-reference parity remains).

### 6.2 Calling a bound delegate held in a local variable (`delegate.rs:183`)

- **Native `DelegateFunction` behavior (opcode 66 decimal)** (UNVERIFIED in game):
  - **Storage selection:** In the tracked interpreter (`crates/ow-vm/src/interp/delegate.rs:98-129, 321-324`), a decoded
    `DelegateFunction` expression carries a one-byte local-vs-instance flag (`e.bytes[0]`), the delegate property or local
    variable name (`e.names[0]`), and the declared fallback function reference (`e.refs[0]`). (The raw on-disk bytecode
    operand mapping is already owned by `ow-script` / `ow-vm` and is not altered here.) When the local flag is non-zero,
    the VM reads and mutates the delegate slot stored in the active frame's local variables; when the flag is zero, it uses
    the instance property slot on the current context object. A delegate slot holds a bound object reference and a function
    name. **Key finding:** once the slot is selected, local delegates and instance-property delegates share one single
    dispatch behavior, with no separate path for local delegates.
  - **Bound-object dispatch and pending-kill mutation order:**
    - When the stored delegate has a bound object that is still live (not pending kill), the VM resolves the delegate's
      function name on that bound object's class and current state and invokes it with the bound object as receiver.
    - When the stored delegate has a bound object that is pending kill, the VM logs a pending-kill delegate warning, clears
      the stored delegate slot in place (resetting both its bound object and its function name, mutating the local variable
      or instance property), and then falls through to the unbound rules below.
  - **Unbound dispatch and warning conditions** (either originally unbound, or after pending-kill clearing above):
    - If the delegate still carries a non-empty function name, the VM resolves and invokes that function on the current
      context object.
    - If the delegate has no function name and its delegate property links to a source delegate, the VM logs an
      unbound-delegate warning, skips the call's argument expressions without invoking any function, and leaves the call's
      result at its zero/default value.
    - Otherwise (no function name and no source-delegate link), the VM resolves and invokes the declared fallback function
      on the current context object.

- **Recommended `ParityMode::Off` implementation (`crates/ow-vm/src/interp/delegate.rs:183`):**
  - Keep the existing decoded operand roles (`e.bytes[0]` local flag, `e.names[0]` delegate slot/property name, `e.refs[0]`
    declared fallback function reference) unchanged, and remove the `if bound(vm, &value).is_some()` `NotRead` guard at
    `delegate.rs:182-188` so `local_delegate` returns `Ok(value)` in `ParityMode::Off`. `call()` then dispatches a live
    bound local delegate through the exact same bound-delegate path already used for instance delegate properties
    (resolving the delegate's function name on the bound object's class in its current state and invoking it on that
    object).
  - Keep `ParityMode::Reference` returning `Ok(Value::None)` (reproducing the C++ reference interpreter).
  - Additional edge details required for full alignment when touching `delegate.rs`:
    1. **Pending-kill / destroyed bound object:** clear the stored local or instance delegate slot to unbound and fall
       through to the unbound rules below.
    2. **Unbound with non-empty function name (`Object == None`, `FunctionName != ""`):** dispatch that function name on
       the current context object rather than falling back to the declared fallback function.
    3. **Source-linked unbound delegate (`FunctionName == ""`, referencing `crates/ow-vm/src/interp/delegate.rs:114`):**
       native behavior logs an unbound-delegate warning, **skips evaluating the call's argument expressions** (so
       argument side effects do not run), and returns the zero/default value when the delegate property links to a
       source delegate, invoking the declared fallback function only when the slot has no source link. Accordingly,
       `ParityMode::Off` may invoke the declared fallback **only when the delegate slot is known to have no source
       link**. If linkage metadata is unknown (for example while `ow-object` / `ow-vm` do not yet carry source-delegate
       link metadata), `ParityMode::Off` **must refuse or defer** the affected unbound (`FunctionName == ""`) call
       (e.g. `NotYet::not_ported` / `UNVERIFIED`) **before evaluating arguments** — never silently falling back to
       `declared` and running argument side effects.

---

## 7. Live bl-sdk confirmation plan (not yet run; no real-game session granted)

1. **`ManufacturerAttributeValueResolver` & `WeaponTypeAttributeValueResolver`:**
   - **Miss cases:** evaluate a manufacturer resolver against a non-inventory object (such as the player pawn or controller)
     and a weapon-type resolver against a `WillowItem` (shield or class mod); confirm both return `ValueIfNotMatched`.
   - **Randomized hit case (eager fallback RNG consumption):** evaluate a manufacturer or weapon-type resolver with a
     randomized `ValueIfNotMatched` (e.g. random variance) against a **matching** `WillowWeapon`; confirm that
     `ValueIfNotMatched` is still evaluated eagerly before returning `ValueIfMatched` (affecting RNG draw order on hits,
     not only on misses).
2. **`PlayerSkillAttributeValueResolver`:** construct or inspect a resolver instance with `AssociatedSkill = None` against
   the local `WillowPlayerController`; confirm it evaluates to `0.0`.
3. **UVHM item stage cap:** on a UVHM save with fewer than all three level-cap packs enabled (e.g. cap 61 or 72), verify
   spawned items cap at `GetMaxExpLevel()` with no Overpower addition; with cap 80 and OP > 0, verify cap is `80 + min(OP, 10)`.
4. **`ExpPointsRequiredForLevel`:** confirm `GetExpPointsRequiredForLevel` uses the full `AttributeInitializationData`
   (including non-1 scale or constant if temporarily patched in-memory in a throwaway test) and shifts by level 1 only when
   level 1 evaluates above 0.
5. **DLC region game stage:** query `GetRegionGameStage` on a DLC region (e.g. Oasis in Scarlett DLC) in PT1 and PT2;
   confirm the stage matches `DownloadableExpansionDefinition.RegionBalanceData[playthrough]`.
6. **`WillowPawn.SetDefaultPhysics` / `GetDefaultPhysics` / `Actor.SetCollision`:** inspect `GetDefaultPhysics()` on
   `WillowPlayerPawn` (expect archetype physics or `PHYS_Falling`), `DeployableTurretActor` (expect AI branch), and hook
   `CollisionChanged()` across a `SetCollision` call that toggles `bBlockActors` or `bCollideActors`.
7. **`AttributeStartingValuesNew`:** inspect a character class definition carrying non-empty `AttributeStartingValuesNew`
   entries and confirm their base values are applied right after `AttributeStartingValues` on spawn.
8. **`AllExpansionSideMissionsComplete`:** call with `WillowPlayerController` (and check `WillowPendingLevelPlayerController`
   in the pending-level transition if reachable) to confirm identical `GetCurrentPlaythrough` behavior.
9. **`SkillEffectManager.DeactivateAllSkillsForInstigator`:** hook `Skill.Deactivate` with an active player skill and call
   `DeactivateAllSkillsForInstigator(PC)`; confirm `Skill.Deactivate()` fires with zero arguments only for matching
   `SkillInstigator`.
10. **VM string-to-float & local delegates:** execute a string-to-float cast on a C99 hex-float literal in UnrealScript
    (expect `0.0`), and invoke a bound delegate stored in a local variable (expect dispatch on the bound object and
    function name).
