## 2026-12-04: Close the six ow-attr ParityMode::Off native resolver gaps (IBodyPawn, SlotEffect, PoolState, Targetable, Noun, ObjectProperty)

AI-assisted (Antigravity / Gemini 4 Neon). Implementing lane `IMPL-ATTR-RESOLVER-GAPS` (clean room, coded solely from
[NATIVE_ATTR_RESOLVER_GAPS.md](../../verification/NATIVE_ATTR_RESOLVER_GAPS.md) and decision `2026-12-04-38` / PR
#860, with Hub rulings R1 and R2 applied; rebased onto `origin/main` `ef0b55b3e`). **Dependency:** docs PR #860
(`docs/native-attr-resolver-gaps`, decision `2026-12-04-38`) must land so `NATIVE_ATTR_RESOLVER_GAPS.md` exists on
`main`. **Every rule implemented here is UNVERIFIED in the running game** pending live `bl-sdk` confirmation
(`NATIVE_ATTR_RESOLVER_GAPS.md` section 9).

## Context

Six resolver modules in `crates/ow-attr/` carried `NotYet` (`NotRead`) guards for unread native rules needed by Maya's
weapons, shields, class mods, grenade mods, skills, and Sanctuary combat:

1. `crates/ow-attr/src/context_resolvers/inventory.rs` (`EquippedInventoryAttributeContextResolver` / `IBodyPawn`)
2. `crates/ow-attr/src/value_resolvers/attribute_slot_effect.rs` (`AttributeSlotEffectAttributeValueResolver`)
3. `crates/ow-attr/src/value_resolvers/resource_pool_state.rs` (`ResourcePoolStateAttributeValueResolver`)
4. `crates/ow-attr/src/value_resolvers/targetable.rs` (`TargetableAttributeValueResolver`)
5. `crates/ow-attr/src/value_resolvers/noun.rs` (`NounAttributeValueResolver` step 3)
6. `crates/ow-attr/src/value_resolvers/object_property.rs` and `crates/ow-attr/src/value_resolvers/mod.rs`
   (`ObjectPropertyAttributeValueResolver` and `ReadOnlyObjectPropertyAttributeValueResolver`)

## Decision

Close all six `NotRead` gaps in `ParityMode::Off` while keeping `ParityMode::Reference` byte-for-byte unchanged, using
shared read-only, load-free validation helpers in `crates/ow-attr/src/eval.rs` (`not_resident`, `scalar_field`,
`scalar_struct_field`, and `is_a_complete`):

1. **`EquippedInventoryAttributeContextResolver` (`crates/ow-attr/src/context_resolvers/inventory.rs`):**
   - `None` source returns `Ok(None)`; `WillowGame.WillowEquipAbleItem` subclasses return `Ok(Some(source))` without
     reading `EquipmentLocation`.
   - Native `IBodyPawn` membership is resolved by class ancestry (`WillowGame.WillowPawn` or
     `WillowGame.WillowVehicleBase`), keeping `NotYet { NotRead }` if ancestry runs through an engine-native stand-in.
   - `IBodyPawn.GetAWillowPawn()` returns self on `WillowPawn` subclasses and follows `Vehicle.Driver` on
     `WillowVehicleBase` subclasses (up to 16 hops with cycle detection -> `BadData`; unloaded vehicle or driver ->
     `NotYet { NotRead }` without loading).
   - Reads scalar byte `EquipmentLocation` (`array_dim == 1`; `>= 4` -> `BadData`), then reads `EquippedItems[location]`
     (4-element object array) on the resolved resident `WillowPawn`.
   - `ParityMode::Reference` keeps `EngineQuery::EquippedInventory` unchanged.
2. **`AttributeSlotEffectAttributeValueResolver` (`crates/ow-attr/src/value_resolvers/attribute_slot_effect.rs`):**
   - Write-free and load-free on resolver, context, and inventory definition.
   - Validates scalar `SlotName` (`Name`) and `SlotProperty` (`Byte`). Per Hub ruling R1, `SlotProperty >= 2` returns
     `Ok(0.0)`; `SlotName == NAME_None` returns `Ok(0.0)`.
   - Non-`Engine.WillowInventory` contexts (with complete class ancestry to `Core.Object`) return `Ok(0.0)`; incomplete
     ancestry or unloaded objects return `NotYet { NotRead }`.
   - Resolves `GetInventoryDefinition()` by ancestry (`WillowWeapon` -> `DefinitionData.WeaponTypeDefinition`,
     `WillowItem` -> `DefinitionData.ItemDefinition`, both `UNVERIFIED (fitted)`; bare `Engine.WillowInventory` and
     `Engine.Weapon` -> `Ok(0.0)`; unknown subclasses -> `NotYet { NotRead }`).
   - Computes search limit from `AttributeSlotMaxActivated` (`1..=19`, else `19`), scans `AttributeSlots[0..limit]` in
     ascending order for the first entry matching `SlotName` with `bActivated == true`, and returns `EffectGrade as f32`
     (`0`) or finite `ComputedModifierValue` (`1`). `base_value` forwards to `value`; `storage` returns `Ok(None)`.
   - `ParityMode::Reference` keeps its existing `NotRead` and `BadData` (`SlotProperty >= 2`) behavior unchanged.
3. **`ResourcePoolStateAttributeValueResolver` (`crates/ow-attr/src/value_resolvers/resource_pool_state.rs`):**
   - Write-free and load-free on resolver, context pool, `Definition`, and `Definition.Resource`.
   - Validates scalar `PoolState` (`Byte`). Per Hub ruling R1, `PoolState >= 3` returns `Ok(0.0)`.
   - Non-`Engine.ResourcePool` contexts (with complete ancestry) return `Ok(0.0)`; unloaded pool, `Definition`, or
     `Resource` returns `NotYet { NotRead }`; `None` `Definition` or `Resource` returns `BadData`.
   - Reads `MaxValue`, `MinValue`, `CurrentValue`, `IsRegenerating`, and `Definition.Resource.bIntegerOnlyUpdates`
     (`UNVERIFIED (fitted)`). Truncates `MaxValue` toward zero when `bIntegerOnlyUpdates` is set (preserving `NaN` so
     comparisons remain false). Evaluates `RPS_Depleted` (`0`: `f64::from((CurrentValue - MinValue).abs()) < 0.0001 &&
     CurrentValue < MaxValue`), `RPS_Filled` (`1`: `f64::from((CurrentValue - effective_max).abs()) < 0.0001`), and
     `RPS_Regenerating` (`2`: `IsRegenerating != 0`). `base_value` forwards to `value`; `storage` returns `Ok(None)`.
   - `ParityMode::Reference` keeps its existing `NotRead` and `BadData` (`PoolState >= 3`) behavior unchanged.
4. **`TargetableAttributeValueResolver` (`crates/ow-attr/src/value_resolvers/targetable.rs`):**
   - Covers all 24 cooked `NEVER_CHAMPION` native classes (`Pawn`/`GamePawn`/`GearboxPawn`/`WillowPawn`/
     `WillowPlayerPawn`, `Vehicle`/`SVehicle`/`WillowVehicleBase`/`WillowWeaponPawn`, all 13 `WillowInteractiveObject`
     classes, and `WillowProjectile`/`WillowServerSideProjectile`) and all 8 cooked `BALANCE_CHAMPION` native classes
     (`WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`, and `WillowVehicle` with its 4 native subclasses).
   - Covers all 9 cooked balance classes: `AIPawnBalanceDefinition` and `VehicleBalanceDefinition` (`UNVERIFIED
     (fitted)`) read scalar bool `Champion`; `InteractiveObjectBalanceDefinition`, `Engine.BaseBalanceDefinition`, and
     the 5 inventory/item/weapon/class-mod balance subclasses return `Ok(false)` (Hub ruling R2). Unknown synthetic
     native targetable and balance classes still refuse with `IS_CHAMPION` / `DOES_SPAWN_CHAMPION` `NotRead`.
   - `storage()` returns `Ok(None)` in Off (writes answer `false`); `ParityMode::Reference` keeps `NotYet { NotPorted }`
     and its existing read stand-in unchanged.
   - Because `crates/ow-combat/src/l3_death_tail.rs` delegates `Pawn.IsChampion` to
     `ow_attr::value_resolvers::targetable::is_champion_off`, its unit test
     `l3_death_tail::tests::is_champion_delegates_to_targetable_rule_and_refuses_unread_vehicle` in
     `crates/ow-combat/src/l3_death_tail_tests.rs` was synced to exercise the now-closed `WillowVehicle` rule.
5. **`NounAttributeValueResolver` (`crates/ow-attr/src/value_resolvers/noun.rs`):**
   - Expands `READ_CLASSES` from 6 to all 12 cooked `INounAttributeProvider` classes across the four hierarchies:
     adding `WillowGame.WillowMind` (`Provider::Mind`, requiring `Role == 3` for `NounState`, no replicated array),
     `WillowGame.WillowAICranePawn` and `WillowGame.DeployableTurretActor` (`Provider::Pawn`), and
     `WillowGame.WillowVehicleWeapon`, `WillowGame.WillowTurretWeapon`, and `WillowGame.WillowBuzzAxeWeapon`
     (`Provider::Weapon`). Synthetic classes outside the 12 cooked classes remain `Provider::Unread`.
   - Hardens scalar `array_dim != 1` checks in `shape` and `set_field`.
   - `ParityMode::Reference` remains unchanged.
6. **`ObjectPropertyAttributeValueResolver` & `ReadOnlyObjectPropertyAttributeValueResolver`
   (`crates/ow-attr/src/value_resolvers/object_property.rs`, `crates/ow-attr/src/value_resolvers/mod.rs`):**
   - In Off, `ObjectPropertyAttributeValueResolver` returns `Target::Neither` (`0.0` / `0.0` / `None`) for missing
     properties once the context's class ancestry is verified complete to `Core.Object` (keeping `NotYet { NotRead }` if
     an engine-native stand-in sits on the ancestry), and checks scalar `PropertyName` (`array_dim == 1`).
     `ParityMode::Reference` keeps `NotYet { NotRead }` for missing properties unchanged.
   - Registers `Engine.ReadOnlyObjectPropertyAttributeValueResolver` for Off only (`ValueResolver::availability`,
     `value`, `base_value`, and `storage` each return the unregistered-class `NotYet { NotRead }` in Reference). In Off,
     it is pure read (write-free and load-free), reads plain or attribute `Float`, `Int`, and `Byte` properties (finite
     floats enforced) across the superclass chain, returns `0.0` for non-numeric or missing properties (on complete
     ancestry), forwards `base_value` to `value`, and returns `Ok(None)` from `storage`.
7. **Pre-Sol hardening (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
   - Merged `origin/main` cleanly for `DefStore::is_skipped_or_inherited` and wired `check_skipped_prop_off` +
     `!layout.is_defined()` guards into `eval.rs` (`scalar_field`, `resident_field`) and every Off semantic property
     read across `inventory.rs` (`EquippedItems`), `attribute_slot_effect.rs` (`AttributeSlots`),
     `resource_pool_state.rs`, `targetable.rs`, `object_property.rs` (`target_off`, `read`, `read_only_off`), and
     `noun.rs` (`shape`).
   - Added a synthetic direct + archetype-inherited skipped-property regression test in `resolver_gaps_tests.rs`.

## Verification and open items

- **Automated synthetic checks:** `cargo build --workspace -j 8`, `cargo test --workspace -j 8 --no-fail-fast`,
  `python tests/crate_edges_test.py`, and `python -I -S tools/leak_gate.py --range origin/main..HEAD` (exact counts
  recorded in the PR description).
- **Visual and runtime/in-game checks:** none run in this lane (no installed `--slice-gate` run and no live `bl-sdk`
  session). Every closed rule remains `UNVERIFIED` in the running game; fitted field layouts remain
  `UNVERIFIED (fitted)`.
