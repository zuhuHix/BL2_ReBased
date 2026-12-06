# Attribute `DamageTypeAttributeValueResolver` and storage remaining `NotRead` stops (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-ATTR-DAMAGE-TYPE-AND-STORAGE-GAPS` (decision
`docs/decisions/2026-12/2026-12-05-93-attr-damage-type-and-storage-gaps-analysis.md`). Clean-room analyst note (docs
only, zero production code edits): **a separate implementer lane codes from this note alone.**

**Sources:**
- **bl-sdk live reads:** none (no live session was granted).
- **The port** on `origin/main` (`21cb3aee9`): `crates/ow-attr/src/value_resolvers/damage_type.rs` (and
  `damage_type_tests.rs`), `crates/ow-attr/src/storage.rs`, `crates/ow-attr/src/eval.rs`, and
  `crates/ow-attr/src/effects.rs`, together with prior verification notes
  [NATIVE_ATTRIBUTES.md](NATIVE_ATTRIBUTES.md) (sections 1, 3, 4, 6, and Open),
  [NATIVE_STATIC_GET_WEAPON_DAMAGE_TYPE.md](NATIVE_STATIC_GET_WEAPON_DAMAGE_TYPE.md), and
  [NATIVE_WEAPON_RULES.md](NATIVE_WEAPON_RULES.md) (section 5).
- **Cooked package property census & layouts:** full export scan across all nine script packages (`Core`, `Engine`,
  `GameFramework`, `GearboxFramework`, `WillowGame`, `GFxUI`, `IpDrv`, `OnlineSubsystemSteamworks`, `AkAudio`) plus
  `Startup.upk` enumerating every property of every `Property` subclass carrying the stack, plain, or notify attribute
  flags, plus `tools/ghidra/class_layout.py` on `DamageTypeAttributeValueResolver`, `DamageTypeSelectorData`,
  `WillowWeapon`, `WillowInventory`, `Inventory`, `InventoryManager`, `WillowInventoryManager`,
  `WillowInteractiveObject`, `WillowGameInfo`, `WillowGameReplicationInfo`, `WillowPlayerPawn`,
  `WillowPlayerReplicationInfo`, `WillowAnimNodeBlendSwitch`, `ResourcePool`, `Skill`, `Actor`, and `Object.Flag`.
- **Native executable:** Ghidra 12.1.4 headless, read-only, under `tools/ue_lock.ps1`, including an exhaustive sweep of
  all 2,355 `Object` and `Actor` class virtual tables in `Borderlands2.exe` for attribute change-notification
  overrides and all 17 `Property` subclass virtual tables for attribute recompute and in-place apply virtuals. Raw
  outputs stay under ignored `local/analysis/`.

This note is written in our own words: no decompiler output, pseudo-code, addresses, byte offsets, storage widths,
vtable indices, or listing structure are reproduced here. **Every binary-derived rule below is UNVERIFIED in the
running game.** Section 5 gives the bl-sdk live confirmation checks.

---

## 1. Inventory of all 12 remaining `NotRead` paths

All remaining `NotRead` stops in `crates/ow-attr/src/value_resolvers/damage_type.rs` (6) and
`crates/ow-attr/src/storage.rs` (6) are closed below (0 `NotRead` stops left in either file once implemented):

| ID | File & lines | Existing stop | Finding (UNVERIFIED in game) | Implementer action |
|---|---|---|---|---|
| DT1 | `crates/ow-attr/src/value_resolvers/damage_type.rs:51` (`reference_refusal`, invoked at `L132`, `L162`, `L186`) | `Reference` mode refusal (`NotRead`) | **Decoded in full:** full native `DamageTypeAttributeValueResolver` `GetValue`, `GetBaseValue`, and refuse-stub `Add`/`Remove`/`SetBase` read directly from the executable | Reclassify any `Reference` parity-policy gate from `NotRead` to `NotPorted` (no longer unread native logic) |
| DT2 | `crates/ow-attr/src/value_resolvers/damage_type.rs:84` (`definition_data_object`: context with no `DefinitionData`) | non-item context (`NotRead`) | **Decoded:** casts `Context` via `IsA(WillowWeapon)` — any non-`WillowWeapon` context (including `None`, `WillowItem`, `Pawn`, `Controller`, etc.) falls through and returns `ValueIfNotMatched` without error | Replace `DefinitionData` presence check + `NotRead` with `IsA(WillowWeapon)` test returning `ValueIfNotMatched` when false |
| DT3 | `crates/ow-attr/src/value_resolvers/damage_type.rs:69` via `L134` | unloaded resolver handle (`NotRead`) | Real game performs zero lazy object loads inside `DamageTypeAttributeValueResolver` | Reclassify `loaded` at `L69` from `NotRead` to `NotPorted` (host residency boundary) |
| DT4 | `crates/ow-attr/src/value_resolvers/damage_type.rs:69` via `L96` | unloaded context handle (`NotRead`) | Zero lazy object loads in native resolver | Reclassify from `NotRead` to `NotPorted` |
| DT5 | `crates/ow-attr/src/value_resolvers/damage_type.rs:69` via `L100` | unloaded `WeaponTypeDefinition` (`NotRead`) | Zero lazy object loads in `WillowWeapon.StaticGetWeaponDamageType` | Reclassify from `NotRead` to `NotPorted` |
| DT6 | `crates/ow-attr/src/value_resolvers/damage_type.rs:69` via `L108` (and `L75` `slotless_refusal` stand-in boundary) | unloaded `ElementalPartDefinition` / slotless stand-in (`NotRead`) | Zero lazy object loads in `StaticGetWeaponDamageType`; slotless stand-in is purely a host definition-store boundary | Reclassify `loaded` (`L69`) and stand-in refusal (`L75`) from `NotRead` to `NotPorted` |
| STG1 | `crates/ow-attr/src/storage.rs:425` via `L445` (`storage_of`, stack-flagged non-numeric property) | stack attribute flag on non-float/int/byte property (`NotRead`) | **Census + binary:** 0 non-numeric properties carry stack/notify flags in cooked packages; all non-numeric `Property` subclasses inherit null companion getters and empty no-op recompute; missing stack raises `"Modifier stack not found"` (`BadData`), read returns `0.0` | Remove `NotRead` at `L445`: missing companions already answer `BadData` (`L436-444`); if companions exist on a non-numeric property, treat as non-numeric no-op (read `0.0`, no value write) |
| STG2 | `crates/ow-attr/src/storage.rs:425` via `L453` (`storage_of`, plain-flagged non-numeric property) | plain attribute flag on non-float/int/byte property (`NotRead`) | **Census + binary:** 0 `BoolProperty` (or Object/Name/Str/Array/Delegate) carry any attribute flag; 4 `StructProperty` (`Core.Object.Flag`) carry plain flag. All non-numeric `Property` subclasses return `0.0` on read and no-op (returning `true`) on plain add, remove, and set-base | Remove `NotRead` at `L425`/`L453`: add a non-numeric plain no-op storage path returning `0.0` on read and succeeding without modifying the property on add/remove/set-base |
| STG3 | `crates/ow-attr/src/storage.rs:597` & `L677` (`owner_notification`, `WillowWeapon`) | `Notified` `NotRead` on `WillowWeapon` | **Decoded (override 3 of 8):** `WillowWeapon` (and 2 native subclasses) on `ClipSize` clamps `ReloadCnt = min(ReloadCnt, min(GetRemainingAmmo(), ClipSize))` | Implement directly for `InvManager.bInfiniteAmmo`, `StoredAmmo`, and `OverheatAmmo` paths; `AmmoPool` lookup returns `NotPorted` only if `ow-attr` cannot resolve pool slots |
| STG4 | `crates/ow-attr/src/storage.rs:597` & `L677` (`owner_notification`, `WillowInteractiveObject` & `WillowPlayerReplicationInfo`) | `Notified` `NotRead` on interactive objects and PRI | **Decoded (overrides 4 & 5 of 8):** `WillowInteractiveObject` on `MaxHealth` syncs `Health` + `bNetDirty` + `LastMaxHealth`; `WillowPlayerReplicationInfo` on any of 5 `bClassModIsBuffingTeam*` sums all 5 into `bClassModIsBuffingTeam` | Implement both 100%-reflected overrides directly in `owner_notification` |
| STG5 | `crates/ow-attr/src/storage.rs:597` & `L677` (`owner_notification`, `WillowGameInfo`, `WillowInventoryManager`, `WillowPlayerPawn`) | `Notified` `NotRead` on game info, inventory manager, player pawn | **Decoded (overrides 6–8 of 8):** `WillowGameInfo` on `ShopTimerRate` updates `WillowGameReplicationInfo` + resets `SecondsUntilShopTimerResend = 10.0`; `WillowInventoryManager` dispatches script event `UnreadyExcessWeapons()` (`WeaponReadyMax`) or achievement tracker + `ClientUnlockAchievement` (`InventorySlotMax_Misc`); `WillowPlayerPawn` updates `WillowAnimNodeBlendSwitch` `"InjuredOverride"` (`UseInjuredDefinitionOverride`) | Implement `WillowGameInfo` directly (100% reflected); for `WillowInventoryManager` and `WillowPlayerPawn` (when `Mesh != None` or player controller present), return an explicit typed action or `NotPorted` boundary (never `NotRead`) and `NoEffect` on their no-op guards |
| STG6 | `crates/ow-attr/src/storage.rs:597` & `L677` (`owner_notification`, all other classes) | `Notified` `NotRead` on every other owner class | **Exhaustive 2,355-class sweep:** ONLY those 8 classes override `OnAttributeValueChanged`; all remaining 2,328 `Object` / `Actor` classes inherit `Object`'s empty no-op, and no subclass of `ResourcePool` or `Skill` overrides it again | Retire `NotRead` from `Notified`: all other classes (and non-matching properties on the 8 overriding classes) return `NoEffect` |

---

## 2. `crates/ow-attr/src/value_resolvers/damage_type.rs` (DT1–DT6)

### 2.1 Complete native behavior of `WillowGame.DamageTypeAttributeValueResolver` (DT1, DT2)

**UNVERIFIED in the running game (high confidence from direct executable inspection).**

`WillowGame.DamageTypeAttributeValueResolver` inherits from `AttributeValueResolver` and declares two fields in
`WillowGame.upk`:
- `ValueIfNotMatched`: `AttributeInitializationDefinition.AttributeInitializationData`
- `DamageTypes`: dynamic array of `DamageTypeAttributeValueResolver.DamageTypeSelectorData`, where each element holds:
  - `AssociatedDamageTypeName`: `NameProperty`
  - `ValueIfMatched`: `AttributeInitializationDefinition.AttributeInitializationData`

**Behavioral contract for `DamageTypeAttributeValueResolver`:**
- **Inputs:**
  - `Context` (`Object`, optional `None`), `PreviousValue` (`float`, ignored by `GetValue` and `GetBaseValue`).
  - Resolver fields `ValueIfNotMatched` (`AttributeInitializationData`) and `DamageTypes` (array of
    `DamageTypeSelectorData { AssociatedDamageTypeName, ValueIfMatched }`).
- **Observable results:**
  - **`GetValue(Context, PreviousValue)`:**
    - Non-weapon contexts (`Context == None`, `WillowItem`, `Pawn`, `Controller`, or any object whose class chain does
      not derive from `WillowGame.WillowWeapon`): returns the evaluated `ValueIfNotMatched` without error.
    - `WillowWeapon` context: resolves the weapon's damage type via
      `WillowWeapon.StaticGetWeaponDamageType(weapon.DefinitionData)` (returning `None` if `WeaponTypeDefinition ==
      None`; otherwise `ElementalPartDefinition.CustomDamageTypeDefinition` when both `ElementalPartDefinition` and its
      `CustomDamageTypeDefinition` are non-None, else `WeaponTypeDefinition.DefaultDamageTypeDefinition`).
    - When the resolved damage type is `None`, or when `DamageTypes` is empty or has no matching entry: returns the
      evaluated `ValueIfNotMatched`.
    - When the resolved damage type is non-None: compares the damage type object's name (exact name and instance number
      equality; never dereferencing fields of the damage type object itself) against each entry's
      `AssociatedDamageTypeName` in ascending index order, and returns the evaluated `ValueIfMatched` of the **first**
      matching entry (using `AttributeInitializationDefinition.EvaluateInitializationData(entry.ValueIfMatched, Context,
      None)`).
  - **`GetBaseValue(Context, PreviousValue)`:** identical to `GetValue(Context, PreviousValue)`.
  - **`AddAttributeModifier`, `RemoveAttributeModifier`, `SetAttributeBaseValue`:** all three refuse mutation and return
    `false` (read-only resolver; no underlying storage).
- **Side effects and observable ordering constraints:**
  - `AttributeInitializationDefinition.EvaluateInitializationData(this.ValueIfNotMatched, Context, None)` is evaluated
    **before** testing `IsA(WillowWeapon)` or scanning `DamageTypes`. Consequently, any refusal or error triggered while
    evaluating `ValueIfNotMatched` occurs even when `Context` is a `WillowWeapon` that matches a `DamageTypes` entry.
  - Matching scans `DamageTypes` in ascending index order and stops at the first matching entry (later duplicate
    entries are not evaluated).
  - Performs zero heap writes and zero lazy object or package loads.

**Consequences for `damage_type.rs`:**
- **Non-weapon context (`DT2`, `damage_type.rs:84`):** remove the `DefinitionData` presence refusal (`NotRead`). Check
  whether `Context` is a `WillowWeapon` (its class chain contains `WillowWeapon`). If not—including non-items and
  `WillowItem` objects whose `DefinitionData` is `ItemDefinitionData` rather than `WeaponDefinitionData`—return
  `ValueIfNotMatched` cleanly.
- **`ValueIfNotMatched` evaluation order:** in read-only Off mode, when `ValueIfNotMatched` is a constant
  (`BaseValueConstant * BaseValueScaleConstant`), evaluating it before or after matching produces the exact same float
  and zero side effects. To match the real game when `ValueIfNotMatched` carries a `BaseValueAttribute` or
  `InitializationDefinition` (currently refused as `NotPorted` at `damage_type.rs:117`), validate `ValueIfNotMatched`
  before checking `DamageTypes` (so a non-constant `ValueIfNotMatched` refuses `NotPorted` even when an entry would
  match, matching native evaluation order).
- **Reference mode (`DT1`, `damage_type.rs:51`, `L132`, `L162`, `L186`):** `DamageTypeAttributeValueResolver` is no
  longer unread. Keeping `Reference` mode disabled until live-confirmed is a parity-policy boundary (`NotPorted`), not
  `NotRead`.

### 2.2 Residency and slotless stand-in boundaries (DT3–DT6)

**UNVERIFIED in the running game (high confidence).**

Neither `DamageTypeAttributeValueResolver.GetValue` nor `WillowWeapon.StaticGetWeaponDamageType` ever triggers a lazy
package load or dynamic object lookup. Every non-null reference (`resolver`, `context`, `WeaponTypeDefinition`,
`ElementalPartDefinition`) is read directly as a resident object in memory, and the damage type object itself is only
queried for its object name (name and instance number).

Therefore all four unloaded-handle checks through `loaded()` (`damage_type.rs:69`, called from `L134`, `L96`, `L100`,
and `L108`) and the slotless stand-in check (`damage_type.rs:75` via `eval.rs:280`) are host residency / definition
store boundaries, not unread native logic: reclassify them from `NotRead` to `NotPorted` while preserving the exact
read-only, zero-load refusal order.

---

## 3. `crates/ow-attr/src/storage.rs` (STG1–STG6)

### 3.1 Non-numeric properties carrying attribute flags (STG1, STG2, `storage.rs:425`, `L445`, `L453`)

**Cooked package census (exact counts across all nine script packages + `Startup.upk`):**

| Property class | Stack only | Stack + Notify | Plain only | Plain + Notify |
|---|---|---|---|---|
| `FloatAttributeProperty` | 226 | 1 | 227 | 0 |
| `FloatProperty` | 0 | 0 | 56 | 1 |
| `IntAttributeProperty` | 24 | 4 | 28 | 0 |
| `IntProperty` | 0 | 0 | 46 | 7 |
| `ByteAttributeProperty` | 2 | 0 | 2 | 0 |
| `ByteProperty` | 0 | 0 | 7 | 0 |
| `StructProperty` | 0 | 0 | **4** | 0 |
| All other `Property` subclasses (`BoolProperty`, `ObjectProperty`, `NameProperty`, `StrProperty`, `ArrayProperty`, `ClassProperty`, `ComponentProperty`, `InterfaceProperty`, `DelegateProperty`, `MapProperty`) | **0** | **0** | **0** | **0** |

The **4** flagged `StructProperty` exports are all plain-flagged (neither stack nor notify) and all have struct type
`Core.Object.Flag`:
- `GearboxFramework.MindTargetInfo.TargetOccludedBySmoke`
- `GearboxFramework.MindTargetInfo.TargetHasShotAtMeRecently`
- `WillowGame.PopulationOpportunityDen.Flag_ShouldRally`
- `WillowGame.WillowMind.LookAtPlayer`

**Exact native behavior across all 17 `Property` subclass virtual tables (UNVERIFIED in game, high confidence):**

Inspection of all 17 `Property` subclasses in `Borderlands2.exe` (`Property`, `FloatProperty`, `IntProperty`,
`ByteProperty`, `FloatAttributeProperty`, `IntAttributeProperty`, `ByteAttributeProperty`, `BoolProperty`,
`StructProperty`, `ObjectProperty`, `ClassProperty`, `ComponentProperty`, `InterfaceProperty`, `NameProperty`,
`StrProperty`, `ArrayProperty`, `DelegateProperty`) establishes:

1. **Only `FloatProperty`/`FloatAttributeProperty`, `IntProperty`/`IntAttributeProperty`, and
   `ByteProperty`/`ByteAttributeProperty`** override per-element stack recomputation and per-element plain modifier
   application; only the three `*AttributeProperty` classes override companion stack/base property lookup.
2. **Every other `Property` subclass** (including `BoolProperty` and `StructProperty`) inherits base `Property`'s
   defaults:
   - companion stack lookup returns `None`;
   - companion base lookup returns `None`;
   - per-element stack recomputation is an empty no-op;
   - per-element plain modifier application is an empty no-op.
3. **Result for every attribute operation on a non-float, non-int, non-byte property:**
   - **Read (`GetAttributeValue` / `GetAttributeValueByName` / `ObjectPropertyAttributeValueResolver`):** checks class
     cast flags strictly for `FloatProperty`, `IntProperty`, and `ByteProperty`; any other property class skips all
     three branches and **returns `0.0`** without writing.
   - **Stack-flagged (`STG1`, `storage.rs:445`):** companion stack lookup returns `None`, so `AddModifier` and
     `RemoveModifier` raise the fatal `"Modifier stack not found for attribute"` data error (`BadData`, already
     handled at `storage.rs:436-444` when companions are missing). Even if synthetic companions were attached in a test
     fixture, read returns `0.0` and recompute writes nothing.
   - **Plain-flagged (`STG2`, `storage.rs:453`, including the 4 `Core.Object.Flag` structs and any synthetic flagged
     `BoolProperty`):**
     - `AddModifier`: invokes the empty no-op apply handler (modifies zero bytes), sets `Actor.bNetDirty = true` if the
       owner is an `Actor` and the property carries the replicated (`Net`) property flag, fires `OnAttributeValueChanged`
       if the property carries the notify flag and notification is not suppressed, and **returns `true`**.
     - `RemoveModifier`: skips all modification and skips `OnAttributeValueChanged`, and **returns `true`**.
     - `SetAttributeBaseValue`: skips all write branches (none of float/int/byte match), sets `Actor.bNetDirty = true`
       if `Actor` and the property carries the replicated (`Net`) property flag, fires `OnAttributeValueChanged` if
       notifying and not suppressed, and **returns `true`**.

**Additional property-level findings discovered while reading the exact routines (UNVERIFIED in game):**
- **Plain `RemoveModifier` does NOT notify:** in `Object.RemoveModifier`, the plain-attribute branch returns `true`
  directly without calling the change-notification dispatcher (resolving the `UNVERIFIED` note in `storage.rs:315` and
  decision `2026-11-15-13`).
- **`AddModifier` on a `...BaseValue` plain companion:** when `AddModifier` modifies a plain-flagged property whose
  companion lookup returns a stack-flagged parent property (such as calling `AddModifier` by name on
  `InstantHitDamageBaseValue`), native code immediately recomputes that parent stack attribute and switches the
  notification target to the parent stack attribute (resolving the `UNVERIFIED` comment at `storage.rs:741`).
- **`Actor` replication dirty flag on attribute writes:** all 322 `Actor` subclasses share a post-write hook called
  right before `OnAttributeValueChanged` during `AddModifier`, `RemoveModifier` (stack), and `SetAttributeBaseValue`;
  if the modified property carries the replicated (`Net`) property flag, it sets `Actor.bNetDirty = true`. All 2,033
  non-`Actor` `Object` classes inherit an empty no-op for this hook.
- **Inherited property lookup confirmed (`NATIVE_ATTRIBUTES.md` Open item 1, `storage.rs:464`):** the property-name
  lookup helper shared by `Object.AddModifier`, `Object.RemoveModifier`, `Object.GetAttributeValueByName`, and
  `ObjectPropertyAttributeValueResolver` walks the class's superclass chain nearest declaration first.

### 3.2 Exhaustive map of all 8 `OnAttributeValueChanged` overrides (STG3–STG6, `storage.rs:597`, `L677`)

**UNVERIFIED in the running game (high confidence from an exhaustive sweep of all 2,355 `Object` and `Actor` class
virtual tables in `Borderlands2.exe`).**

Across the entire `Borderlands2.exe` executable (2,033 non-`Actor` `Object` virtual tables + 322 `Actor` subclass
virtual tables = **2,355** total):
- **2,328 virtual tables** inherit `Object`'s empty no-op for `OnAttributeValueChanged`.
- **Exactly 8 distinct overrides** exist in the entire game (27 virtual tables total, counting subclasses that inherit
  one of the 8 overrides without redefining it).
- Those 8 classes form an **exact 8-for-8 bijection** with the 8 classes owning all **13** notifying properties found in
  the cooked package census!
- **Neither `ResourcePool`'s four native subclasses** (`HealthResourcePool`, `ShieldResourcePool`, `AmmoResourcePool`,
  `ExperienceResourcePool`) **nor any subclass of `Skill`** overrides `OnAttributeValueChanged` again (closing the
  `UNVERIFIED` inheritance remark at `storage.rs:619`).

#### Complete table of all 8 overrides in `Borderlands2.exe`

| # | Class (and subclasses sharing it) | Notifying property name(s) | Exact native behavior (UNVERIFIED in game) | `ow-attr` implementation status |
|---|---|---|---|---|
| 1 | `Engine.ResourcePool` (`HealthResourcePool`, `ShieldResourcePool`, `AmmoResourcePool`, `ExperienceResourcePool`) | `CurrentValue` | Clamps `CurrentValue` to `[MinValue, MaxValue]` (min test first: if `CurrentValue < MinValue` -> `MinValue`, else if `CurrentValue >= MaxValue` -> `MaxValue`, else unchanged) | Already implemented in `storage.rs:634-667` |
| 2 | `WillowGame.Skill` (no native subclass override) | `Grade` | Sets `bForceRefreshModifiersNextTick = true` | Already implemented in `storage.rs:668-676` |
| 3 | `WillowGame.WillowWeapon` (+ 2 native subclasses) | `ClipSize` | Computes `avail = GetRemainingAmmo()` (below), then clamps `ReloadCnt = min(ReloadCnt, min(avail, ClipSize))` | **STG3:** implement directly (all reflected except `AmmoPool` slot lookup -> `NotPorted` only if pool lookup unavailable) |
| 4 | `WillowGame.WillowInteractiveObject` (+ 12 native subclasses) | `MaxHealth` | If `abs(Health - float(LastMaxHealth)) <= 0.0001` OR `float(MaxHealth) < Health`: sets `bNetDirty = true` and `Health = float(MaxHealth)`; then unconditionally sets `LastMaxHealth = MaxHealth` | **STG4:** implement directly (100% reflected) |
| 5 | `WillowGame.WillowPlayerReplicationInfo` | `bClassModIsBuffingTeamHealth`, `bClassModIsBuffingTeamShields`, `bClassModIsBuffingTeamGuns`, `bClassModIsBuffingTeamAmmo`, `bClassModIsBuffingTeamActionSkill` | Writes `bClassModIsBuffingTeam` equal to the integer sum of all 5 `bClassModIsBuffingTeam*` int properties | **STG4:** implement directly (100% reflected) |
| 6 | `WillowGame.WillowGameInfo` (`WillowCoopGameInfo`) | `ShopTimerRate` | Casts `GameReplicationInfo` to `WillowGameReplicationInfo`; if non-None, copies `GRI.ShopTimerRate = this.ShopTimerRate`, `GRI.SecondsUntilShopsReset = this.SecondsUntilShopsReset`, and sets `this.SecondsUntilShopTimerResend = 10.0` | **STG5:** implement directly (100% reflected) |
| 7 | `WillowGame.WillowInventoryManager` | `WeaponReadyMax`, `InventorySlotMax_Misc` | On `WeaponReadyMax`: invokes UnrealScript event `UnreadyExcessWeapons()` on self. On `InventorySlotMax_Misc`: casts `Owner` to `WillowPawn`, then `Owner.Controller` to `WillowPlayerController`; if non-None, runs achievement tracker (event type `12`, empty string, `InventorySlotMax_Misc`, `1`, `0`, `0`) and calls `ClientUnlockAchievement(id)` for each unlocked achievement (exact no-op when `Owner` is None or not a player-controlled `WillowPawn`) | **STG5:** exact no-op when `InventorySlotMax_Misc` has no player-controlled `WillowPawn` owner; otherwise return typed host action or `NotPorted` (below VM / achievement layer) |
| 8 | `WillowGame.WillowPlayerPawn` | `UseInjuredDefinitionOverride` | If `Mesh != None`: queries `Mesh`'s anim tree for every `WillowAnimNodeBlendSwitch` node named `"InjuredOverride"` and sets `node.DesiredSwitch = node.ChildSwitches[0]` when `UseInjuredDefinitionOverride >= 1`, else `node.ChildSwitches[1]`. Exact no-op when `Mesh == None` | **STG5:** exact no-op when `Mesh == None`; when `Mesh != None`, return typed host action or `NotPorted` (below animation-tree layer) |
| — | **All other 2,328 `Object` / `Actor` classes** | *(any)* | Inherit `Object`'s empty no-op | **STG6:** return `NoEffect`; retire `NotRead` from `Notified` |

#### Behavioral contracts for overrides 3, 4, 5, 6, 7, and 8

- **`WillowWeapon` (`ClipSize`, STG3):**
  - **Inputs:** receiver `WillowWeapon` (`ClipSize`, `ReloadCnt`, `InvManager`, `AmmoPool`, `bUseOverheatBehavior`,
    `StoredAmmo`, `OverheatAmmo`) and changed property name.
  - **Observable results:**
    - Any property other than `ClipSize`: no-op.
    - `ClipSize`: determines available ammo `avail` (`GetRemainingAmmo`) in priority order:
      - `ClipSize` when `InvManager != None` and `InvManager.bInfiniteAmmo` is true;
      - else `(int)Pool.CurrentValue` (truncating float toward zero) when `AmmoPool` (`Actor.ResourcePoolReference`:
        `PoolManager`, `PoolIndex`, `PoolGUID`, `Pool`) resolves to a valid live pool (`PoolManager != None`,
        `PoolIndex < 16`, `PoolManager.ResourcePools[PoolIndex]` non-None with matching `PoolGUID`);
      - else `StoredAmmo` when `bUseOverheatBehavior` is false;
      - else `OverheatAmmo`.
    - Sets `ReloadCnt = min(ReloadCnt, min(avail, ClipSize))`.
  - **Side effects and observable ordering constraints:** only ever reduces `ReloadCnt` (never increases `ReloadCnt`
    when `ClipSize` grows) and modifies no other fields.
- **`WillowInteractiveObject` (`MaxHealth`, STG4):**
  - **Inputs:** receiver `WillowInteractiveObject` (`Health`, `MaxHealth`, `LastMaxHealth`, `bNetDirty`) and changed
    property name.
  - **Observable results & side effects:** on `MaxHealth`, if `abs(Health - float(LastMaxHealth)) <= 0.0001` in single
    precision (object was still at full health relative to its prior max) OR `float(MaxHealth) < Health` (new max
    dropped below current health), sets `Actor.bNetDirty = true` and `Health = float(MaxHealth)`; then unconditionally
    writes `LastMaxHealth = MaxHealth`. No-op for other properties.
- **`WillowPlayerReplicationInfo` (`bClassModIsBuffingTeam*`, STG4):**
  - **Inputs:** receiver `WillowPlayerReplicationInfo` and changed property name matching any of the five `IntProperty`
    flags (`bClassModIsBuffingTeamHealth`, `bClassModIsBuffingTeamShields`, `bClassModIsBuffingTeamGuns`,
    `bClassModIsBuffingTeamAmmo`, `bClassModIsBuffingTeamActionSkill`).
  - **Observable results & side effects:** writes `bClassModIsBuffingTeam` equal to the 32-bit integer sum of all five
    properties. No-op for other properties.
- **`WillowGameInfo` (`ShopTimerRate`, STG5):**
  - **Inputs:** receiver `WillowGameInfo` (`GameReplicationInfo`, `ShopTimerRate`, `SecondsUntilShopsReset`,
    `SecondsUntilShopTimerResend`) and changed property name.
  - **Observable results & side effects:** on `ShopTimerRate`, when `GameInfo.GameReplicationInfo` is non-None and
    derives from `WillowGameReplicationInfo`, copies `ShopTimerRate` and `SecondsUntilShopsReset` onto that
    `WillowGameReplicationInfo` and sets `WillowGameInfo.SecondsUntilShopTimerResend = 10.0`. Exact no-op when
    `GameReplicationInfo` is `None` or not a `WillowGameReplicationInfo`, or for other properties.
- **`WillowInventoryManager` (`WeaponReadyMax`, `InventorySlotMax_Misc`, STG5):**
  - **Inputs:** receiver `WillowInventoryManager` (`Owner`, `InventorySlotMax_Misc`) and changed property name.
  - **Observable results & side effects:**
    - `WeaponReadyMax`: dispatches UnrealScript event `UnreadyExcessWeapons()` with no arguments on self. Because
      `ow-attr` sits below `ow-vm` (architecture R2), `owner_notification` cannot invoke script directly: either return
      a dedicated `Notified` variant (for the `AttrWorld` caller above `ow-attr` to dispatch `UnreadyExcessWeapons` or
      refuse `NotPorted` if script dispatch is unavailable) or treat it as `NotPorted`.
    - `InventorySlotMax_Misc`: when `Owner` is `None`, not a `WillowPawn`, or its `Controller` is not a
      `WillowPlayerController`, exact no-op (`NoEffect`). Otherwise evaluates achievement progress (event type `12`,
      empty string, `InventorySlotMax_Misc`, `1`, `0`, `0`) and invokes `ClientUnlockAchievement(id)` on
      `WillowPlayerController` for any unlocked achievement (`NotPorted` in headless hosts without the achievement
      layer).
    - No-op for other properties.
- **`WillowPlayerPawn` (`UseInjuredDefinitionOverride`, STG5):**
  - **Inputs:** receiver `WillowPlayerPawn` (`Mesh`, `UseInjuredDefinitionOverride`) and changed property name.
  - **Observable results & side effects:** on `UseInjuredDefinitionOverride`, exact no-op (`NoEffect`) when `Pawn.Mesh
    == None`. When `Pawn.Mesh != None`, updates every `WillowAnimNodeBlendSwitch` node named `"InjuredOverride"` in
    `Mesh`'s animation tree to `DesiredSwitch = ChildSwitches[0]` when `UseInjuredDefinitionOverride >= 1`, else
    `ChildSwitches[1]`. In `ow-attr` (below the animation layer), return a dedicated `Notified` variant or `NotPorted`
    when `Mesh != None`. No-op for other properties.

---

## 4. Unit-test impact for the implementer lane

1. **`crates/ow-attr/src/value_resolvers/damage_type_tests.rs`:**
   - `a_non_item_context_is_not_read` (`L169-175`): update to assert that a non-`WillowWeapon` context returns
     `ValueIfNotMatched` cleanly (and add a test verifying a `WillowItem` with `ItemDefinitionData` also returns
     `ValueIfNotMatched`).
   - Unloaded handle tests (`L259`, `L282`, `L291`) and slotless stand-in test (`L457`): update expected missing kind
     from `NotRead` to `NotPorted` (zero writes and zero loads preserved).
   - Reference-mode tests (`L362-367`, `L428`): update expected missing kind from `NotRead` to `NotPorted` if
     `Reference` remains policy-gated until live-confirmed (or test Reference evaluation if enabled).
   - Add a test confirming that a non-constant `ValueIfNotMatched` refuses `NotPorted` even when the weapon matches a
     `DamageTypes` entry (matching native pre-evaluation order).
2. **`crates/ow-attr/src/storage.rs` (inline tests) and `crates/ow-attr/src/effects.rs` (`L1322`):**
   - `an_attribute_flag_on_a_bool_is_not_read` (`storage.rs:763-781`): update to assert the decoded native behavior:
     plain-flagged non-numeric property returns `0.0` on read and succeeds as a write-free no-op on add/remove/set-base
     (and add a test for a plain-flagged `StructProperty` like `Object.Flag`, plus a stack-flagged non-numeric property
     without companions returning `BadData`).
   - `the_owner_notification_of_an_unknown_owner_is_not_read` (`storage.rs:838-862`) and `effects.rs:1322` (`ClipSize`
     on a `WillowWeapon`):
     - `effects.rs:1322` tests `ClipSize` on a `WillowWeapon`: update to assert the new `WillowWeapon` `ClipSize` clamp
       behavior (`ReloadCnt` clamped to `min(avail, ClipSize)`) instead of `Notified` `NotRead`!
     - `storage.rs:838`: split into (a) an arbitrary class (e.g. a non-overriding `Object` or `Actor`) returning
       `NoEffect`, and (b) unit tests covering the newly decoded overrides (`WillowWeapon.ClipSize`,
       `WillowInteractiveObject.MaxHealth`, `WillowPlayerReplicationInfo.bClassModIsBuffingTeam*`,
       `WillowGameInfo.ShopTimerRate`, `WillowInventoryManager` no-op vs event/achievement boundary, and
       `WillowPlayerPawn` `Mesh == None` no-op vs `Mesh != None` boundary).
   - If the implementer also adopts the plain-remove no-notify or `...BaseValue` stack-recompute cross-check findings
     from section 3.1, note that `storage.rs:744` (`by_name_the_base_companion_is_a_plain_attribute`) and plain-remove
     notification tests should be updated in lockstep under a small code decision if behavior changes.

---

## 5. Live bl-sdk confirmation checks (not yet run)

1. **`DamageTypeAttributeValueResolver` non-weapon context:** evaluate a `DamageTypeAttributeValueResolver` attribute
   against a non-weapon context (e.g., `WillowPlayerPawn` or `WillowShield`) and confirm it returns `ValueIfNotMatched`
   without crashing or erroring.
2. **Non-numeric plain attribute (`Object.Flag`):** call `GetAttributeValueByName` and `AddModifier` on
   `WillowMind.LookAtPlayer` (a plain-flagged `StructProperty`) and confirm `GetAttributeValueByName` returns `0.0` and
   `AddModifier` returns `true` without mutating the `Flag` bytes.
3. **`WillowWeapon.ClipSize` notification:** reduce `ClipSize` via a negative modifier on a loaded weapon whose
   `ReloadCnt` exceeds the new `ClipSize` and verify `ReloadCnt` is immediately clamped to `min(avail, ClipSize)`.
4. **`WillowInteractiveObject.MaxHealth` notification:** modify `MaxHealth` on a full-health vs damaged
   `WillowInteractiveObject` and confirm `Health` tracks `MaxHealth` when within `0.0001` of `LastMaxHealth` or above
   the new `MaxHealth`, and `LastMaxHealth` always updates.
5. **`WillowPlayerReplicationInfo` team-buff count:** modify `bClassModIsBuffingTeamHealth` and
   `bClassModIsBuffingTeamShields` via `AddModifier` and verify `bClassModIsBuffingTeam` updates to the exact sum of all
   five `bClassModIsBuffingTeam*` counters.
6. **`WillowGameInfo.ShopTimerRate` notification:** modify `ShopTimerRate` on `WillowGameInfo` and confirm
   `WillowGameReplicationInfo.ShopTimerRate` and `SecondsUntilShopsReset` update and `SecondsUntilShopTimerResend`
   resets to `10.0`.
7. **`WillowInventoryManager.WeaponReadyMax` notification:** lower `WeaponReadyMax` below the number of readied
   weapons and verify `UnreadyExcessWeapons()` runs immediately.
