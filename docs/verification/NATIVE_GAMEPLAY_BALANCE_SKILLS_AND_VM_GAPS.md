# Native gameplay, balance, skills, and VM gaps (`ow-attr`, `ow-balance`, `ow-combat`, `ow-mission`, `ow-skills`, `ow-vm`) (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-GAMEPLAY-BALANCE-SKILLS-AND-VM-GAPS` (decision `2026-12-05-118`).
Read from `Borderlands2.exe` with headless Ghidra 12.1.4 (read-only), checked against the installed nine core cooked
packages with `tools/ghidra/class_layout.py` and `research/script_disasm.py`, and written in our own words; no
decompiler or disassembler output, pseudo-code, addresses, offsets, or listing structure is reproduced here. Raw analysis
notes stay under ignored `local/analysis/gameplay_balance_skills_vm/`. **Every binary-derived rule below is UNVERIFIED
in the running game** until confirmed with a live bl-sdk session.

This record closes **all 13 unread native `NotYet::not_read` stops** (plus confirms load-free residency at
`default_physics.rs:105`, and also covers the shared `WeaponTypeAttributeValueResolver` caller of `manufacturer.rs:37`)
across eleven Rust files on `origin/main` (`67c36a1af`):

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

All recommendations in sections 1-5 and section 6.2 apply to `ParityMode::Off` only, leaving `ParityMode::Reference` untouched; section 6.1 separately notes the `ParityMode::Reference` UCRT hex-float handling.

## Summary matrix (`origin/main` `67c36a1af`)

| `origin/main` site | Question / stop | Native or script finding (own words) | Recommended `ParityMode::Off` change | Confidence | Status |
|---|---|---|---|---|---|
| `crates/ow-attr/src/value_resolvers/manufacturer.rs:37` (shared by `weapon_type.rs:31`) | `ManufacturerAttributeValueResolver` (and `WeaponTypeAttributeValueResolver`) on a context without `DefinitionData` | `ManufacturerAttributeValueResolver` evaluates `ValueIfNotMatched` first, then casts context to `WillowInventory` and calls `GetManufacturer()` (abstract base is pure virtual -> fatal error returning null; `WillowWeapon` and `WillowItem` return `DefinitionData.ManufacturerDefinition`). If the cast fails, `GetManufacturer()` is `None`, or no `Manufacturers` entry matches `GetFName()`, returns `ValueIfNotMatched`. `WeaponTypeAttributeValueResolver` evaluates `ValueIfNotMatched` first, casts context to `WillowWeapon`, checks `DefinitionData.WeaponTypeDefinition.WeaponType`, and returns `ValueIfNotMatched` when the cast fails, `WeaponTypeDefinition` is `None`, or no `WeaponTypes` entry matches. | Return `Ok(None)` from `definition_data_object` when the context is not a `WillowInventory` (manufacturer) / `WillowWeapon` (weapon type) or lacks `DefinitionData`, so `select()` evaluates `ValueIfNotMatched`. | high | UNVERIFIED |
| `crates/ow-attr/src/value_resolvers/player_skill.rs:34` | `PlayerSkillAttributeValueResolver` with `AssociatedSkill == None` | Casts context to `WillowPlayerController`; if non-null and `PlayerSkillTree != None`, calls `PlayerSkillTree.GetSkillState(AssociatedSkill, out State)` and returns `(float)State.SkillGrade` when found, else `0.0`. `GetSkillState` hashes `AssociatedSkill` straight into `SkillDefinitionToIndex` with no special `None` branch; a null key matches no entry, `GetSkillState` returns `false`, and the resolver returns `0.0`. | Replace `NotRead` on `AssociatedSkill == None` with `Ok(0.0)`. (Also note `GetSkillState` reads `PlayerSkillTreeSkillData.Grade` from the tree's `Skills` array.) | high | UNVERIFIED |
| `crates/ow-balance/src/cap.rs:73` | UVHM item stage cap with partial level-cap packs (`upgrades != LevelCapUpgrades::ALL`) | Outside UVHM (`CurrentPlaythrough != 2`) or without local `WillowPlayerController` at `GamePlayers[0]`, returns `50`. In UVHM, computes `cap = GetMaxExpLevel(local_pc)` = `clamp(50 + sum(owned DLC LevelCapIncrease), 50, 80)` (missing packs contribute `0`). **Only when `cap == 80`** (all three packs: `+11`, `+11`, `+8`) does it add `min(OverpowerLevelModifier, 10)` (when non-negative). For every partial subset (`cap != 80`: 50, 58, 61, 69, or 72), returns `cap` directly with zero Overpower bonus. | Replace `NotRead` with: if `max_exp_level(upgrades) == 80`, return `80 + min(op, 10)`; otherwise return `max_exp_level(upgrades)` with no Overpower bonus. | high | UNVERIFIED |
| `crates/ow-balance/src/curve.rs:52` | `ExpPointsRequiredForLevel` with constant, attribute, scale != 1, or no `InitializationDefinition` | `WillowPlayerController.GetExpPointsRequiredForLevel(level)` writes `(float)level` to global slot 0, evaluates the **entire** `GlobalsDefinition.ExpPointsRequiredForLevel` `AttributeInitializationData` via standard `EvaluateInitializationData(data, WorldInfo, None)` (constant, attribute, formula/conditional, variance, scale, clamp, rounding), and truncates to 32-bit `int`. Refreshes cached level-1 value (`cached_l1 = trunc(eval(1))`) when dirty; subtracts `cached_l1` and clamps negatives to `0` **only when `cached_l1 > 0`**. | Drop the narrow `curve_definition` gate and evaluate the full `InitData` from `GlobalsDefinition.ExpPointsRequiredForLevel` through `ow_attr::AttributeSystem::evaluate_init` (with `WorldInfo` as context), preserving the `cached_l1 > 0` shift-and-clamp rule. | high | UNVERIFIED |
| `crates/ow-balance/src/stage.rs:200` | DLC expansion region game stage table (`DownloadableExpansionDefinition`) | Outside UVHM, `WillowRegionDefinition.GetRegionGameStage` (and `GetDefaultRegionGameStage`) clamps the 0-based playthrough index to `[0, GlobalsDefinition.RegionBalanceData.Num() - 1]` (even for DLC regions), then chooses `GlobalsDefinition.RegionBalanceData` if `DlcExpansion == None` or **`DlcExpansion.RegionBalanceData`** (`Array<PlayThroughData>`, identical layout) if `DlcExpansion != None`. Bounds-checks `0 <= idx < selected_table.Num()` (else default stage 1 / awesome 1), then scans `selected_table[idx].BalanceDefinitions` identically to base-game regions. | Replace `NotRead` by reading `RegionBalanceData` from `region.DlcExpansion` (refusing an unloaded expansion definition as `LayerAbsent("ow-defs")`), clamping against `GlobalsDefinition.RegionBalanceData.len()`, bounds-checking the chosen table, and running the shared scan. | high | UNVERIFIED |
| `crates/ow-combat/src/default_physics.rs:105` | Residency guard (`NOT_LOADED`) | Confirmed **load-free**: neither `WillowPawn.SetDefaultPhysics` nor `Actor.SetCollision` calls `LoadObject`; all referenced objects are expected to be resident. | Reclassify from `NotYet::not_read` to `NotYet::layer_absent("ow-defs", ...)`. | high | UNVERIFIED |
| `crates/ow-combat/src/default_physics.rs:142` | `WillowPawn.GetDefaultPhysics` on non-`WillowAIPawn` | Complete 9-UPK 5-class `WillowPawn` census: `WillowPawn` and `WillowPlayerPawn` share one implementation (cast `ObjectArchetype` to `Pawn`; if non-null and `archetype.Physics != PHYS_None`, return `archetype.Physics`, else return `PHYS_Falling`); `WillowAIPawn`, `WillowAICranePawn`, and `DeployableTurretActor` all share the existing `WillowAIPawn` implementation. | Replace `NotRead` for non-`WillowAIPawn` with the archetype-physics fallback (`archetype.Physics` when non-`PHYS_None`, else `PHYS_Falling`). | high | UNVERIFIED |
| `crates/ow-combat/src/default_physics.rs:219` | `WillowPawn.SetDefaultPhysics` with missing / non-`Pawn` `ObjectArchetype` | `WillowPawn.SetDefaultPhysics` casts `ObjectArchetype` to `Pawn` at entry; if null or not a `Pawn`, returns immediately as an **exact no-op** (writes nothing). | Replace `NotRead` with returning `Ok(())` (no-op) when no `Pawn` archetype is available. | high | UNVERIFIED |
| `crates/ow-combat/src/default_physics.rs:230` | `Actor.SetCollision` when any of `(bCollideActors, bBlockActors, bIgnoreEncroachers)` changes | Early-exits if all 3 flags match. Otherwise: (1) if `bCollideActors` changes `true -> false`, drains `Touching` via reciprocal `EndTouch`; (2) if `bCollideActors` changed, clears collision state on attached `PrimitiveComponent`s with `CollideActors`; (3) writes all 3 booleans; (4) if `bCollideActors` changed and actor is live (not `bDeleteMe`/pending-kill/CDO), calls `UpdateComponents(false)`; (5) if `bCollideActors` changes `false -> true`, calls `FindTouchingActors` (spatial overlap query); (6) fires script event `CollisionChanged()`; (7) sets `bNetDirty = true`. | Implement steps 1, 3, 6 (`CollisionChanged()`), and 7 directly in Off; map `false -> true` spatial `FindTouchingActors` / component physics re-registration to `NotYet::layer_absent("spatial collision")` when no collision service is present. | high | UNVERIFIED |
| `crates/ow-combat/src/starting_values.rs:196` | `AttributeStartingValuesNew` starting-value categories layout | Pure UnrealScript (`WillowGame.WillowPawn.GetAttributeStartingValuesFromCharacterClass`; only `WillowCharacterClassDefinition` declares `AttributeStartingValuesNew` across all 9 UPKs). Element struct is `AttributeCategory` = `{ Category: string, Attributes: array<AttributeBaseValueData> }`. For each class in parent-first order, iterates `AttributeStartingValues`, then iterates each `AttributeCategory` in `AttributeStartingValuesNew` (ignoring `Category`) and calls `AttributeInitializationDefinition.SetBaseValue(entry.Attribute, entry.BaseValue, Self, Self)` on every element of `category.Attributes`. | Replace `NotRead` by walking each category's `Attributes` array (`AttributeBaseValueData`: `Attribute`, `BaseValue`) right after `AttributeStartingValues` per class in parent-first order and preloading its definitions. | high | UNVERIFIED |
| `crates/ow-mission/src/side_missions.rs:138` | `MissionTracker.AllExpansionSideMissionsComplete` on `WillowPlayerController` subclass | Complete 9-UPK census: `WillowPendingLevelPlayerController` is the **only** subclass of `WillowPlayerController` in the game; it is pure UnrealScript (no native C++ class) with 7 script functions and **zero** overrides of `GetCurrentPlaythrough`. `AllExpansionSideMissionsComplete` invokes `WillowPlayerController`'s virtual `GetCurrentPlaythrough`, which every subclass inherits unchanged. | Remove the `if class != base` `NotRead` while keeping the `is_child_of(class, base)` type check. | high | UNVERIFIED |
| `crates/ow-skills/src/action_skill/manager.rs:126` | `SkillEffectManager.DeactivateAllSkillsForInstigator`: script function called on matching skills | Walks `i = 0; i < ActiveSkills.Num(); i++` (re-reading length and slot `i` live each step). For every non-null `skill` whose `SkillInstigator == controller` (including `None == None`), calls `ProcessEvent(skill, skill.FindFunctionChecked("Deactivate"), None)` — exact function name is **`Deactivate`** (`Skill.Deactivate()`, zero arguments). | Replace `NotRead` by calling `Skill.Deactivate()` (zero arguments) in a live-index loop over `ActiveSkills`. | high | UNVERIFIED |
| `crates/ow-vm/src/interp/convert.rs:174` | String-to-float cast (`c_strtod`) on hexadecimal float strings | The VM's string-to-float primitive cast calls **`MSVCR100.DLL::_wtof`** (Visual Studio 2010 CRT, not modern UCRT). VS2010 `_wtof` does **not** parse C99 hexadecimal floats or `inf`/`nan`: on a C99 hex-float string starting with zero-x, it stops at `'x'`, parses `"0"`, and returns **`0.0`**. | In `ParityMode::Off`, parse decimal prefixes only (hex-prefixed strings yield `0.0`, no hex float or `inf`/`nan`), removing `NotRead`. In `ParityMode::Reference` (matching C++ `src/` under UCRT `strtod`), implement standard IEEE-754 hex-float parsing or reclassify to `NotYet::not_ported`. | high | UNVERIFIED |
| `crates/ow-vm/src/interp/delegate.rs:183` | Calling a bound delegate held in a local variable (`DelegateFunction`, opcode 42) | Opcode 42 (`DelegateFunction`) reads `(bIsLocal, DelegateProperty, FallbackName)`, locates the stored delegate in `Stack.Locals` (`bIsLocal != 0`) or on `this` (`bIsLocal == 0`), and then executes **one shared dispatch path** identical for local and instance delegates: if `Object != None` and not pending kill, resolves `FunctionName` on `Object` (class + current state) via `FindFunctionChecked` and calls it on `Object`; if `Object` is pending kill, logs a warning, **clears the stored delegate slot in place**, and falls through; if `Object == None`, calls `FunctionName` on `this` when non-empty, else either logs and skips args (when the property links a source delegate) or calls `FallbackName` on `this`. | In `ParityMode::Off`, return `Ok(value)` from `local_delegate` unconditionally (removing line 183's `NotRead`) so bound local delegates use the exact same `bound(vm, &held)` dispatch as instance delegates. | high | UNVERIFIED |

---

## 1. Attribute value resolvers (`crates/ow-attr/src/value_resolvers/`)

### 1.1 `ManufacturerAttributeValueResolver` and `WeaponTypeAttributeValueResolver` (`manufacturer.rs:37`, shared by `weapon_type.rs:31`)

**Why `weapon_type.rs` is included:** `crates/ow-attr/src/value_resolvers/manufacturer.rs:29-45` defines the shared helper
`definition_data_object`, called by both `ManufacturerAttributeValueResolver` (`manufacturer.rs:84`) and
`WeaponTypeAttributeValueResolver` (`weapon_type.rs:31`). Both native resolvers were read from `Borderlands2.exe`.

- **`ManufacturerAttributeValueResolver` value getter** (UNVERIFIED in game):
  1. Evaluates `ValueIfNotMatched` first via `EvaluateInitializationData(ValueIfNotMatched, Context, None)` — unconditionally,
     even before checking `Context`'s class.
  2. Casts `Context` to `WillowInventory`.
  3. If the cast succeeds, invokes the overridable method `WillowInventory.GetManufacturer()` on `Context`:
     - On `WillowInventory` itself (abstract in `WillowGame.upk`): logs a pure-virtual fatal error
       (`"Pure virtual not implemented (AWillowInventory::GetManufacturer)"`) and returns null.
     - On `WillowWeapon`: returns `DefinitionData.ManufacturerDefinition`.
     - On `WillowItem`: returns `DefinitionData.ManufacturerDefinition`.
  4. If the returned `ManufacturerDefinition` is non-null:
     - Reads the manufacturer object's `FName` (`"<uninitialized>"` if its object index is `-1`, otherwise its object `Name`).
     - Walks `Manufacturers` in index order, comparing both `FName` index and number against each entry's
       `AssociatedManufacturerName`.
     - On the first match, returns `EvaluateInitializationData(entry.ValueIfMatched, Context, None)`.
  5. Otherwise — when `Context` is null, when `Context` is **not** a `WillowInventory` (any context lacking `DefinitionData`),
     when `GetManufacturer()` returns null, or when no entry matches — returns the already-evaluated **`ValueIfNotMatched`**.

- **`WeaponTypeAttributeValueResolver` value getter** (UNVERIFIED in game):
  1. Evaluates `ValueIfNotMatched` first via `EvaluateInitializationData(ValueIfNotMatched, Context, None)`.
  2. Casts `Context` to **`WillowWeapon`** (not `WillowInventory`).
  3. If `Context` is a `WillowWeapon` and its `DefinitionData.WeaponTypeDefinition` is non-null:
     - Reads `WeaponTypeDefinition.WeaponType` (a byte `EWeaponType`).
     - Walks `WeaponTypes` in index order; on the first entry whose `WeaponType` byte equals it, returns
       `EvaluateInitializationData(entry.ValueIfMatched, Context, None)`.
  4. Otherwise — when `Context` is null, when `Context` is **not** a `WillowWeapon` (including a `WillowItem` or any non-item
     object lacking `DefinitionData`), when `WeaponTypeDefinition` is null, or when no entry matches — returns the
     already-evaluated **`ValueIfNotMatched`**.

- **Recommended `ParityMode::Off` implementation:**
  - Replace the `NotRead` in `definition_data_object` (`manufacturer.rs:37`) by checking the expected base class
    (`WillowGame.WillowInventory` for `ManufacturerAttributeValueResolver`, `WillowGame.WillowWeapon` for
    `WeaponTypeAttributeValueResolver`) and returning `Ok(None)` whenever `Context` does not inherit from that class or
    lacks `DefinitionData`, allowing `select()` to fall through to `ValueIfNotMatched`.
  - Note on evaluation order: native evaluates `ValueIfNotMatched` before matching; in data where `ValueIfNotMatched` has no
    random variance or side effects (standard weapon/item attributes), evaluating `ValueIfNotMatched` only on miss gives
    the identical float. If exact RNG parity for a randomized `ValueIfNotMatched` is ever needed, evaluate it before
    matching.

### 1.2 `PlayerSkillAttributeValueResolver` (`player_skill.rs:34`)

- **Native value getter** (UNVERIFIED in game):
  1. Casts `Context` to `WillowPlayerController`.
  2. If the cast succeeds and `Controller.PlayerSkillTree` is non-null:
     - Calls `PlayerSkillTree.GetSkillState(AssociatedSkill, out SkillState)` where `SkillState` is
       `PlayerSkillTree.SkillTreeSkillStateData` (`{ SkillDefinition, ParentBranchDefinition, TierNumber, SkillGrade, bIsUnlocked }`).
     - Inside `PlayerSkillTree.GetSkillState`: looks up `AssociatedSkill` directly in `PlayerSkillTree.SkillDefinitionToIndex`
       (a pointer-keyed hash map `TMap<SkillDefinition*, int>`) with **no special check for `AssociatedSkill == None`**.
       When `AssociatedSkill` is `None`, the null pointer is hashed and searched in the map; because valid tree entries only
       map non-null `SkillDefinition` objects, the lookup misses and `GetSkillState` returns `false`.
     - When `GetSkillState` returns `true`, `SkillState.SkillGrade` is populated from
       `PlayerSkillTree.Skills[index].Grade` (`PlayerSkillTreeSkillData.Grade`), and the resolver returns
       `(float)SkillState.SkillGrade`.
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
   - Looks up the first local player's `WillowPlayerController` (`GEngine.GamePlayers[0].Actor`, cast to
     `WillowPlayerController`). If null, returns **`50`**.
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

`WillowPlayerController.GetExpPointsRequiredForLevel(int Level)` delegates to one internal helper (UNVERIFIED in game):

1. Writes `(float)Level` into global attribute slot `0` (`ExperiencePointTestLevel`).
2. Evaluates the **full** `GlobalsDefinition.ExpPointsRequiredForLevel` (`AttributeInitializationData`) by calling the
   standard `EvaluateInitializationData(&GlobalsDef->ExpPointsRequiredForLevel, WorldInfo, None)` pipeline — supporting
   `BaseValueConstant`, `BaseValueAttribute`, `InitializationDefinition` (formula or conditional, optional random variance,
   min/max bounds, rounding), and `BaseValueScaleConstant` identically to every other `AttributeInitializationData` in
   the engine — and truncates the returned `float` toward zero into a 32-bit signed `int`.
3. Maintains a cached level-1 baseline `cached_l1`: when uninitialized or marked dirty (or in editor), writes `1.0` to
   global slot `0`, evaluates the same `GlobalsDefinition.ExpPointsRequiredForLevel` with `WorldInfo`, and truncates to
   32-bit signed `int` (before evaluating `Level`, so slot `0` is left at `(float)Level` afterward).
4. **Baseline subtraction and clamp:**
   - **Only if `cached_l1 > 0`:** subtracts `cached_l1` from the result, and if the difference is `< 0`, clamps it to `0`.
   - If `cached_l1 <= 0`, skips both the subtraction and the clamp-to-zero and returns `trunc(eval(Level))` unchanged.

- **Recommended `ParityMode::Off` implementation (`crates/ow-balance/src/curve.rs:52`):**
  - Replace `curve_definition`'s narrow shape check + `NotRead` with reading the full `InitData` of
    `GlobalsDefinition.ExpPointsRequiredForLevel` and passing that `InitData` directly to
    `ow_attr::AttributeSystem::evaluate_init(&data, world_info, None, cx)` (matching the native `WorldInfo` context).
  - Preserve the exact `if cached_l1 > 0 { (point - cached_l1).max(0) } else { point }` rule.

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
     `WillowAIPawn.GetDefaultPhysics`, nor `Actor.SetCollision` invokes `LoadObject` / `StaticLoadObject`. Every object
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
   - At entry, `WillowPawn.SetDefaultPhysics` calls `Cast<Pawn>(this.ObjectArchetype)`.
   - If the result is null (no archetype, or archetype is not a `Pawn`), `SetDefaultPhysics` **returns immediately as an
     exact no-op** — writing neither `Physics`, `bCollideWorld`, nor any collision flags, and calling neither `SetPhysics`
     nor `SetCollision`.
   - Context note: in UE3, actors spawned without an explicit template receive their class's default object
     (`Default__<Class>`) as `ObjectArchetype`; the null/non-`Pawn` path only triggers if `ObjectArchetype` is unset or
     points to a non-`Pawn` object.
   - **Recommended Off action:** replace `default_physics.rs:219`'s `NotRead` with returning `Ok(())` (exact no-op) when
     `archetype_of(vm, pawn)` is `None` or not a `Pawn`.

4. **`Actor.SetCollision(bNewCollideActors, bNewBlockActors, bNewIgnoreEncroachers)` (`default_physics.rs:230`):**
   - Native execution sequence in `Actor.SetCollision`:
     1. **Unchanged fast-exit:** compares `(bNewCollideActors, bNewBlockActors, bNewIgnoreEncroachers)` against the actor's
        current `(bCollideActors, bBlockActors, bIgnoreEncroachers)`. If all three match, returns immediately with zero
        writes and zero events.
     2. **Disable collision untouch (`bCollideActors` changing `true -> false`):** drains `this.Touching` by calling
        reciprocal `EndTouch(other, false)` on every touching actor (removing each pair from both `Touching` arrays and
        firing `UnTouch` events, matching `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` section 4).
     3. **Clear component collision state (`bCollideActors` changed):** if `bCollideActors` changed, clears cached
        collision state on attached `PrimitiveComponent`s whose `CollideActors` is set.
     4. **Write the three flags:** stores the new values of `bCollideActors`, `bBlockActors`, and `bIgnoreEncroachers`.
     5. **Refresh components (`bCollideActors` changed on a live actor):** if `bCollideActors` changed and the actor is
        live (not `bDeleteMe`, not pending kill, not a class default object), calls `UpdateComponents(false)`.
     6. **Enable collision overlap query (`bCollideActors` changing `false -> true`):** calls `FindTouchingActors()`
        (spatial collision hash overlap query that adds overlapping actors to `Touching` and fires `Touch`/`EndTouch`).
     7. **Script notification:** fires the script event **`CollisionChanged()`** on the actor.
     8. **Replication flag:** sets `bNetDirty = true`.
   - **Recommended Off action (`default_physics.rs:230`):**
     - Remove `NotRead` and bind/invoke `Actor.SetCollision`:
       - When `bCollideActors` does not change (only `bBlockActors` and/or `bIgnoreEncroachers` change): write the flags,
         dispatch `CollisionChanged()`, and set `bNetDirty = true` (zero spatial queries needed).
       - When `bCollideActors` transitions `true -> false`: drain `Touching` via reciprocal `EndTouch`, write the flags,
         dispatch `CollisionChanged()`, and set `bNetDirty = true` (component physics-scene teardown is headless no-op or
         wired to the collision layer).
       - When `bCollideActors` transitions `false -> true` and no spatial collision hash service is present: refuse with
         `NotYet::layer_absent("spatial collision", ...)` (not `NotRead`), or run `FindTouchingActors` when the spatial
         collision service is active.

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
      `{ Attribute: AttributeDefinition, BaseValue: AttributeInitializationData }` struct used by `AttributeStartingValues`).
- **Exact runtime behavior (`WillowPawn.GetAttributeStartingValuesFromCharacterClass`):**
  1. If `WillowCharacterClass == None`, returns immediately.
  2. Recurses on `WillowCharacterClass.AttributeParentClass` first (parent-first order).
  3. Iterates every `DefaultValue` in `WillowCharacterClass.AttributeStartingValues` and calls
     `AttributeInitializationDefinition.SetBaseValue(DefaultValue.Attribute, DefaultValue.BaseValue, Self, Self)`.
  4. For `i = 0` to `WillowCharacterClass.AttributeStartingValuesNew.Length - 1`:
     iterates every `DefaultValue` in `WillowCharacterClass.AttributeStartingValuesNew[i].Attributes` (ignoring
     `Category`) and calls `AttributeInitializationDefinition.SetBaseValue(DefaultValue.Attribute, DefaultValue.BaseValue, Self, Self)`.
  5. Calls `FlagDefinition.ApplyFlagInitializationData(WillowCharacterClass.DesignerFlagStartingValues, Controller)`.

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
    it inherits `WillowPlayerController`'s native virtual methods unmodified, including `GetCurrentPlaythrough()`.
  - Its complete `WillowGame.upk` export children list consists of only seven UnrealScript functions: `PostBeginPlay`,
    `Destroyed`, `GenericPlayerInitialization`, `GetPlayerStandIn`, `ClearPlayerStandIn`, `GetLoginStatus`, and
    `HandleSignInChange` — **zero** overrides of `GetCurrentPlaythrough`.
  - Therefore no subclass of `WillowPlayerController` anywhere in Borderlands 2 overrides the virtual `GetCurrentPlaythrough`
    called by `MissionTracker.AllExpansionSideMissionsComplete`.

- **Recommended `ParityMode::Off` implementation (`crates/ow-mission/src/side_missions.rs:138`):**
  - Remove the `if class != base` `NotRead` guard at `side_missions.rs:138` while retaining `is_child_of(class, base)` so
    `WillowPlayerController` and `WillowPendingLevelPlayerController` (and any script-only subclass) both use the shared
    `WillowPlayerController` playthrough query.

---

## 5. Skill effect manager (`crates/ow-skills/src/action_skill/manager.rs:126`)

- **`SkillEffectManager.DeactivateAllSkillsForInstigator(Controller)`** (UNVERIFIED in game):
  - Native body loops `i = 0; i < ActiveSkills.Num(); i++` (re-reading `ActiveSkills.Num()` and `ActiveSkills[i]` on every
    step, rather than snapshotting the array up front).
  - For each non-null `skill = ActiveSkills[i]` whose `skill.SkillInstigator == Controller` (including `None == None`):
    - Resolves the function named **`"Deactivate"`** via `skill.FindFunctionChecked("Deactivate")` (confirming the
      previously unresolved global `FName` noted in `NATIVE_SKILL_MANAGER.md`).
    - Invokes `skill.ProcessEvent(fn, nullptr)` — i.e. **`Skill.Deactivate()`** with zero arguments.
  - Note on live-index iteration: if `Skill.Deactivate()` synchronously compacts `ActiveSkills` by removing element `i`,
    native's `i++` shifts the following entry into slot `i` and skips it on that pass; matching native's live-index loop
    preserves exact behavior if synchronous removal occurs, while behaving identically to a snapshot when `Deactivate()`
    does not remove synchronously.

- **Recommended `ParityMode::Off` implementation (`crates/ow-skills/src/action_skill/manager.rs:126`):**
  - Replace `NotRead` at `manager.rs:126` with a live-index loop (`let mut i = 0; while i < active_skills_len`) that
    checks `skill.SkillInstigator == controller` and invokes `Skill.Deactivate()` with zero arguments on each matching
    skill.

---

## 6. VM string-to-float cast and local delegate calls (`crates/ow-vm/src/interp/`)

### 6.1 String-to-float cast on hexadecimal floats (`convert.rs:174`)

- **Native string-to-float cast** (`EX_PrimitiveCast`, `CST_StringToFloat`) (UNVERIFIED in game):
  - Calls **`MSVCR100.DLL::_wtof`** directly on the `FString`'s wide buffer (the game is linked against Visual Studio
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

- **Native `DelegateFunction` handler (opcode 42, decimal 66)** (UNVERIFIED in game):
  1. Reads three operands from the bytecode stream:
     - `bIsLocal` (1 byte): `0` = instance property on the context object `this`, non-zero = local variable in the current
       frame's local buffer (`Stack.Locals`).
     - `DelegateProperty`: object reference to the `DelegateProperty` (carrying its byte offset and optional source-delegate
       link).
     - `FallbackName` (`FName`): the delegate declaration's fallback function name.
  2. Locates the `FScriptDelegate` (`{ UObject* Object; FName FunctionName; }`) at
     `(bIsLocal != 0 ? Stack.Locals : this) + DelegateProperty.Offset`.
     **Key finding:** after selecting the storage pointer, local delegates and instance-property delegates share **one
     single identical dispatch path** — there is zero separate code path for local delegates.
  3. **Bound object check (`delegate.Object != None`):**
     - Checks `delegate.Object.IsPendingKill()`.
     - **If not pending kill:** looks up `fn = delegate.Object.FindFunctionChecked(delegate.FunctionName)` (using
       `delegate.Object`'s class and current state) and calls `delegate.Object.CallFunction(Stack, Result, fn)` on
       `delegate.Object`, then returns.
     - **If pending kill:** logs a script warning (`"Delegate %s.%s was called, but the object it was called on is pending kill. This delegate will be treated as 'none'."`),
       **clears the stored `FScriptDelegate` slot in place** (`Object = None`, `FunctionName = NAME_None` — mutating the
       local variable or instance property), and falls through to step 4.
  4. **Unbound object (`delegate.Object == None`, originally or after step 3):**
     - **If `delegate.FunctionName != NAME_None`:** looks up `fn = this.FindFunctionChecked(delegate.FunctionName)` and
       calls `this.CallFunction(Stack, Result, fn)` on `this` (the current context object).
     - **If `delegate.FunctionName == NAME_None`:**
       - If `DelegateProperty` has a non-null source-delegate link: logs
         `"Attempt to call None through delegate property '<name>'"`, skips/eats the remaining call arguments from the
         bytecode stream, leaves `Result` zeroed/default, and returns without calling a function.
       - Otherwise: looks up `fn = this.FindFunctionChecked(FallbackName)` and calls `this.CallFunction(Stack, Result, fn)`
         on `this`.

- **Recommended `ParityMode::Off` implementation (`crates/ow-vm/src/interp/delegate.rs:183`):**
  - Remove the `if bound(vm, &value).is_some()` `NotRead` guard at `delegate.rs:182-188` so `local_delegate` returns
    `Ok(value)` in `ParityMode::Off`. `call()` then dispatches a bound local delegate through the exact same
    `match bound(vm, &held)` arm already used for instance delegate properties (resolving `name` on `object`'s class in
    `object`'s current state and invoking it on `Some(object)`).
  - Keep `ParityMode::Reference` returning `Ok(Value::None)` (reproducing the C++ reference interpreter).
  - Additional edge details worth aligning when touching `delegate.rs`:
    1. If `object` is pending-kill/destroyed, clear the stored local or instance delegate slot to unbound and fall through.
    2. If `Object == None` and `FunctionName` is non-empty, dispatch `FunctionName` on `ctx` rather than falling back to
       the declared fallback function.

---

## 7. Live bl-sdk confirmation plan (not yet run; no real-game session granted)

1. **`ManufacturerAttributeValueResolver` & `WeaponTypeAttributeValueResolver`:** evaluate a manufacturer resolver against
   a non-inventory object (such as the player pawn or controller) and a weapon-type resolver against a `WillowItem` (shield
   or class mod); confirm both return `ValueIfNotMatched`.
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
