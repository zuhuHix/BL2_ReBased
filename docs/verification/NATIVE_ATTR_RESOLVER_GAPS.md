# Native attribute resolver gaps in `ow-attr` (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-ATTR-RESOLVER-GAPS` (decision `2026-12-04-38`), the
analyst half of the clean room: **another lane implements this note.** Raw Ghidra output and local scripts stay under
ignored `local/analysis/attr-resolver-gaps/`. This note is written strictly in our own words: no decompiler output,
pseudo-code, addresses, byte offsets, storage widths, vtable indices, or listing structure. **Every rule here is
UNVERIFIED in the running game**, because no live session was run.

**Why.** Six files in `crates/ow-attr/` still carry `NotYet` (`NotRead`) guards for native rules needed by Maya's guns,
shields, class mods, grenade mods, skills, and Sanctuary combat:

1. `context_resolvers/inventory.rs`: which `IBodyPawn` accessor `EquippedInventoryAttributeContextResolver` calls, and
   how `WillowPawn` and `WillowVehicleBase` hierarchies implement `IBodyPawn`.
2. `value_resolvers/attribute_slot_effect.rs`: exact slot selection and evaluation rules in
   `AttributeSlotEffectAttributeValueResolver` and `IAttributeSlotEffectProvider`.
3. `value_resolvers/resource_pool_state.rs`: exact comparison rules for each `EResourcePoolState` state in
   `ResourcePoolStateAttributeValueResolver` and `ResourcePool.IsResourcePoolInState`.
4. `value_resolvers/targetable.rs`: remaining unread `ITargetable.IsChampion` and
   `BaseBalanceDefinition.DoesSpawnChampion` classes, plus the write virtuals on `TargetableAttributeValueResolver`.
5. `value_resolvers/noun.rs`: open step 3 of `NATIVE_NOUN_ATTRIBUTES.md` section 10.5 (`WillowMind` and every remaining
   subclass of the four `INounAttributeProvider` classes).
6. `value_resolvers/object_property.rs`: exact fallback for plain (non-attribute) properties, missing properties,
   superclass lookup order, and `ReadOnlyObjectPropertyAttributeValueResolver`.

## 1. Evidence and provenance

- **bl-sdk live reads:** none (no real-game session was granted).
- **Cooked packages** (local `tools/ghidra/class_layout.py` over the nine script packages plus `Startup.upk`): class
  hierarchies, enum definitions, native interface-table property declarations, and fitted field layouts (`UNVERIFIED`
  in game).
- **Native executable** (Ghidra 12.1.4 headless, read-only, under the machine lock):
  - `AttributeDefinitionBase` chain walks and all five value-resolver virtuals (get, get-base, add, remove, set-base) on
    each resolver class;
  - `EquippedInventoryAttributeContextResolver.GetAttributeContext`, the `IBodyPawn` script execs on `WillowPawn` and
    `WillowVehicleBase`, and the `IBodyPawn` native interface tables of every native subclass in both hierarchies;
  - `AttributeSlotEffectAttributeValueResolver` virtuals, `WillowInventory` slot execs and
    `IAttributeSlotEffectProvider` interface methods, and `GetInventoryDefinition` across every native subclass of
    `WillowInventory`;
  - `ResourcePoolStateAttributeValueResolver` virtuals and `ResourcePool.IsResourcePoolInState` across `ResourcePool`
    and all four subclasses (`HealthResourcePool`, `ShieldResourcePool`, `AmmoResourcePool`, `ExperienceResourcePool`),
    including the exact double-precision tolerance constant;
  - `TargetableAttributeValueResolver` virtuals, `ITargetable.IsChampion` across every native subclass of `Pawn`,
    `WillowInteractiveObject`, and `WillowProjectile`, and `BaseBalanceDefinition.DoesSpawnChampion` across all nine
    balance-definition classes;
  - `INounAttributeProvider` interface methods across `WillowMind` and every remaining native subclass of `WillowPawn`,
    `GearboxMind`, `WillowWeapon`, and `WillowPlayerReplicationInfo`;
  - `ObjectPropertyAttributeValueResolver` and `ReadOnlyObjectPropertyAttributeValueResolver` virtuals,
    `UObject.GetAttributeValueByName` / `AddModifier` / `RemoveModifier`, and the shared property-lookup iterator.

## 2. Gap 1: `EquippedInventoryAttributeContextResolver` and `IBodyPawn` (`inventory.rs`)

### 2.1 Which `IBodyPawn` accessor is called

`WillowGame.EquippedInventoryAttributeContextResolver` has no script override; its native `GetAttributeContext` virtual
executes in this order:

1. If the source object is `None`, return `None`.
2. If the source is a `WillowGame.WillowEquipAbleItem` (or any subclass, by class ancestry), return the source itself
   immediately. `EquipmentLocation` is not read on this path, and whether the item is currently equipped is not checked.
3. Otherwise, ask the source for its native `WillowGame.IBodyPawn` interface table. A source with no native `IBodyPawn`
   table (including any script-only implementation) fails the cast and returns `None`.
4. Call **`IBodyPawn.GetAWillowPawn()`** on the source — not `GetAWillowPlayerPawn()` and not `GetAWillowAIPawn()`. If
   `GetAWillowPawn()` returns `None`, return `None`.
5. Index the returned `WillowPawn`'s fixed four-slot array `EquippedItems` by the resolver's `EquipmentLocation` byte
   (`WillowDeclarations.EEquipmentLoc`: `0` `EQUIPLOC_Shield`, `1` `EQUIPLOC_GrenadeMod`, `2` `EQUIPLOC_ClassMod`, `3`
   `EQUIPLOC_Artifact`, `4` `EQUIPLOC_None`, `5` `EQUIPLOC_MAX`) and return that element (or `None` if the slot is
   empty). The native body does not range-check `EquipmentLocation` before indexing.

This settles the open accessor question in `NATIVE_INVENTORY_CONTEXT.md` section 4 (`UNVERIFIED` in game).

### 2.2 Every native `IBodyPawn` implementation

Across the nine cooked script packages, only two class hierarchies carry a native `IBodyPawn` table:
`WillowGame.WillowPawn` and `WillowGame.WillowVehicleBase`. No controller (`WillowPlayerController`, `WillowMind`,
`GearboxMind`), weapon (`WillowWeapon`), item (`WillowItem`), interactive object, projectile, or base `Pawn` /
`GearboxPawn` / `Vehicle` / `SVehicle` carries one.

| Class hierarchy | Native subclasses checked | `GetAWillowPawn()` | `GetAWillowPlayerPawn()` | `GetAWillowAIPawn()` |
|---|---|---|---|---|
| `WillowGame.WillowPawn` | `WillowPawn` | self | `None` | `None` |
| `WillowGame.WillowPlayerPawn` | `WillowPlayerPawn` | self | self | `None` |
| `WillowGame.WillowAIPawn` | `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor` | self | `None` | self |
| `WillowGame.WillowVehicleBase` | `WillowVehicleBase`, `WillowVehicle`, `WillowWeaponPawn`, `WillowVehicle_WheeledVehicle`, `WillowVehicle_ChopperVehicle`, `WillowVehicle_FlyingVehicle`, `WillowVehicle_Tank` (plus script-only `WillowVehicle_Turret`) | cast `Driver` to native `IBodyPawn` and forward to `Driver.GetAWillowPawn()`, else `None` | same, forwarding to `Driver.GetAWillowPlayerPawn()`, else `None` | same, forwarding to `Driver.GetAWillowAIPawn()`, else `None` |

Because `EquippedInventoryAttributeContextResolver` calls `GetAWillowPawn()`:
- Any `WillowPawn` (player, AI, crane, or deployable turret) resolves to its own `EquippedItems[EquipmentLocation]`.
- Any `WillowVehicleBase` (vehicle or weapon pawn) forwards through `Engine.Vehicle.Driver`: if a `WillowPawn` is
  driving, the resolver returns that driver's `EquippedItems[EquipmentLocation]`; if `Driver` is `None` or not an
  `IBodyPawn`, it returns `None`.
- Any `WillowWeapon`, controller, or other non-`IBodyPawn` source returns `None`.

### 2.3 Note on `InventoryAttributeContextResolver`

`WillowGame.InventoryAttributeContextResolver.GetAttributeContext` is UnrealScript (`NATIVE_INVENTORY_CONTEXT.md`
section 2) and does not call `IBodyPawn`. Its native helper `WillowInventoryManager.ItemActors` was re-checked: when
`BaseClass` is `None`, the iterator falls back to a cached class from `Engine` (not decoded by name; this resolver
always passes `WillowItem`), walks `ItemChain` following each entry's `Inventory` link, checks `bReadied` when
`bOnlyReadied` is set, and stops after more than 100 skipped entries. `ParityMode::Off` already executes this resolver
through script (`AttrWorld::script_context`), and `ParityMode::Reference` remains unchanged.

### 2.4 Proposed `ParityMode::Off` contract (`inventory.rs`)

Write-free after any existing resolver load (no new loads on the source, driver, or item):

1. `source` is `None`: return `Ok(None)`.
2. Load the resolver if unloaded (`ensure_loaded`, honoring `load_free`).
3. If `source` is `WillowGame.WillowEquipAbleItem` (by `is_a`): return `Ok(Some(source))` without reading
   `EquipmentLocation` (preserves current rule and matches native).
4. Determine whether `source` implements native `WillowGame.IBodyPawn` by class ancestry (`WillowGame.WillowPawn` or
   `WillowGame.WillowVehicleBase`), keeping `NotYet` (`NotRead`) if the ancestry ends at an unknown native stand-in
   class. If neither ancestry matches: return `Ok(None)`.
5. Resolve the `WillowPawn` through `GetAWillowPawn()`:
   - On a `WillowPawn` subclass: the target pawn is `source`.
   - On a `WillowVehicleBase` subclass: read `Driver` on the vehicle (refusing with `NotYet` (`NotRead`) if the vehicle
     is unloaded/slotless or if `Driver` is an unloaded handle; `BadData` if `Driver` is missing or not an object
     reference). Follow `Driver` through `GetAWillowPawn()` with a cycle guard (for example a small step bound such as
     16 hops, returning `BadData` on a driver cycle). If `Driver` is `None` or lacks `IBodyPawn`, return `Ok(None)`.
6. Read `EquipmentLocation` (byte, else `BadData`). If `location >= 4` (`EQUIPLOC_None`, `EQUIPLOC_MAX`, or above),
   return `AttrError::BadData` rather than indexing past the four-slot array (AGENTS.md rule 5).
7. Read `EquippedItems[location]` on the resolved `WillowPawn` (verify `EquippedItems` is declared as a four-element
   object array, else `BadData`; refuse if the resolved pawn is unloaded/slotless) and return `Ok(item)`.

`ParityMode::Reference` stays unchanged (`EngineQuery::EquippedInventory`).

## 3. Gap 2: `AttributeSlotEffectAttributeValueResolver` (`attribute_slot_effect.rs`)

### 3.1 Native resolver rule

`WillowGame.AttributeSlotEffectAttributeValueResolver` declares `SlotProperty`
(`EAttributeSlotEffectProperty`: `0` `ATTRSLOTEFFECTPROP_Grade`, `1` `ATTRSLOTEFFECTPROP_ComputedModifierValue`, `2`
`ATTRSLOTEFFECTPROP_MAX`) and `SlotName` (name).

- **`GetValue(context, previous)`** (ignores `previous`):
  1. Cast `context` to native `Engine.IAttributeSlotEffectProvider`. If `context` is `None` or lacks a native
     `IAttributeSlotEffectProvider` table, return `0.0`.
  2. If `SlotName` is `NAME_None` (zero index and zero number), return `0.0`.
  3. If `SlotProperty` is `0` (`ATTRSLOTEFFECTPROP_Grade`), call `IAttributeSlotEffectProvider.GetAttributeSlotGrade`
     with `SlotName` and convert the returned signed integer to single-precision float.
  4. If `SlotProperty` is `1` (`ATTRSLOTEFFECTPROP_ComputedModifierValue`), call
     `IAttributeSlotEffectProvider.GetAttributeSlotModifierValue` with `SlotName` and return the single-precision float.
  5. For any other `SlotProperty` value (including `2` `ATTRSLOTEFFECTPROP_MAX` or higher), return `0.0`.
- **`GetBaseValue`**: forwards to `GetValue`.
- **`AddModifier`, `RemoveModifier`, `SetBaseValue`**: all point to the shared refuse-false stub (return `false`, write
  nothing).

### 3.2 `IAttributeSlotEffectProvider` and `WillowInventory` slot selection

Across the nine cooked script packages, only `Engine.WillowInventory` (and its 14 subclasses: `Weapon`, `WillowWeapon`,
`WillowVehicleWeapon`, `WillowTurretWeapon`, `WillowBuzzAxeWeapon`, `WillowItem`, `WillowEquipAbleItem`,
`WillowShield`, `WillowGrenadeMod`, `WillowClassMod`, `WillowArtifact`, `WillowMissionItem`, `WillowUsableItem`,
`WillowUsableCustomizationItem`) carries a native `IAttributeSlotEffectProvider` table. All 15 classes share the same
two interface methods:

- **`GetAttributeSlotGrade(SlotName)`**: calls `GetAttributeSlotIndex(SlotName)`. If the index lies in `0..19`, returns
  `AttributeSlots[index].EffectGrade` (signed integer); otherwise returns `0`.
- **`GetAttributeSlotModifierValue(SlotName)`**: calls `GetAttributeSlotIndex(SlotName)`. If the index lies in `0..19`,
  returns `AttributeSlots[index].ComputedModifierValue` (single-precision float); otherwise returns `0.0`.

**Exact slot selection in `WillowInventory.GetAttributeSlotIndex(SlotName)`:**

1. Obtain the inventory's definition through virtual `GetInventoryDefinition()`:
   - `WillowWeapon` (and `WillowVehicleWeapon`, `WillowTurretWeapon`, script-only `WillowBuzzAxeWeapon`): returns
     `DefinitionData.WeaponTypeDefinition` (`UNVERIFIED` fitted layout match).
   - `WillowItem` (and `WillowEquipAbleItem`, `WillowShield`, `WillowGrenadeMod`, `WillowClassMod`, `WillowArtifact`,
     `WillowMissionItem`, `WillowUsableItem`, `WillowUsableCustomizationItem`): returns `DefinitionData.ItemDefinition`
     (`UNVERIFIED` fitted layout match).
   - Base `Engine.WillowInventory` and `Engine.Weapon`: logs a pure-virtual error naming
     `AWillowInventory::GetInventoryDefinition` and returns `None`.
2. Determine the search limit `max_slots`:
   - If the definition is `None`, `max_slots = 0` (no slot can match; returns `-1`).
   - Otherwise read `AttributeSlotMaxActivated` (signed integer) from that definition: if it lies in `1..=19`,
     `max_slots` is that value; otherwise (`<= 0` or `> 19`), `max_slots = 19` (confirming
     `NATIVE_INIT_ATTRIBUTE_SLOTS.md`).
3. If `SlotName` is `NAME_None` or `max_slots <= 0`, return `-1`.
4. Scan `AttributeSlots[0 .. max_slots]` in ascending index order. Return the **first** index whose `SlotName` equals
   the requested `SlotName` (exact name equality, number suffix included) **and** whose `bActivated` bool is true.
5. If no slot matches, return `-1`.

**What the resolver does not do:** it does not recompute `ComputedModifierValue` (it reads the stored field populated
earlier by `InitializeAttributeSlots` or replication, `NATIVE_INIT_ATTRIBUTE_SLOTS.md` section 5), and it does not
filter by `bExternalSlot`, `bRunEffectsAsSkill`, or `ConstraintAttribute`.

### 3.3 Proposed `ParityMode::Off` contract (`attribute_slot_effect.rs`)

Write-free and load-free on the context/definition (resolver fields read via existing `required` check; `base_value`
forwards to `value`; `storage` returns `Ok(None)`):

1. Read `SlotName` (name) and `SlotProperty` (byte), else `BadData`.
2. **Enum-range handling (Hub ruling requested, R1):** native returns `0.0` for `SlotProperty >= 2`, whereas existing
   `attribute_slot_effect.rs` returns `BadData` for `SlotProperty >= 2`. Recommend matching native (`0.0` for
   `SlotProperty >= 2`, mirroring `targetable.rs`'s `ValueToResolve != 0 -> 0.0`) in Off, or keep `BadData` if the hub
   prefers stricter schema validation. (When `SlotName` is `NAME_None`, return `Ok(0.0)`.)
3. Check whether `context` is an `Engine.WillowInventory` subclass (refusing with `NotYet` (`NotRead`) if the class
   chain cannot be walked to `Core.Object` or hits an unknown native stand-in). If not a `WillowInventory`, return
   `Ok(0.0)`.
4. Verify `context` is resident (not an unloaded/failed store handle or slotless stand-in); otherwise refuse with
   `NotYet` (`NotRead`).
5. Resolve the inventory definition by class ancestry:
   - `WillowGame.WillowWeapon` subclass: read `DefinitionData.WeaponTypeDefinition` (else `BadData`).
   - `WillowGame.WillowItem` subclass: read `DefinitionData.ItemDefinition` (else `BadData`).
   - Bare `Engine.WillowInventory` or `Engine.Weapon`: return `Ok(0.0)` (matching native's `None` definition fallback;
     or `BadData` if preferred — recommend `Ok(0.0)`).
   - Any other unexpected subclass: `NotYet` (`NotRead`).
6. If the definition is `None`, return `Ok(0.0)`. If the definition is an unloaded/failed store handle or slotless
   stand-in, refuse with `NotYet` (`NotRead`) (do not lazy-load inside a read-only value resolver).
7. Read `AttributeSlotMaxActivated` (int, else `BadData`) on the definition; compute `max_slots` as `raw` if `1..=19`,
   else `19`.
8. Scan `AttributeSlots[0 .. max_slots]` (fixed array of 19 `AttributeSlotData` structs, else `BadData`) in order for
   the first slot with `SlotName == target` and `bActivated == true`.
9. If no slot matches, return `Ok(0.0)`. Otherwise:
   - `SlotProperty == 0`: return `Ok(slot.EffectGrade as f32)`.
   - `SlotProperty == 1`: return `Ok(slot.ComputedModifierValue)`.

`ParityMode::Reference` stays unchanged (or can keep its `NotRead` until explicitly widened; note C++ had no slot-effect
value resolver).

## 4. Gap 3: `ResourcePoolStateAttributeValueResolver` (`resource_pool_state.rs`)

### 4.1 Native resolver and `ResourcePool.IsResourcePoolInState`

`WillowGame.ResourcePoolStateAttributeValueResolver` declares `PoolState` (`Engine.ResourcePool.EResourcePoolState`:
`0` `RPS_Depleted`, `1` `RPS_Filled`, `2` `RPS_Regenerating`, `3` `RPS_MAX`).

- **`GetValue(context, previous)`** (ignores `previous`):
  1. Cast `context` to `Engine.ResourcePool` (class ancestry check). If `context` is `None` or not a `ResourcePool`
     subclass, return `0.0`.
  2. Call `ResourcePool.IsResourcePoolInState(PoolState)`. Return `1.0` if non-zero, else `0.0`.
- **`GetBaseValue`**: forwards to `GetValue`.
- **`AddModifier`, `RemoveModifier`, `SetBaseValue`**: all point to the shared refuse-false stub (return `false`, write
  nothing).

**`ResourcePool.IsResourcePoolInState(State)`** is identical across `Engine.ResourcePool` and all four cooked subclasses
(`Engine.HealthResourcePool`, `WillowGame.ShieldResourcePool`, `WillowGame.AmmoResourcePool`,
`WillowGame.ExperienceResourcePool`). None of the four subclasses overrides it.

Before branching on `State`, it reads `MaxValue` (single-precision float) and follows `Definition`
(`ResourcePoolDefinition`) -> `Resource` (`ResourceDefinition`) -> `bIntegerOnlyUpdates` (bool, `UNVERIFIED` fitted
layout match):
- If `bIntegerOnlyUpdates` is true, compute `effective_max` by truncating `MaxValue` toward zero to a signed integer and
  converting back to single-precision float.
- Otherwise, `effective_max = MaxValue`.
- Native dereferences `Definition` and `Definition.Resource` without null checks.

Then it tests `State` using exact IEEE-754 double-precision tolerance **`0.0001`** (`1e-4` as double):

| `PoolState` | Enum name | Exact native condition (single-precision subtraction/abs promoted to double for `< 0.0001`) | Notes |
|---|---|---|---|
| `0` | `RPS_Depleted` | `double(abs(CurrentValue - MinValue)) < 0.0001` **and** `CurrentValue < MaxValue` (raw `MaxValue`, single-precision) | Strict inequalities on both tests; NaN in any operand yields false. A zero-span pool (`MinValue == MaxValue == CurrentValue`) is **not** depleted. |
| `1` | `RPS_Filled` | `double(abs(CurrentValue - effective_max)) < 0.0001` | Uses integer-truncated `effective_max` when `bIntegerOnlyUpdates` is true. Strict `<`; NaN yields false. |
| `2` | `RPS_Regenerating` | `IsRegenerating != 0` | Reads `ResourcePool.IsRegenerating` (signed integer field, non-zero is true). Does not inspect `WasRegenerating`, `RegenerationDisabled`, or regen rate properties directly. |
| `>= 3` | `RPS_MAX` or out of range | always false (`0.0`) | No error in native. |

Notice the subtle asymmetry between `RPS_Depleted` and `RPS_Filled`:
- `RPS_Filled` compares `CurrentValue` against `effective_max` (truncated to integer when `bIntegerOnlyUpdates` is set,
  which applies to ammo pools whose `MaxValue` can be scaled to fractional floats by skills/relics).
- `RPS_Depleted` compares `CurrentValue` against raw `MinValue` and raw `MaxValue` (without integer truncation), and
  requires `CurrentValue < MaxValue` so a disabled/zero-capacity pool is not treated as depleted.

### 4.2 Proposed `ParityMode::Off` contract (`resource_pool_state.rs`)

Write-free and load-free on context/definitions (`base_value` forwards to `value`; `storage` returns `Ok(None)`):

1. Read `PoolState` (byte, else `BadData`).
2. **Enum-range handling (Hub ruling requested, R1):** native returns `0.0` for `PoolState >= 3` (`RPS_MAX` or above),
   whereas existing `resource_pool_state.rs` returns `BadData`. Recommend matching native (`Ok(0.0)` for
   `PoolState >= 3`) in Off, or keeping `BadData` per hub decision.
3. Check whether `context` is an `Engine.ResourcePool` subclass (refusing with `NotYet` (`NotRead`) if the class chain
   stops at an unknown stand-in). If not a `ResourcePool`, return `Ok(0.0)`.
4. Verify `context` is resident; otherwise refuse with `NotYet` (`NotRead`).
5. Read `MaxValue`, `MinValue`, `CurrentValue` (floats) and `IsRegenerating` (int), else `BadData`.
6. Resolve `bIntegerOnlyUpdates` for `effective_max`:
   - Read `Definition` (object, else `BadData`). If `Definition` is `None`, native would dereference null — refuse with
     `AttrError::BadData` (missing `ResourcePool.Definition`). If `Definition` is unloaded/failed/slotless, refuse with
     `NotYet` (`NotRead`).
   - Read `Definition.Resource` (object, else `BadData`). If `None`, return `AttrError::BadData` (missing
     `ResourcePoolDefinition.Resource`). If unloaded/failed/slotless, refuse with `NotYet` (`NotRead`).
   - Read `Resource.bIntegerOnlyUpdates` (bool, else `BadData`).
   - *(Note: reading `Definition` and `Resource` unconditionally for states `0`, `1`, and `2` matches native's execution
     order, where the dereference happens before the state switch. If the hub prefers skipping `Definition`/`Resource`
     reads for `RPS_Depleted` and `RPS_Regenerating` so synthetic pools without definitions can test those states, that
     can be decided as an Off-only ergonomic choice — document clearly if taken.)*
7. Evaluate the table above (`0` -> `RPS_Depleted`, `1` -> `RPS_Filled`, `2` -> `RPS_Regenerating`), returning `1.0` for
   true and `0.0` for false.

`ParityMode::Reference` keeps its existing `NotRead` (C++ has no `ResourcePoolStateAttributeValueResolver`).

## 5. Gap 4: `TargetableAttributeValueResolver` remaining gaps (`targetable.rs`)

`NATIVE_TARGETABLE_RESOLVER.md` left three areas unread: (a) add/remove/set-base virtuals, (b) `ITargetable.IsChampion`
on `GearboxPawn`, vehicles, interactive objects, and projectiles, and (c) `BaseBalanceDefinition.DoesSpawnChampion` on
the remaining balance classes. All three are now completely read across every cooked class:

### 5.1 Enum and write virtuals

- `TargetableAttributeValueResolver.ETargetableValue` has only two entries: `0` (`TARGETABLE_IsChampion`) and `1`
  (`TARGETABLE_MAX`). No other condition attribute exists on this resolver class; any byte other than `0` returns `0.0`.
- `AddModifier`, `RemoveModifier`, and `SetBaseValue` all point to the shared refuse-false stub (return `false`, write
  nothing). In `ParityMode::Off`, `storage()` should return `Ok(None)` instead of `NotYet` (`NotRead`).
  `ParityMode::Reference` keeps `NotYet` (`NotPorted`) because the C++ stand-in has no write.

### 5.2 Complete `ITargetable.IsChampion` table (every native `ITargetable` class)

Every class across all three native `ITargetable` hierarchies (`Engine.Pawn`, `WillowGame.WillowInteractiveObject`,
`WillowGame.WillowProjectile`) has been inspected:

| Native `ITargetable` class(es) | `IsChampion()` body |
|---|---|
| `Engine.Pawn`, `GameFramework.GamePawn`, `GearboxFramework.GearboxPawn`, `WillowGame.WillowPawn`, `WillowGame.WillowPlayerPawn` | always `false` (shared return-zero stub) |
| `Engine.Vehicle`, `Engine.SVehicle`, `WillowGame.WillowVehicleBase`, `WillowGame.WillowWeaponPawn` | always `false` (shared return-zero stub) |
| `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`, `WillowGame.DeployableTurretActor` | if `BalanceDefinitionState.BalanceDefinition == None` -> `false`, else `BalanceDefinition.DoesSpawnChampion()` |
| `WillowGame.WillowVehicle`, `WillowGame.WillowVehicle_WheeledVehicle`, `WillowGame.WillowVehicle_ChopperVehicle`, `WillowGame.WillowVehicle_FlyingVehicle`, `WillowGame.WillowVehicle_Tank` (plus script-only `WillowGame.WillowVehicle_Turret`) | identical function to `WillowAIPawn`: if `BalanceDefinitionState.BalanceDefinition == None` -> `false`, else `BalanceDefinition.DoesSpawnChampion()` |
| `WillowGame.WillowInteractiveObject` and all 12 subclasses (`WillowPropObject`, `WillowInteractiveSwitch`, `WillowElevatorButton`, `WillowVendingMachineBase`, `WillowVendingMachine`, `WillowVendingMachineBlackMarket`, `TravelStation`, `FastTravelStation`, `LevelTravelStation`, `ResurrectTravelStation`, `VehicleSpawnStationPlatform`, `VehicleSpawnStationTerminal`) | always `false` (shared return-zero stub) |
| `WillowGame.WillowProjectile`, `WillowGame.WillowServerSideProjectile` (plus script-only `WillowGame.WillowLocalOnlyProjectile`) | always `false` (shared return-zero stub) |

### 5.3 Complete `BaseBalanceDefinition.DoesSpawnChampion` table (all 9 balance classes)

| Balance class | `DoesSpawnChampion()` body |
|---|---|
| `WillowGame.AIPawnBalanceDefinition` | returns its `Champion` bool |
| `WillowGame.VehicleBalanceDefinition` | returns its `Champion` bool (`UNVERIFIED` fitted layout match) |
| `WillowGame.InteractiveObjectBalanceDefinition` | always `false` (shared return-zero stub) |
| `Engine.BaseBalanceDefinition`, `WillowGame.InventoryBalanceDefinition`, `WillowGame.ItemBalanceDefinition`, `WillowGame.WeaponBalanceDefinition`, `WillowGame.ClassModBalanceDefinition`, `WillowGame.MissionWeaponBalanceDefinition` | base pure-virtual stub: logs `"Pure virtual not implemented (UBaseBalanceDefinition::DoesSpawnChampion)"` and returns `false` |

### 5.4 Proposed `ParityMode::Off` contract updates (`targetable.rs`)

Keep the existing write-free, load-free preflight of `NATIVE_TARGETABLE_RESOLVER.md` section 5, updating only:

1. **Step 4 (`is_champion_off`, by first native class):**
   - Always `false`: `Engine.Pawn`, `GameFramework.GamePawn`, `GearboxFramework.GearboxPawn`, `WillowGame.WillowPawn`,
     `WillowGame.WillowPlayerPawn`, `Engine.Vehicle`, `Engine.SVehicle`, `WillowGame.WillowVehicleBase`,
     `WillowGame.WillowWeaponPawn`, `WillowGame.WillowInteractiveObject` (and all 12 subclasses),
     `WillowGame.WillowProjectile` (and subclasses).
   - Reads `BalanceDefinitionState.BalanceDefinition -> DoesSpawnChampion()`: `WillowGame.WillowAIPawn`,
     `WillowGame.WillowAICranePawn`, `WillowGame.DeployableTurretActor`, `WillowGame.WillowVehicle` (and its vehicle
     subclasses).
   - Keep `IS_CHAMPION` `NotRead` only as a safety guard for any synthetic/unknown native class outside the cooked
     hierarchy.
2. **`DoesSpawnChampion` (by balance's first native class):**
   - `WillowGame.AIPawnBalanceDefinition` or `WillowGame.VehicleBalanceDefinition`: read its `Champion` bool (else
     `BadData`).
   - `WillowGame.InteractiveObjectBalanceDefinition`: `false`.
   - `Engine.BaseBalanceDefinition` and the inventory/item/weapon/class-mod balance subclasses: keep
     `DOES_SPAWN_CHAMPION` `NotRead` or return `false` (Hub ruling requested, R2: native logs a pure-virtual error and
     returns `false`; keeping `BadData` or `false` vs `NotRead` is a small policy choice — recommend returning `false`
     with a debug log or `BadData`, since the base body is now read on all 6 classes).
3. **`storage()` in Off:** return `Ok(None)` (refusing add/remove/set-base as `false`, matching native's shared false
   stub). `Reference` stays unchanged (`NotYet` (`NotPorted`)).

## 6. Gap 5: `NounAttributeValueResolver` open step 3 (`noun.rs`)

`NATIVE_NOUN_ATTRIBUTES.md` section 10.5 step 3 left `WillowGame.WillowMind` and every other subclass of the four
`INounAttributeProvider` base classes as `Provider::Unread`, refusing strategies 1 and 2 and writes to slotted entries.

### 6.1 Complete `INounAttributeProvider` table (every cooked class)

Across all nine cooked script packages, only four base classes carry `VfTable_IINounAttributeProvider` and declare
`NounState`: `WillowGame.WillowPawn`, `WillowGame.WillowPlayerReplicationInfo`, `GearboxFramework.GearboxMind`, and
`WillowGame.WillowWeapon`. Every native subclass in all four hierarchies has now been checked:

| Base hierarchy | All cooked subclasses checked | `NounState` handed over | `ReplicatedNouns` handed over | Count / capacity | Replicated-copy-changed callback |
|---|---|---|---|---|---|
| `WillowGame.WillowPawn` | `WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor` | only when `Role == 3` (`ROLE_Authority`) | always | `NumReplicatedNouns` / 20 | sets `bNetDirty = true` |
| `WillowGame.WillowPlayerReplicationInfo` | `WillowPlayerReplicationInfo` (no subclasses) | only when `Role == 3` | always | `NumReplicatedNouns` / 20 | sets `bNetDirty = true` |
| `GearboxFramework.GearboxMind` | `GearboxMind`, **`WillowGame.WillowMind`** | only when `Role == 3` | none | none / 0 | no-op |
| `WillowGame.WillowWeapon` | `WillowWeapon`, `WillowVehicleWeapon`, `WillowTurretWeapon` (plus script-only `WillowBuzzAxeWeapon`) | always | none | none / 0 | sets `bNetDirty = true` (unreachable: no replicated array) |

`WillowMind` installs the exact same two `INounAttributeProvider` functions as `GearboxMind`. `WillowAICranePawn` and
`DeployableTurretActor` install the exact same two functions as `WillowPawn`. `WillowVehicleWeapon` and
`WillowTurretWeapon` install the exact same two functions as `WillowWeapon`. No other class in the cooked packages
implements `INounAttributeProvider` or declares `NounState`.

### 6.2 `ReplicationStrategy` values above 2

Re-reading the native lookup helper confirms that it tests only `ReplicationStrategy == 0` vs `!= 0` (to select
non-replicated vs replicated storage) and `ReplicationStrategy == 1` (to set `bOnlyRelevantToOwner`). Any byte `> 2`
(such as `3` `NOUNREP_MAX`) behaves like strategy `2` (`NOUNREP_RepToEveryone`). In Off, keeping `NotRead` or turning
`> 2` into `BadData` stays safe because no cooked data uses `> 2`.

### 6.3 Proposed `ParityMode::Off` contract updates (`noun.rs`)

1. Match the four read providers by **class ancestry (`IsA`)** rather than exact class path (or list all cooked
   subclasses explicitly, including `WillowGame.WillowMind`, `WillowGame.WillowAICranePawn`,
   `WillowGame.DeployableTurretActor`, `WillowGame.WillowVehicleWeapon`, `WillowGame.WillowTurretWeapon`,
   `WillowGame.WillowBuzzAxeWeapon`).
2. **Important behavioral note for `WillowMind` on strategy 0:** previously, `WillowMind` fell into `Provider::Unread`,
   which skipped the `Role == 3` check on strategy 0. Once `WillowMind` joins `Provider::Mind`, it requires `Role == 3`
   (`ROLE_Authority`) to hand over `NounState` — matching `GearboxMind` and the native executable. Implementers must
   verify that synthetic tests and combat-world `WillowMind` spawns set `Role = 3` (`ROLE_Authority`) as the real game
   does on standalone/server.
3. Keep `Provider::Unread` (step 3 `NotRead`) only as a fallback for any synthetic/custom class declaring `NounState`
   that does not descend from one of the four read hierarchies. `ParityMode::Reference` stays unchanged.

## 7. Gap 6: `ObjectProperty` and `ReadOnlyObjectProperty` resolvers (`object_property.rs`)

### 7.1 Superclass property lookup and caching

Both `Engine.ObjectPropertyAttributeValueResolver` and its subclass
`Engine.ReadOnlyObjectPropertyAttributeValueResolver` resolve `PropertyName` on `context` through the same lookup:

1. If `context` is `None`, reads return `0.0` and writes return `false`.
2. If `CachedProperty` is non-null and `context`'s class derives from `CachedProperty`'s owning class (walking the
   superclass chain), reuse `CachedProperty`.
3. Otherwise call `FindProperty(context->Class, PropertyName)` and store the result in `CachedProperty` (even when
   null).
4. **Superclass walk proven:** `FindProperty` initializes the engine's property field iterator with superclass inclusion
   enabled (`bIncludeSuper = true`), walking `context`'s own class property list first and then ascending through each
   superclass in inheritance order, returning the first property matching `PropertyName` (index and number). This closes
   `NATIVE_ATTRIBUTES.md` Open item 1 and `object_property.rs`'s real-game question 12 (`UNVERIFIED` in game).

### 7.2 Missing property (`CachedProperty == None`)

When `PropertyName` is not declared anywhere on `context`'s class chain (including when `PropertyName` is `NAME_None`):
- `GetValue`: returns **`0.0`**.
- `GetBaseValue`: returns **`0.0`**.
- `AddModifier`, `RemoveModifier`, `SetBaseValue`: each returns **`false`** (writes nothing).

No error or crash occurs. This closes the `NotYet` (`NotRead`) guard in `object_property.rs` for missing properties.

### 7.3 Plain (non-attribute) property fallback: `ObjectProperty` vs `ReadOnlyObjectProperty`

Both resolvers share one property-reading helper that takes a boolean `bAllowNonAttribute`:

- **`Engine.ObjectPropertyAttributeValueResolver`** calls the helper with **`bAllowNonAttribute = false`**:
  - **Plain (non-attribute) property** (neither the stack-attribute flag bit 31 nor the plain-attribute flag bit 30 is
    set):
    - `GetValue`: returns **`0.0`**.
    - `GetBaseValue`: returns **`0.0`**.
    - `AddModifier`, `RemoveModifier`, `SetBaseValue`: each returns **`false`** (writes nothing).
  - **Attribute property** (stack bit 31 or plain bit 30 set):
    - Only `FloatProperty` (`FloatAttributeProperty`), `IntProperty` (`IntAttributeProperty`), and `ByteProperty`
      (`ByteAttributeProperty`) are numeric. Ints convert as signed integer to float; bytes convert as unsigned byte to
      float. Any other property kind returns `0.0` on read.
    - `GetBaseValue`: for a stack attribute, reads the base companion; for a plain attribute, reads the property itself.
    - `SetBaseValue`: truncates float toward zero for int/byte, writes the base companion (stack) or the property itself
      (plain), recomputes the stack attribute when stacked, marks the property changed, and notifies unless
      `bSuppressNotify`.
    - **Plain-attribute `AddModifier` companion recompute (side finding):** when `AddModifier` modifies a plain
      attribute (bit 30 only, such as a `...BaseValue` companion) in place, native also checks whether that property has
      a paired stack attribute; if so, and that paired stack attribute has a modifier stack, it immediately recomputes
      the paired stack attribute from the updated base and stack and notifies on the paired stack attribute.
    - Fixed-size arrays (`ArrayDim > 1`): native reads or writes element 0 of the fixed-size array.
- **`Engine.ReadOnlyObjectPropertyAttributeValueResolver`** calls the same helper with **`bAllowNonAttribute = true`**:
  - **Plain (non-attribute) property**: reads **`FloatProperty`** (as float), **`IntProperty`** (signed int to float),
    or **`ByteProperty`** (unsigned byte to float) directly, even without attribute flags! Any other property kind
    (such as `BoolProperty`, `ObjectProperty`, `NameProperty`, `StructProperty`) returns **`0.0`**.
  - **Attribute property**: reads its current stored value the same way.
  - **`GetBaseValue`**: forwards to `GetValue` (returns current value, even on a stack attribute).
  - **`AddModifier`, `RemoveModifier`, `SetBaseValue`**: all use the shared refuse-false stub (`false`, write nothing).

### 7.4 Proposed `ParityMode::Off` contract (`object_property.rs`)

1. **`ObjectPropertyAttributeValueResolver`:**
   - Replace the missing-property `NotYet` (`NotRead`) with `Target::Neither` (`value` -> `Ok(0.0)`, `base_value` ->
     `Ok(0.0)`, `storage` -> `Ok(None)`), matching native. Keep the `NotYet` (`NotRead`) guard only if the class
     ancestry ends at an unknown native stand-in class where a superclass property could not be ruled out.
   - Keep `Target::Neither` (`0.0` / `0.0` / `None`) for any plain (non-attribute) property: confirmed by native.
   - Keep full superclass walk (`space.classes.prop(class, property)`): confirmed by native.
   - Do not mutate `CachedProperty` on the resolver in `ow-attr` (keeps reads write-free; observationally identical for
     static class layouts).
   - Keep `BadData` for missing stack companions on `base_value`/`storage` (native logs fatal error "Modifier stack not
     found for attribute" on add/remove and dereferences null on missing base companion).
2. **`ReadOnlyObjectPropertyAttributeValueResolver`** (optional follow-up registration in `value_resolvers/mod.rs`, used
   by `D_Attributes.Weapon.WeaponBodyVariation` in `Startup.upk`):
   - Same superclass property lookup; missing property -> `0.0`; any `Float`/`FloatAttribute`, `Int`/`IntAttribute`, or
     `Byte`/`ByteAttribute` (attribute flags not required) -> its numeric value as `f32`; any other property kind ->
     `0.0`; `base_value` forwards to `value`; `storage` returns `Ok(None)`.

## 8. Synthetic test oracle checklist (for the implementing lane)

All fixtures use invented values built with `package()` / `tag()` (AGENTS.md rule 9):

1. **`EquippedInventoryAttributeContextResolver` (`inventory.rs`):**
   - `WillowEquipAbleItem` source -> returns itself at any `EquipmentLocation` (even `>= 4`? verify order).
   - `WillowPlayerPawn` and `WillowAIPawn` sources with populated `EquippedItems[0..4]` -> returns the matching slot
     for `0..=3`, `None` for an empty slot, `BadData` for `EquipmentLocation >= 4`.
   - `WillowVehicle` / `WillowWeaponPawn` source with a `WillowPlayerPawn` `Driver` -> forwards to
     `Driver.EquippedItems`.
   - Vehicle with `Driver = None`, or non-`IBodyPawn` source (`WillowWeapon`, `WillowPlayerController`, `WillowMind`) ->
     `Ok(None)`.
   - Vehicle driver cycle -> `BadData` (no infinite loop); unloaded vehicle/driver/pawn -> `NotRead` without loading.
2. **`AttributeSlotEffectAttributeValueResolver` (`attribute_slot_effect.rs`):**
   - `WillowWeapon` (`DefinitionData.WeaponTypeDefinition`) and `WillowItem` / `WillowClassMod`
     (`DefinitionData.ItemDefinition`) with `AttributeSlotMaxActivated` in `1..=19`, `0`, and `25` (fallback `19`).
   - First activated slot matching `SlotName` wins; inactive matching slot skipped; slot at index `>= max_slots`
     ignored; `SlotName == NAME_None` -> `0.0`; `Definition == None` -> `0.0`.
   - `SlotProperty == 0` returns `EffectGrade as f32` (including negative grade); `SlotProperty == 1` returns
     `ComputedModifierValue`; `SlotProperty >= 2` matches Hub ruling R1; non-`WillowInventory` context -> `0.0`;
     `base_value == value`; writes return `false` (`storage() == Ok(None)`).
   - Unloaded context or unloaded definition -> `NotRead`, zero loads/writes.
3. **`ResourcePoolStateAttributeValueResolver` (`resource_pool_state.rs`):**
   - `RPS_Depleted (0)`: `CurrentValue = MinValue` with `MinValue < MaxValue` -> `1.0`; within `0.00009` -> `1.0`;
     at `0.0001` or above -> `0.0`; zero-span pool (`MinValue == MaxValue == CurrentValue`) -> `0.0`; `CurrentValue =
     NaN` -> `0.0`.
   - `RPS_Filled (1)`: `bIntegerOnlyUpdates = false` with `MaxValue = 10.7`, `CurrentValue = 10.7` -> `1.0`,
     `CurrentValue = 10.0` -> `0.0`; `bIntegerOnlyUpdates = true` with `MaxValue = 10.7`, `CurrentValue = 10.0` ->
     `1.0`, `CurrentValue = 10.7` -> `0.0`; boundary `0.00009` -> `1.0`, `0.0001` -> `0.0`; `NaN` -> `0.0`.
   - `RPS_Regenerating (2)`: `IsRegenerating = 1` (and `-1` / `2`) -> `1.0`; `IsRegenerating = 0` -> `0.0`.
   - Non-`ResourcePool` context -> `0.0`; `PoolState >= 3` matches Hub ruling R1; `base_value == value`; writes return
     `false`; unloaded pool/definition/resource -> `NotRead` without loading.
4. **`TargetableAttributeValueResolver` (`targetable.rs`):**
   - `WillowVehicle` with `VehicleBalanceDefinition.Champion = true` -> `1.0`, `false` -> `0.0`, `BalanceDefinition =
     None` -> `0.0`.
   - `WillowVehicleBase`, `WillowWeaponPawn`, `WillowInteractiveObject` (and subclass), `WillowProjectile`, `GamePawn`,
     `GearboxPawn` -> `0.0` (no `IS_CHAMPION` `NotRead`).
   - `WillowAICranePawn` and `DeployableTurretActor` with `AIPawnBalanceDefinition` -> reads `Champion`.
   - `InteractiveObjectBalanceDefinition` -> `0.0`; base/inventory balance classes per Hub ruling R2.
   - `storage()` in Off returns `Ok(None)` (add/remove/set-base return `false`); Reference keeps `NotYet` (`NotPorted`).
5. **`NounAttributeValueResolver` (`noun.rs`):**
   - `WillowMind` with `Role = 3` and strategy 0 -> reads/creates/writes `NounState`; with `Role != 3` -> `0.0` /
     `false`.
   - `WillowMind` with strategy 1 or 2 -> `0.0` / `false` (no replicated array, no `Provider::Unread` `NotRead`).
   - `WillowAICranePawn` / `DeployableTurretActor` with `Role = 3` and strategy 1 or 2 -> mirrors into `ReplicatedNouns`
     and sets `bNetDirty`.
   - `WillowVehicleWeapon` / `WillowTurretWeapon` with strategy 0 (any `Role`) -> `NounState`; strategy 1 or 2 ->
     `0.0` / `false`.
6. **`ObjectPropertyAttributeValueResolver` and `ReadOnlyObjectPropertyAttributeValueResolver` (`object_property.rs`):**
   - Missing `PropertyName` on context class chain -> `0.0` (value), `0.0` (base), `None` (storage; writes `false`).
   - Plain non-attribute `FloatProperty`/`IntProperty`/`ByteProperty` on `ObjectPropertyAttributeValueResolver` -> `0.0`
     (value), `0.0` (base), `None` (storage); on `ReadOnlyObjectPropertyAttributeValueResolver` -> stored numeric value
     as `f32` (value and base), `None` (storage).
   - Non-numeric plain property (`BoolProperty`/`ObjectProperty`) on `ReadOnlyObjectPropertyAttributeValueResolver` ->
     `0.0`.
   - Inherited attribute property declared on a superclass -> found and read/modified.

## 9. Live `bl-sdk` confirmation checklist (not run; no session granted)

1. **`EquippedInventory` / `IBodyPawn`:** call `EquippedInventoryAttributeContextResolver.GetAttributeContext` with
   Maya's `WillowPlayerPawn`, an AI pawn with a filled `EquippedItems` slot, a driven `WillowVehicle` /
   `WillowWeaponPawn`, and an equipped `WillowWeapon`; confirm player pawn, AI pawn, and driven vehicle return
   `EquippedItems[loc]` while the weapon returns `None`.
2. **`AttributeSlotEffect`:** on a class mod or grenade mod with activated slots, read
   `D_Attributes.ClassMod.ClassMod_SlotRank_Skill1` and a `ComputedModifierValue` slot attribute; confirm they match
   `AttributeSlots[idx].EffectGrade` and `ComputedModifierValue` and return `0` for an unknown or unactivated slot name.
3. **`ResourcePoolState`:** read `D_Attributes.AmmoResource_Repeater_Pistol.Ammo_Repeater_Pistol_IsFilled` when pistol
   ammo equals `floor(MaxValue)` vs `MaxValue - 1`, and call `IsResourcePoolInState` on Maya's shield pool when full,
   depleted (`0`), regenerating (`IsRegenerating != 0`), and at `MaxValue == 0`.
4. **`Targetable`:** read `D_Attributes.Targetable.Targetable_Is_Champion` on a champion AI pawn, a vehicle with a
   champion vs non-champion `VehicleBalanceDefinition`, a vending machine (`WillowInteractiveObject`), and a projectile;
   confirm `AddAttributeModifier` / `SetAttributeBaseValue` return `false`.
5. **`Noun`:** verify `WillowMind.NounState` with strategy 0 on `Role == 3` and strategy 2 (no store -> `0`), and
   `WillowWeapon` / `WillowAIPawn` strategy 0 and 2 behavior.
6. **`ObjectProperty` / `ReadOnlyObjectProperty`:** read `D_Attributes.Weapon.WeaponBodyVariation` (which uses
   `ReadOnlyObjectPropertyAttributeValueResolver`) on a weapon and compare against an
   `ObjectPropertyAttributeValueResolver` pointed at a plain non-attribute property and at a nonexistent property name
   (expect `0.0` for both on `ObjectProperty`, and the numeric field value on `ReadOnlyObjectProperty`).

## 10. Open items and Hub rulings (approved 2026-12-04: R1 match native Ok(0.0); R2 match native Ok(false))

- **UNVERIFIED in game:** every rule in this note rests on static Ghidra and cooked-package analysis and stays
  `UNVERIFIED` until confirmed in a maintainer-approved bl-sdk session.
- **Hub ruling R1 (enum out-of-range in `AttributeSlotEffect` and `ResourcePoolState`):** native returns `0.0` for
  `SlotProperty >= 2` and `PoolState >= 3`, while existing stubs in `attribute_slot_effect.rs` and
  `resource_pool_state.rs` return `AttrError::BadData`. Confirm whether Off should match native (`Ok(0.0)`) or keep
  `BadData`.
- **Hub ruling R2 (base `DoesSpawnChampion` pure-virtual stub in `targetable.rs`):** native logs a pure-virtual error
  and returns `false` on `BaseBalanceDefinition` and the 5 inventory/item/weapon/class-mod balance classes. Confirm
  whether Off should return `Ok(false)` (matching native's return value), `BadData`, or retain `DOES_SPAWN_CHAMPION`
  `NotRead`.
- **Open (out of scope for these six resolvers):**
  - What `WillowInventoryManager.ItemActors` uses for `BaseClass == None` (a class in `Engine`, never reached by
    `InventoryAttributeContextResolver`, which passes `WillowItem`).
  - How `ResourcePool.IsRegenerating` is updated each tick (tracked in pool tick logic, outside `ow-attr`).
  - Whether `ow-attr` needs plain-attribute `AddModifier`'s paired stack-attribute recompute (section 7.3) for any
    attribute targeting a `...BaseValue` companion directly.
