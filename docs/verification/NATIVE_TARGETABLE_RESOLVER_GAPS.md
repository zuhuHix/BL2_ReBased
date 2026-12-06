# `TargetableAttributeValueResolver` remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-TARGETABLE-RESOLVER-GAPS`, decision `2026-12-05-61`. The native rules were read from the game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock) alongside whole-executable virtual-table censuses across all nine cooked script packages (`Core`, `Engine`, `GameFramework`, `GFxUI`, `IpDrv`, `OnlineSubsystemSteamworks`, `AkAudio`, `GearboxFramework`, `WillowGame`), and property layouts were verified against the installed packages (`ow-package` and `tools/ghidra/class_layout.py`). Everything here is written in our own words: no decompiler output, pseudo-code, addresses, offsets, bit positions, vtable indices, or listing structure is reproduced here, and all raw outputs remain under ignored `local/analysis/`. **Every behavioral rule below is UNVERIFIED in the running game** until confirmed by the live `bl-sdk` session in section 6.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules in `crates/ow-attr/src/value_resolvers/targetable.rs` from this note alone, together with the base get rule and section 5.1 chain-load rule in [NATIVE_TARGETABLE_RESOLVER.md](NATIVE_TARGETABLE_RESOLVER.md). This note **supersedes** the older open-gap `NotRead` rules and test items in [NATIVE_TARGETABLE_RESOLVER.md](NATIVE_TARGETABLE_RESOLVER.md) (section 6 items 5–6 and Open questions item 2).

**What this note closes.** All 10 existing `NotRead` stops in `crates/ow-attr/src/value_resolvers/targetable.rs` on `origin/main` (`36afe7232`) are retired or reclassified to `NotPorted`. After these rules and port-boundary reclassifications land, the only remaining `NotRead` refusals in `targetable.rs` are decode-skipped property guards (`DefStore::is_skipped_or_inherited` on `ValueToResolve`, `BalanceDefinitionState`, and `Champion`, which refuse write-free so skipped decode tags are never misread as valid `0` / `false` / absent values); all other `NotYet` refusals are typed `NotPorted` port-architecture boundaries (unloaded or slotless definition handles under load-free reads, incomplete or capped class-table hierarchies, and `ParityMode::Reference` C++ stand-in limits). This also automatically resolves `WillowGame.WillowVehicle.IsChampion` in `crates/ow-combat/src/l3_death_tail.rs`, which already delegates to `is_champion_off`.

## Summary

| Area / native | Native rule (own words) | What it retires in `targetable.rs` | Confidence | Status |
|---|---|---|---|---|
| `ITargetable.IsChampion()` across all 37 cooked `ITargetable` classes | Only 3 roots carry a native `ITargetable` table (`Engine.Pawn`, `WillowGame.WillowInteractiveObject`, `WillowGame.WillowProjectile`, 37 classes total). All 13 `WillowInteractiveObject` classes, all 3 `WillowProjectile` classes, and 12 of 21 `Pawn` classes (including `WillowWeaponPawn`) unconditionally return `false`. Both `WillowGame.WillowAIPawn` (3 classes) and `WillowGame.WillowVehicle` (6 classes) share one native body that reads `Pawn.BalanceDefinitionState.BalanceDefinition` and calls `DoesSpawnChampion()` (returning `false` when absent) | Retires `IS_CHAMPION` `NotRead` (`targetable.rs:195`) and the `first_native` allowlist | high | UNVERIFIED |
| `BaseBalanceDefinition.DoesSpawnChampion()` across all 9 cooked balance classes | `WillowGame.AIPawnBalanceDefinition` and `WillowGame.VehicleBalanceDefinition` each return their scalar boolean `Champion` property. `WillowGame.InteractiveObjectBalanceDefinition` silently returns `false`. The remaining 6 classes (`BaseBalanceDefinition`, `InventoryBalanceDefinition`, `ItemBalanceDefinition`, `ClassModBalanceDefinition`, `WeaponBalanceDefinition`, `MissionWeaponBalanceDefinition`) share the base body, which natively logs a pure-virtual warning and returns `false`; `ParityMode::Off` deliberately omits the warning and returns `false` silently | Retires `DOES_SPAWN_CHAMPION` `NotRead` (`targetable.rs:212`) | high | UNVERIFIED |
| `TargetableAttributeValueResolver` writes (add, remove, set-base) | All three write virtual slots share one unconditional read-only stub that returns `false` and changes nothing (zero writes, zero loads, zero random draws) | Retires Off `storage` `NotRead` (`targetable.rs:243`, `337`); `Targetable::storage` returns `None` (no storage) in Off, keeping `NotPorted` in Reference | high | UNVERIFIED |
| Residency, incomplete class-table chains, and `ParityMode::Reference` boundaries | Native evaluation reads resident in-memory objects over complete class chains with zero loads; the C++ Reference stand-in covers only `Targetable_Is_Champion` | Reclassifies the remaining 7 `NotRead` sites (`targetable.rs:124`, `139`, `184`, `207`, `226`, `275`, `290`) to `NotPorted` | high | UNVERIFIED |

## 1. Whole-executable and cooked-package censuses

### 1.1 All native `Engine.ITargetable` classes (37 classes, 100 percent resolved)

Across all nine installed cooked script packages, only three classes declare a native `ITargetable` interface table: `Engine.Pawn` (21 classes in its subtree), `WillowGame.WillowInteractiveObject` (13 classes), and `WillowGame.WillowProjectile` (3 classes). Every native `ITargetable` virtual table across all 37 classes was inspected for its `IsChampion()` slot, revealing **exactly two** implementations in the entire executable:

- **Unconditional `false` (28 classes):**
  - **All 13 `WillowGame.WillowInteractiveObject` classes:** `WillowInteractiveObject`, `TravelStation`, `FastTravelStation`, `LevelTravelStation`, `ResurrectTravelStation`, `VehicleSpawnStationPlatform`, `VehicleSpawnStationTerminal`, `WillowElevatorButton`, `WillowInteractiveSwitch`, `WillowPropObject`, `WillowVendingMachineBase`, `WillowVendingMachine`, and `WillowVendingMachineBlackMarket`.
  - **All 3 `WillowGame.WillowProjectile` classes:** `WillowProjectile`, `WillowServerSideProjectile`, and script-only `WillowLocalOnlyProjectile`.
  - **12 of 21 `Engine.Pawn` classes:** `Engine.Pawn`, `Engine.MatineePawn`, `Engine.Scout`, `Engine.Vehicle`, `Engine.SVehicle`, `GameFramework.GamePawn`, `GearboxFramework.GearboxPawn`, `WillowGame.WillowPawn`, `WillowGame.WillowPlayerPawn`, `WillowGame.WillowScout`, `WillowGame.WillowVehicleBase`, and `WillowGame.WillowWeaponPawn`.
- **Balance-delegating `IsChampion()` (9 classes, sharing one native body):**
  - **`WillowGame.WillowAIPawn` subtree (3 native classes):** `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`, and `WillowGame.DeployableTurretActor`.
  - **`WillowGame.WillowVehicle` subtree (5 native, 1 script-only):** `WillowGame.WillowVehicle`, `WillowGame.WillowVehicle_ChopperVehicle`, `WillowGame.WillowVehicle_FlyingVehicle`, `WillowGame.WillowVehicle_Tank`, `WillowGame.WillowVehicle_WheeledVehicle`, and script-only `WillowGame.WillowVehicle_Turret`.

### 1.2 All `Engine.BaseBalanceDefinition` classes (9 classes, 100 percent resolved)

Across all nine installed cooked script packages, `Engine.BaseBalanceDefinition` has **exactly nine** classes in its entire subtree (note that `WillowGame.GameBalanceDefinition` extends `Engine.GBXDefinition` directly and is not a `BaseBalanceDefinition`). Every class's `DoesSpawnChampion()` virtual slot was inspected:

1. **`WillowGame.AIPawnBalanceDefinition`:** reads and returns its scalar boolean `Champion` property.
2. **`WillowGame.VehicleBalanceDefinition`:** reads and returns its scalar boolean `Champion` property (confirmed declared as a scalar boolean property on `VehicleBalanceDefinition` in the cooked packages).
3. **`WillowGame.InteractiveObjectBalanceDefinition`:** unconditionally returns `false` without logging any warning.
4. **All other 6 classes** (`Engine.BaseBalanceDefinition`, `WillowGame.InventoryBalanceDefinition`, `WillowGame.ItemBalanceDefinition`, `WillowGame.ClassModBalanceDefinition`, `WillowGame.WeaponBalanceDefinition`, `WillowGame.MissionWeaponBalanceDefinition`): share `BaseBalanceDefinition`'s base body, which natively logs a "Pure virtual not implemented" diagnostic warning and returns `false`, writing nothing, loading nothing, and drawing no random numbers (`ParityMode::Off` deliberately omits this warning because `ow-attr` value resolvers carry no log sink; see section 2.1).

## 2. Complete `IsChampion` and `DoesSpawnChampion` rules (UNVERIFIED)

### 2.1 `is_champion_off` behavioral contract

- **Inputs:** a `context` object reference, the class table, and the definition store's residency/skip state.
- **Observable results:**
  - **Non-`ITargetable` classes:** when `context`'s class chain reaches `Core.Object` without encountering `Engine.Pawn`, `WillowGame.WillowInteractiveObject`, or `WillowGame.WillowProjectile`, returns `false`.
  - **Unconditional-`false` `ITargetable` classes:** when `context` derives from one of the three `ITargetable` roots (`Engine.Pawn`, `WillowGame.WillowInteractiveObject`, or `WillowGame.WillowProjectile`) but from neither `WillowGame.WillowAIPawn` nor `WillowGame.WillowVehicle`, returns `false` (covering all 28 unconditional-`false` classes and any script-only descendant).
  - **Balance-delegating `ITargetable` classes (`WillowGame.WillowAIPawn` or `WillowGame.WillowVehicle` and subclasses):** reads `Pawn.BalanceDefinitionState` (declared scalar struct; malformed -> `BadData`) and its scalar object field `BalanceDefinition` (malformed -> `BadData`).
    - When `BalanceDefinition` is absent, returns `false`.
    - When `BalanceDefinition` derives from `WillowGame.AIPawnBalanceDefinition` or `WillowGame.VehicleBalanceDefinition`, returns its scalar boolean `Champion` property (malformed -> `BadData`).
    - When `BalanceDefinition` derives from `Engine.BaseBalanceDefinition` outside those two classes (including `InteractiveObjectBalanceDefinition` and all 6 base/inventory/item/class-mod/weapon balance classes), returns `false`. In `ParityMode::Off`, the resolver **deliberately omits** the native pure-virtual diagnostic warning for the 6 base-body balance classes (`ow-attr` value resolvers carry no log sink), returning `false` silently just like `InteractiveObjectBalanceDefinition`.
    - When `BalanceDefinition`'s class chain reaches `Core.Object` without encountering `Engine.BaseBalanceDefinition`, returns `BadData`.
  - **Port-architecture refusals (`NotPorted` / `NotRead`):**
    - Any unloaded, failed, or slotless `context` (`CONTEXT_NOT_LOADED`) or `BalanceDefinition` (`BALANCE_NOT_LOADED`) refuses with `NotPorted`.
    - Any class-chain check that encounters a missing layout, an import-only class stopping short of `Core.Object`, or a chain exceeding 256 classes before matching refuses with `NotPorted`.
    - Skipped decode tags (`DefStore::is_skipped_or_inherited`, covering direct skips, archetype/CDO inherited taint, and nested struct-field taint on `BalanceDefinitionState` per `crates/ow-defs/src/store.rs:2216`) on read properties (`BalanceDefinitionState`, `Champion`) refuse write-free with `NotRead`. These decode-skip guards are deliberate and remain in `targetable.rs` after the 10 pre-existing `NotRead` sites are retired or reclassified.
- **Side effects and observable ordering constraints:**
  - Pure read: zero heap writes, zero object allocations, zero package loads, zero name-table interns, and zero random draws.
  - Non-`WillowAIPawn` / non-`WillowVehicle` contexts never read `BalanceDefinitionState`; absent `BalanceDefinition` never inspects a balance class.

### 2.2 `TargetableAttributeValueResolver` read and write behavioral contract

- **Inputs:** a `TargetableAttributeValueResolver` object (`resolver`), an optional `context` object, and the active parity mode (`Off` vs `Reference`).
- **Observable results (value and base value in `ParityMode::Off`):**
  - When `resolver` is not resident (unloaded, failed, or slotless), refuses with `NotPorted` (`RESOLVER_NOT_LOADED`).
  - `ValueToResolve` must be a scalar byte (`BadData` if malformed, `NotRead` if `DefStore::is_skipped_or_inherited` reports it skipped/tainted during decode). Any non-skipped value other than `0` (`TARGETABLE_IsChampion`) returns `0.0` without inspecting `context`.
  - For `ValueToResolve == 0`: returns `0.0` when `context` is absent; otherwise delegates to `is_champion_off` and maps `true -> 1.0`, `false -> 0.0`.
  - Base-value queries follow the exact same rule as value queries.
- **Observable results (writes via `ValueResolver::storage`):**
  - Native `TargetableAttributeValueResolver` binds `AddModifier`, `RemoveModifier`, and `SetBaseValue` to one shared read-only no-op returning `false` unconditionally.
  - In `ParityMode::Off`, `Targetable::storage` returns no storage (every write answers `false` and mutates nothing).
  - In `ParityMode::Reference`, `Targetable::storage` keeps its existing `NotPorted` refusal ("the C++ has no write for this class") unchanged.
- **Side effects and observable ordering constraints:**
  - Pure read across value, base-value, and Off write operations: zero writes, zero loads, zero name interns, and zero random draws.
  - `ValueToResolve != 0` short-circuits before inspecting `context` (so an unloaded or non-`ITargetable` context does not fail when resolving another enum value).

## 3. Complete accounting of all 10 closed `NotRead` sites and `ParityMode::Reference`

Every `NotRead` call site in `crates/ow-attr/src/value_resolvers/targetable.rs` on `origin/main` (`36afe7232`) is accounted for:

1. `targetable` missing class layout or chain exceeding 256 classes (`targetable.rs:124`): **reclassified to `NotPorted`** (class-table completeness / walk-cap boundary).
2. `targetable` import-only class stopping short of `Core.Object` (`targetable.rs:139`): **reclassified to `NotPorted`** (lazy class-hydration boundary).
3. `is_champion_off` `CONTEXT_NOT_LOADED` (`targetable.rs:184`): **reclassified to `NotPorted`** (lazy-load residency boundary; native reads resident actors only).
4. `is_champion_off` `IS_CHAMPION` (`targetable.rs:195`): **retired** by the 37-class `ITargetable` census (section 1.1 and section 2.1).
5. `is_champion_off` `BALANCE_NOT_LOADED` (`targetable.rs:207`): **reclassified to `NotPorted`** (lazy-load residency boundary; native reads resident balances only).
6. `is_champion_off` `DOES_SPAWN_CHAMPION` (`targetable.rs:212`): **retired** by the 9-class `BaseBalanceDefinition` census (section 1.2 and section 2.1).
7. `read_off` `RESOLVER_NOT_LOADED` (`targetable.rs:226`): **reclassified to `NotPorted`** (lazy-load residency boundary; native assumes resident subobject per `NATIVE_TARGETABLE_RESOLVER.md` section 5.1).
8. `storage` Off add / remove / set-base (`targetable.rs:243`, `337`): **retired** — returns no storage (`false` no-op, section 2.2).
9. `read` `ParityMode::Reference` detached resolver whose outer does not list it in `ValueResolverChain` (`targetable.rs:275`): **reclassified to `NotPorted`** (C++ Reference stand-in boundary, matching `storage`'s existing `NotPorted` for `Reference` writes).
10. `read` `ParityMode::Reference` attribute other than `Targetable_Is_Champion` (`targetable.rs:290`): **reclassified to `NotPorted`** (C++ Reference stand-in boundary; `Targetable_Is_Champion` still returns `0.0` unchanged in `Reference`).

## 4. Write-free preflight, `after_partial_writes`, and `ParityMode::Reference` invariance

- **Resolver-scoped zero mutations:** `TargetableAttributeValueResolver` itself (`read_off`, `is_champion_off`, and Off `storage`) performs zero heap writes, zero object allocations, zero package loads, zero name-table interns, and zero random draws. Callers outside the resolver — such as `effects::storage_at` (`crates/ow-attr/src/effects.rs:49`, which loads an unloaded resolver before calling `Targetable::storage`) or attribute/chain loads before entering `Targetable` — may still load definitions prior to entering `Targetable`, and caller-side partial-write tracking (`after_partial_writes` in `eval::fold`, `crates/ow-attr/src/eval.rs:844`, when an earlier caller or chain step wrote or loaded before a `NotYet` refusal leaves the fold) is preserved unchanged.
- **`ParityMode::Reference` invariance:** `Reference` mode continues to answer `0.0` for `Targetable_Is_Champion` (keyed by the outer attribute's `ValueResolverChain`) and keeps `NotPorted` for writes; its two out-of-scope stand-in refusals (`targetable.rs:275` and `290`) move from `NotRead` to `NotPorted` for consistency with `storage` (`targetable.rs:332`).

## 5. Synthetic test plan for the implementer

All tests use synthetic classes and objects (no game data):

1. **`ITargetable` `IsChampion` coverage (all 37-class partitions):**
   - `WillowAIPawn` and synthetic subclasses (`WillowAICranePawn`, `DeployableTurretActor`) with `AIPawnBalanceDefinition` (`Champion` true returns `1.0`, false returns `0.0`) or absent `BalanceDefinition` returns `0.0`.
   - `WillowVehicle` and synthetic subclasses (`WillowVehicle_WheeledVehicle`, `WillowVehicle_Turret`) with `VehicleBalanceDefinition` (`Champion` true returns `1.0`, false returns `0.0`) or absent `BalanceDefinition` returns `0.0`.
   - `WillowWeaponPawn`, `WillowVehicleBase`, `WillowInteractiveObject` (and synthetic `WillowVendingMachine`), `WillowProjectile` (and synthetic `WillowServerSideProjectile`), `Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`: all return `0.0` without reading `BalanceDefinitionState`.
2. **`BaseBalanceDefinition` `DoesSpawnChampion` coverage:**
   - `AIPawnBalanceDefinition` and `VehicleBalanceDefinition` with `Champion` true/false (and `BadData` when `Champion` is undeclared or not a scalar bool).
   - `InteractiveObjectBalanceDefinition`, `BaseBalanceDefinition`, `InventoryBalanceDefinition`, `ItemBalanceDefinition`, `ClassModBalanceDefinition`, `WeaponBalanceDefinition`, `MissionWeaponBalanceDefinition`: all return `0.0` (`false`) silently in Off (omitting the native pure-virtual diagnostic warning, with zero heap writes, zero load transitions, and zero RNG draws).
   - Non-`BaseBalanceDefinition` object in `BalanceDefinitionState.BalanceDefinition`: returns `BadData`.
   - Balance with an import-only class stopping short of `Core.Object` (or missing layout / > 256 chain): returns `NotPorted`.
3. **Off writes (`storage`):**
   - In `ParityMode::Off`, with **resident** attribute, resolver, and context fixtures and with
     `TargetableAttributeValueResolver` as the **sole `ValueResolverChain` entry** (so neither caller-side
     `effects::storage_at` pre-loading nor an earlier writable resolver in the same chain can commit a write or load
     before `Targetable::storage` runs), `add_modifier`, `remove_modifier`, and `set_base_value` return `false` (no
     storage) with zero heap writes, zero load transitions, and zero RNG draws.
   - In `ParityMode::Reference`, writes still refuse with `NotPorted`.
4. **Decode-skipped property guards (`DefStore::is_skipped_or_inherited`, `NotRead` vs valid false/absent):**
   - Direct skipped `ValueToResolve` on a resident resolver refuses write-free with `NotRead` (distinct from a valid
     non-zero byte returning `0.0` without inspecting `context` and a valid `0` byte returning `1.0` with a champion
     `context`).
   - Direct skipped `Champion` on a resident `AIPawnBalanceDefinition` or `VehicleBalanceDefinition` refuses write-free with `NotRead` (distinct from a valid `Champion == false` returning `0.0`).
   - Direct skipped, archetype/CDO-inherited tainted, and nested-field-tainted `BalanceDefinitionState` on a resident `WillowAIPawn` or `WillowVehicle` each refuse write-free with `NotRead` (distinct from a clean absent `BalanceDefinition` returning `0.0`).
5. **Residency, class-table, and `Reference` `NotPorted` checks:**
   - Unloaded/slotless `resolver` (`RESOLVER_NOT_LOADED`), `context` (`CONTEXT_NOT_LOADED`), and `balance` (`BALANCE_NOT_LOADED`) each return `NotPorted` with zero loads inside `Targetable` (preserving caller-side `after_partial_writes` if a prior chain step loaded or wrote).
   - Context class with missing layout, import-only chain short of `Core.Object`, or chain past 256 classes each return `NotPorted`.
   - `ParityMode::Reference` still returns `0.0` for `Targetable_Is_Champion`, and refuses detached resolvers and other attribute names with `NotPorted` (all 10 pre-existing `NotRead` sites on `origin/main` retired or reclassified; only decode-skip `NotRead` guards remain).

## 6. Live `bl-sdk` confirmation checks (not yet run)

Every rule in sections 1 and 2 is **UNVERIFIED in the running game**. A dedicated maintainer-approved `bl-sdk` session can confirm them directly without altering saves:

1. **Vehicles:** spawn or inspect a live Runner (`WillowVehicle_WheeledVehicle`) and turret (`WillowWeaponPawn`), call `IsChampion()` and evaluate `D_Attributes.Targetable.Targetable_Is_Champion` on both, and compare against `VehicleBalanceDefinition.Champion` (expecting `WillowWeaponPawn` always `false` and `WillowVehicle` matching its balance's `Champion`).
2. **Interactive objects and projectiles:** call `IsChampion()` on a live vending machine (`WillowVendingMachine`) and an in-flight projectile (`WillowProjectile`), expecting `false` (`0.0`) on both.
3. **Read-only writes:** attempt `SetBaseValue` or `AddModifier` on `D_Attributes.Targetable.Targetable_Is_Champion` against a live pawn and confirm it returns `false` without altering `IsChampion`.
