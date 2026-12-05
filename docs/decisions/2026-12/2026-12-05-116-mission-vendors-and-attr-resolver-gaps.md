## 2026-12-05: Mission interactive, vendor, attribute-resolver, and AI target-iterator gap closures

AI-assisted (Antigravity). Clean-room implementation lane `IMPL-MISSION-VENDORS-AND-ATTR-RESOLVER-GAPS` closing all
remaining literal `NotRead` stops across `ow-mission`, `ow-attr`, and `ow-ai` solely from the published analyst
specification `docs/verification/NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` (PR `#987`, decision
`2026-12-05-113`). **Every binary-derived rule implemented here remains `UNVERIFIED` in the running game.**

### Decision

Implement all 15 closed items (13 primary sites + `ammo_drop_weight.rs:188` and `constraint.rs:100`) in `ParityMode::Off`
while keeping `ParityMode::Reference` unchanged (`0` new `native_shadows()`):

1. **Interactive costs, golden keys, payment, and `IsComponentUsable` (`crates/ow-mission/src/interactive.rs`):**
   - `can_afford` and `CanAffordToUseUsableObject`: query `WillowPlayerController.GetNumGoldenKeysAvailable` (bound in
     `interactive::Pack` in Off only; locally sums signed `(acquired - spent)` across 3-byte `(source, acquired, spent)`
     records from `GoldenKeyProfile`, returning `0` when absent or non-multiple of 3; remotely reads
     `RemoteNumGoldenKeysAvailable`) and compare `cost.amount <= available`.
   - `query_cost`: cover all 5 `IUsable` class trees from the 28-class census (`WillowInteractiveObject` / `WillowAIPawn`
     array fields, `WillowPawn` always free, `InteractionProxy` primary + secondary scalar fields, `WillowTrigger` /
     `WillowVehicle` primary scalar fields, other classes free).
   - `PayForUsedObject`: silently return `Ok(Value::None)` with zero writes when `PlayerReplicationInfo` is absent or not
     a `WillowPlayerReplicationInfo`; otherwise call `GetCurrencyOnHand` then `AddCurrencyOnHand`.
   - `WillowInteractiveObject.IsComponentUsable`: linearly scan `InstanceDataState.Data` (or `InstanceState.Data`)
     component entries by object identity and return `bIsUsable` (primary), `bIsSecondaryUsable` (secondary), or `false`
     otherwise (`false` on `None` component).

2. **Vendors (`crates/ow-mission/src/vendors.rs`, `crates/ow-items/src/roll.rs`):**
   - `generate_inventory`: two-phase Off-mode attachment roll (`(rand() as f32) * (1.0f32 / 32767.0f32) <= prob` when
     `prob > 0.0`), 30-slot shelf cap (`SHELF_SLOTS`) with no deduplication, completed-`MissionItemDefinition` filter,
     overflow tracking, and temporary `FeaturedItemGameStage` / `FeaturedItemAwesomeLevel` override via
     `RollCx::with_balance` (restored immediately).
   - `sell_price` / `sell_price_for_quantity` / `capped_currency_amount`: exact `MonetaryValue` per unit
     (`MonetaryValue * Quantity` with overflow check) and currency cap table (`99_999_999` Credits, `500` Eridium, `999`
     for types `2..=12`, `0` for `> 12`, negative preserved).
   - `reset_countdown` / `client_reset_countdown` / `tick_shop_reset`: subtract `ShopTimerRate * dt`, replicate truncated
     whole seconds every 10 scaled seconds, defer at `0.0` while any player is shopping, and reload
     `MinutesBetweenShopResets * 60.0` when reset fires.

3. **Attribute value resolvers (`crates/ow-attr/`, `crates/ow-vm/src/api.rs`, `crates/ow-combat/src/down.rs`):**
   - `CurrencyAttributeValueResolver`: reclassify Reference-only `refused` from `NotRead` to `NotPorted`; in Off mode,
     add `Storage::Currency` + `AttrWorld::{set_currency_on_hand, check_currency_write}` and bind Off-only
     `WillowPlayerReplicationInfo.SetCurrencyOnHand` in `ow-combat::down` so `AddAttributeModifier` (`MT_Scale`,
     `MT_PreAdd`/`MT_PostAdd`) and `SetAttributeBaseValue` mutate currency on hand directly while
     `RemoveAttributeModifier` is a constant-false no-op (`Refusal::NotWritable`).
   - `RandomAttributeValueResolver`: remove the `span > 512` `NotRead` stop and evaluate real/integer draws in single
     precision (`RECIP_32767`, `RECIP_32768`, `f64::from(lifetime) <= 0.0001`).
   - `RandomAttributeValueResolver`, `AmmoDropWeightAttributeValueResolver`, `ConstraintAttributeValueResolver`: return
     `Ok(None)` from `storage` in Off mode (all three write operations return `false` with no state mutation), keeping
     Reference mode `NotPorted`.

4. **AI prioritization iterators (`crates/ow-ai/src/awareness/iterators.rs`, `awareness.rs`, `awareness/vm.rs`):**
   - Replace the `MaxDistance <= 0.0` and `MaxAICurrentlyTargeting <= 0` / absent `NotRead` stops with the exact ordered
     SSE clamp (`if 0.0 > v { 0.0 } else if 1.0 > v { v } else { 1.0 }`, mapping `0.0 / 0.0` `NaN` to `1.0`), signed
     `count.wrapping_sub(1)` for the current target, default `0` for unset `MaxAICurrentlyTargeting`, and immediate `1.0`
     for targets that are neither `WillowPawn` nor `WillowInteractiveObject` (`Senses::targeted_by_if_countable`).

### Verification

- **Verified:** synthetic unit tests across `ow-attr`, `ow-vm`, `ow-combat`, `ow-ai`, `ow-items`, and `ow-mission`;
  full `cargo build --workspace` (0 warnings) and `cargo test --workspace`; `crate_edges_test.py` (19/19);
  `decisions_index.py`; `leak_gate.py`.
- **UNVERIFIED:** every binary-derived rule above awaits live bl-sdk confirmation in the running game per section 7 of
  `NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md`.
