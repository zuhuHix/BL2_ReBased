## 2026-12-04: Record ow-attr native resolver gaps (IBodyPawn, SlotEffect, PoolState, Targetable, Noun, ObjectProperty)

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-ATTR-RESOLVER-GAPS` (docs only, clean room). Record:
[NATIVE_ATTR_RESOLVER_GAPS.md](../../verification/NATIVE_ATTR_RESOLVER_GAPS.md). Status: UNVERIFIED in the running game
(static Ghidra 12.1.4 headless and cooked-package analysis only).

## Context

Six resolver modules in `crates/ow-attr/` still carried `NotYet` (`NotRead`) guards for unread native rules relevant to
Maya's weapons, shields, class mods, grenade mods, skills, and Sanctuary combat:

1. `context_resolvers/inventory.rs`: which `IBodyPawn` accessor `EquippedInventoryAttributeContextResolver` calls, and
   how `WillowPawn` / `WillowPlayerPawn` / `WillowAIPawn` (and `WillowVehicleBase`) implement `IBodyPawn`.
2. `value_resolvers/attribute_slot_effect.rs`: exact slot selection and evaluation rules for
   `AttributeSlotEffectAttributeValueResolver` and `IAttributeSlotEffectProvider`.
3. `value_resolvers/resource_pool_state.rs`: exact comparison rules for each `EResourcePoolState` state in
   `ResourcePoolStateAttributeValueResolver` and `ResourcePool.IsResourcePoolInState`.
4. `value_resolvers/targetable.rs`: remaining unread `ITargetable.IsChampion` and
   `BaseBalanceDefinition.DoesSpawnChampion` classes, plus the write virtuals on `TargetableAttributeValueResolver`.
5. `value_resolvers/noun.rs`: open step 3 of `NATIVE_NOUN_ATTRIBUTES.md` section 10.5 (`WillowMind` and every remaining
   subclass of the four `INounAttributeProvider` base classes).
6. `value_resolvers/object_property.rs`: exact fallback for plain (non-attribute) properties, missing properties,
   superclass lookup, and `ReadOnlyObjectPropertyAttributeValueResolver`.

## Decision

Record the clean-room native rules, `ParityMode::Off` preflight contracts, synthetic test oracles, and live `bl-sdk`
confirmation checks in [NATIVE_ATTR_RESOLVER_GAPS.md](../../verification/NATIVE_ATTR_RESOLVER_GAPS.md), with
`ParityMode::Reference` unchanged and zero production code changes in this lane:

1. **`EquippedInventoryAttributeContextResolver` / `IBodyPawn`:** calls `IBodyPawn.GetAWillowPawn()` (not
   `GetAWillowPlayerPawn` or `GetAWillowAIPawn`). `WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`,
   `WillowAICranePawn`, and `DeployableTurretActor` all return self from `GetAWillowPawn()`; `WillowVehicleBase` (and
   subclasses, including `WillowVehicle` and `WillowWeaponPawn`) forwards all three `IBodyPawn` accessors to `Driver`.
   No other cooked class carries a native `IBodyPawn` table.
2. **`AttributeSlotEffectAttributeValueResolver` / `IAttributeSlotEffectProvider`:** casts context to native
   `IAttributeSlotEffectProvider` (only `WillowInventory` and its 14 subclasses); returns `0.0` on cast failure,
   `SlotName == NAME_None`, or `SlotProperty >= 2`. `GetAttributeSlotIndex` calls virtual `GetInventoryDefinition()`
   (`DefinitionData.WeaponTypeDefinition` on `WillowWeapon` subclasses, `DefinitionData.ItemDefinition` on `WillowItem`
   subclasses, pure-virtual `None` on base `WillowInventory`/`Weapon`), computes limit from `AttributeSlotMaxActivated`
   (`1..=19` else `19`; `0` if definition is `None`), and selects the first activated slot in `0..limit` matching
   `SlotName` to return `EffectGrade` (as float) or stored `ComputedModifierValue`. Writes return `false`.
3. **`ResourcePoolStateAttributeValueResolver` / `ResourcePool.IsResourcePoolInState`:** identical across
   `ResourcePool` and all four subclasses (`Health`, `Shield`, `Ammo`, `Experience`). Computes `effective_max` by
   truncating `MaxValue` toward zero when `Definition.Resource.bIntegerOnlyUpdates` is set. Uses double-precision
   tolerance `0.0001`: `RPS_Depleted` (0) checks `double(abs(CurrentValue - MinValue)) < 0.0001` and
   `CurrentValue < MaxValue` (raw `MaxValue`); `RPS_Filled` (1) checks `double(abs(CurrentValue - effective_max)) <
   0.0001`; `RPS_Regenerating` (2) checks `IsRegenerating != 0`; values `>= 3` return false. Writes return `false`.
4. **`TargetableAttributeValueResolver`:** `ETargetableValue` has only `0` (`TARGETABLE_IsChampion`) and `1`
   (`TARGETABLE_MAX`). Add/remove/set-base all return `false` (`storage() == Ok(None)` in Off). `ITargetable.IsChampion`
   is always `false` on `Pawn`/`GamePawn`/`GearboxPawn`/`WillowPawn`/`WillowPlayerPawn`,
   `Vehicle`/`SVehicle`/`WillowVehicleBase`/`WillowWeaponPawn`, all `WillowInteractiveObject` classes, and all
   `WillowProjectile` classes; it delegates to `BalanceDefinitionState.BalanceDefinition.DoesSpawnChampion()` on
   `WillowAIPawn`/`WillowAICranePawn`/`DeployableTurretActor` and `WillowVehicle` (and its subclasses).
   `DoesSpawnChampion()` reads `Champion` on `AIPawnBalanceDefinition` and `VehicleBalanceDefinition`, returns `false`
   on `InteractiveObjectBalanceDefinition`, and logs pure-virtual returning `false` on `BaseBalanceDefinition` and the
   five inventory/item/weapon/class-mod balance classes.
5. **`NounAttributeValueResolver` (step 3):** `WillowMind` shares `GearboxMind`'s exact `INounAttributeProvider`
   implementation (`NounState` on `Role == 3`, no `ReplicatedNouns`, no-op callback); `WillowAICranePawn` and
   `DeployableTurretActor` share `WillowPawn`'s; `WillowVehicleWeapon` and `WillowTurretWeapon` share `WillowWeapon`'s.
   No other cooked class implements `INounAttributeProvider` or declares `NounState`.
6. **`ObjectPropertyAttributeValueResolver` & `ReadOnlyObjectPropertyAttributeValueResolver`:** property lookup walks
   superclasses (`bIncludeSuper = true`). Missing properties return `0.0` (value/base) and `false` (writes) on both
   resolvers. Plain (non-attribute) properties return `0.0` / `false` on `ObjectPropertyAttributeValueResolver`, whereas
   `ReadOnlyObjectPropertyAttributeValueResolver` skips the attribute-flag check and reads plain `FloatProperty`,
   `IntProperty`, and `ByteProperty` values as float (with `GetBaseValue` forwarding to `GetValue` and writes returning
   `false`).

## Verification and open items

- **Verified:** nothing in the running game; every rule remains `UNVERIFIED` pending live bl-sdk confirmation
  (`NATIVE_ATTR_RESOLVER_GAPS.md` section 9).
- **Hub rulings (approved 2026-12-04, Off only, `Reference` unchanged, `UNVERIFIED`):**
  - **R1:** match native (`Ok(0.0)`) in Off for out-of-range enum bytes in `AttributeSlotEffect` (`SlotProperty >= 2`)
    and `ResourcePoolState` (`PoolState >= 3`), keeping strict type/`array_dim == 1` checks for corrupt declarations.
  - **R2:** match native (`Ok(false)`) in Off for `BaseBalanceDefinition` and the five inventory/item/weapon/class-mod
    balance classes in `targetable.rs` (the native pure-virtual body is now read, returning `false`).
- **No code changed**, so no runtime test or measured gate baseline moved.
