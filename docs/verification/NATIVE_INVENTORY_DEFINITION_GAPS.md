# Native rules closing all remaining `ow-inventory::definition` gaps (2026-12-05)

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-INVENTORY-DEFINITION-GAPS`, decision
`2026-12-05-53`). Sources consulted in repository order: existing verification notes
([NATIVE_LOOT_SPAWN.md](NATIVE_LOOT_SPAWN.md), [NATIVE_INVENTORY_VALUE.md](NATIVE_INVENTORY_VALUE.md),
[NATIVE_INVENTORY_DEFINITION.md](NATIVE_INVENTORY_DEFINITION.md), and
[NATIVE_INVENTORY_EQUIP.md](NATIVE_INVENTORY_EQUIP.md)), the nine installed cooked script packages via
`ow-package` (`--exports`, `--names`, `--payload`) and `tools/ghidra/class_layout.py`, and read-only local
inspection of `Borderlands2.exe` with the project's Ghidra tooling (`tools/ghidra/run.ps1 -ReadOnly`, under
`tools/ue_lock.ps1`). Raw outputs stay under ignored `local/analysis/`; this note is written in our own words
with no decompiler output, pseudocode, raw addresses, struct offsets, bit positions, or listing structure.

**Clean room.** This lane edits no runtime code and adds no bindings. A fresh implementer codes the
`ParityMode::Off` updates in `crates/ow-inventory/src/definition.rs` from this note alone.

**Verification status.** No `bl-sdk` real-game session was run. **Every rule in this note is UNVERIFIED in the
running game** until confirmed by the live checks in Section 7.

**Why it matters.** `crates/ow-inventory/src/definition.rs` binds five `Engine.WillowInventory` natives directly
on Maya's weapon, item, drop, and pickup path (`GenerateUniqueID`, `ComputeMonetaryValue`, `GetManufacturer`,
`GetInventoryDefinition`, and `GetInventorySpaceRequirement`). On `origin/main` (`36afe7232`), `GenerateUniqueID`
has no `NotRead` stops, while the other four still carry ten distinct `NotRead` error sites across eleven runtime
paths: currency enum shape validation, `CURRENCY_MAX` byte handling, non-finite or out-of-range float truncation
in `ComputeMonetaryValue`, classes without `DefinitionData` or without the expected definition field, unread
`WillowInventory` subclasses (`Engine.Weapon` and any descendant beyond the thirteen allowlisted classes), missing
definition in `GetInventorySpaceRequirement`, unnamed pickup-use flags on `UsableItemDefinition`, and the eleven
unread `WillowInventoryDefinition` subclasses. This note settles all ten sites, leaving zero `NotRead` stops in
`crates/ow-inventory/src/definition.rs`.

## Summary

| Native | Scope settled here | Confidence | Status |
|---|---|---|---|
| `Engine.WillowInventory.GetInventoryDefinition` | Complete class-hierarchy dispatch across all 15 native `WillowInventory` classes (including `Engine.Weapon`) and all script-only or DLC descendants; missing weapon/item `DefinitionData` layout is a schema data error | high | UNVERIFIED |
| `Engine.WillowInventory.GetManufacturer` | Complete class-hierarchy dispatch across all 15 native `WillowInventory` classes (including `Engine.WillowInventory` and `Engine.Weapon`, returning null) and all script-only or DLC descendants | high | UNVERIFIED |
| `Engine.WillowInventory.ComputeMonetaryValue` | Delegates definition lookup to `GetInventoryDefinition` (null yields `0`); raw byte currency cap table (`0` to `99,999,999`, `1` to `500`, `2` through `12` to `999`, `13` including `CURRENCY_MAX` and above to `0`, independent of enum name tables); signed 32-bit float-to-int indefinite sentinel (`-2,147,483,648`) for NaN, infinities, and out-of-range floats | high | UNVERIFIED |
| `Engine.WillowInventory.GetCappedCurrencyAmount` | Companion static currency capper sharing the exact 13-entry byte cap table (`13` and above to `0`, negative amounts unchanged) | high | UNVERIFIED |
| `Engine.WillowInventory.GetInventorySpaceRequirement` | Null definition yields `1`; `MissionItemDefinition` yields `0`; `UsableItemDefinition` (including `UsableCustomizationItemDefinition`) checks `bPlayerUseItemOnPickup` and `bAIUseItemOnPickup` (`0` if either is true, else `1`); all other `Engine.WillowInventoryDefinition` classes yield `1` | high | UNVERIFIED |
| `Engine.WillowInventoryDefinition.GetInventorySpaceRequirement` | Definition-side native sharing the exact same definition-class space rule | high | UNVERIFIED |

## 1. Whole-package and whole-executable class censuses

Across all nine cooked script packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`, `GFxUI.upk`, `IpDrv.upk`,
`OnlineSubsystemSteamworks.upk`, `AkAudio.upk`, `GearboxFramework.upk`, and `WillowGame.upk`), none of
`ComputeMonetaryValue`, `GetManufacturer`, `GetInventoryDefinition`, `GetInventorySpaceRequirement`,
`GetCappedCurrencyAmount`, or `GenerateUniqueID` has any UnrealScript override on any subclass. Each is declared
once natively on `Engine.WillowInventory` (and `GetInventorySpaceRequirement` is also declared once natively on
`Engine.WillowInventoryDefinition`).

Whole-executable inspection of `Borderlands2.exe` accounts for every native class in both hierarchies, with zero
unexamined native classes remaining:

- **All 15 native `Engine.WillowInventory` classes (exact count in the executable: 15):**
  - Base and engine weapon branch (2 classes): `Engine.WillowInventory`, `Engine.Weapon` (extends
    `Engine.WillowInventory`).
  - Willow weapon branch (4 classes): `WillowGame.WillowWeapon` (extends `Engine.Weapon`),
    `WillowGame.WillowBuzzaxeWeapon`, `WillowGame.WillowTurretWeapon`, `WillowGame.WillowVehicleWeapon`.
  - Willow item branch (9 classes): `WillowGame.WillowItem` (extends `Engine.WillowInventory`),
    `WillowGame.WillowEquipAbleItem`, `WillowGame.WillowArtifact`, `WillowGame.WillowClassMod`,
    `WillowGame.WillowGrenadeMod`, `WillowGame.WillowShield`, `WillowGame.WillowUsableItem`,
    `WillowGame.WillowMissionItem`, `WillowGame.WillowUsableCustomizationItem`.
- **All 15 cooked `Engine.WillowInventoryDefinition` classes (12 native classes in the executable plus 3
  script-only weapon-type subclasses):**
  - Base class (1 native): `Engine.WillowInventoryDefinition` (note the `Engine.` package path; see Section 5).
  - Weapon definition branch (1 native + 3 script-only): `WillowGame.WeaponTypeDefinition` (native), plus
    script-only subclasses `WillowGame.BuzzaxeWeaponTypeDefinition`, `WillowGame.TurretWeaponTypeDefinition`, and
    `WillowGame.VehicleWeaponTypeDefinition`.
  - Item definition branch (10 native): `WillowGame.ItemDefinition`, `WillowGame.EquipableItemDefinition`,
    `WillowGame.ArtifactDefinition`, `WillowGame.ClassModDefinition`, `WillowGame.CrossDLCClassModDefinition`,
    `WillowGame.GrenadeModDefinition`, `WillowGame.ShieldDefinition`, `WillowGame.UsableItemDefinition` (extends
    `ItemDefinition`), `WillowGame.UsableCustomizationItemDefinition` (extends `UsableItemDefinition`), and
    `WillowGame.MissionItemDefinition` (extends `UsableItemDefinition`).

Because `Borderlands2.exe` is the sole native binary for the base game and all DLC packages, any additional DLC
or synthetic subclass of `WillowInventory` or `WillowInventoryDefinition` is script-only in Unreal Engine 3 and
inherits its nearest native ancestor's C++ virtual implementation. Dispatching by most-specific native ancestor is
therefore complete for both base-game and DLC classes, closing the class-allowlist gaps previously left as
`NotRead`.

## 2. `GetInventoryDefinition` and `GetManufacturer`

Both `Engine.WillowInventory.GetInventoryDefinition()` and `Engine.WillowInventory.GetManufacturer()` are pure
read-only native queries: they write no properties, hydrate no unloaded definitions, and draw no random numbers.
Neither checks the runtime type of the stored reference; both return the stored object reference verbatim,
including a null reference when unset.

### Class-hierarchy dispatch

Every receiver must be a live instance of `Engine.WillowInventory` (or a subclass thereof); a missing receiver or
an object outside `Engine.WillowInventory` is a data error. Within `Engine.WillowInventory`, the two natives
partition all receivers identically by most-specific ancestor:

| Receiver class ancestry | `GetInventoryDefinition()` | `GetManufacturer()` | Real-game logging |
|---|---|---|---|
| `WillowGame.WillowWeapon` or any descendant (all 4 weapon classes plus any script-only/DLC descendant) | `DefinitionData.WeaponTypeDefinition`, as stored | `DefinitionData.ManufacturerDefinition`, as stored | none |
| `WillowGame.WillowItem` or any descendant (all 9 item classes plus any script-only/DLC descendant) | `DefinitionData.ItemDefinition`, as stored | `DefinitionData.ManufacturerDefinition`, as stored | none |
| Any other `Engine.WillowInventory` (including `Engine.WillowInventory`, `Engine.Weapon`, and any non-weapon/non-item descendant) | null object reference | null object reference | logs a pure-virtual not-implemented message; Off emits no diagnostic |

### Preflight and schema handling

On the `WillowWeapon` and `WillowItem` branches, `DefinitionData` is always declared on the native class as a
scalar struct (`WeaponDefinitionData` or `ItemDefinitionData`) carrying scalar object-reference fields for the
definition (`WeaponTypeDefinition` or `ItemDefinition`) and manufacturer (`ManufacturerDefinition`). If a
synthetic or corrupted class table declares a `WillowWeapon` or `WillowItem` subclass without `DefinitionData`,
without the selected struct field, or with a non-scalar/wrong-kind declaration (for example a fixed array,
integer, or interface property), that is a **data error**, not a `NotRead` refusal. This closes the remaining
missing-layout `NotRead` sites in `GetInventoryDefinition` and `GetManufacturer`, as well as the `Engine.Weapon`
and extra-descendant `NotRead` sites in `GetInventoryDefinition` (superseding the temporary `NotRead` guards in
[NATIVE_INVENTORY_DEFINITION.md](NATIVE_INVENTORY_DEFINITION.md) Section 3 steps 4 and 5).

If a minimal synthetic class table omits `WillowGame.WillowWeapon` or `WillowGame.WillowItem`, that branch simply
does not match and valid `Engine.WillowInventory` / `Engine.Weapon` receivers fall through to the base null rule.
If `Engine.WillowInventory` itself is absent from the class table, receiver validation fails with a data error.

## 3. `ComputeMonetaryValue` and `GetCappedCurrencyAmount`

All 15 native `WillowInventory` classes share a single `ComputeMonetaryValue()` implementation. It never reads
`DefinitionData` directly; instead, it obtains the definition through `GetInventoryDefinition()` and delegates
capping to the same 13-entry currency cap rule used by `Engine.WillowInventory.GetCappedCurrencyAmount`.

### `ECurrencyType` in cooked `Engine.upk`

In `Engine.upk`, `Engine.WillowInventoryDefinition.ECurrencyType` defines 14 enumerators in order:
`CURRENCY_Credits` (`0`), `CURRENCY_Eridium` (`1`), `CURRENCY_SeraphCrystals` (`2`), `CURRENCY_Reserved_A` (`3`)
through `CURRENCY_Reserved_J` (`12`), and the sentinel `CURRENCY_MAX` (`13`).

### Behavioral contract for `ComputeMonetaryValue()`

**Definition resolution and schema preflight (write-free, load-free).** The receiver must be a live
`Engine.WillowInventory` object (data error otherwise). `ComputeMonetaryValue()` resolves the inventory's
definition through `GetInventoryDefinition()`. Whenever `GetInventoryDefinition()` returns a null object
reference — covering `Engine.WillowInventory`, `Engine.Weapon`, any non-weapon/non-item inventory subclass, and
any weapon or item whose definition field is unset — `ComputeMonetaryValue()` returns **`0`** immediately with
zero hydration, zero attribute evaluation, and zero writes. This closes the missing-`DefinitionData` and
missing-definition-field `NotRead` sites in `ComputeMonetaryValue`.

When a non-null definition object is returned, it must inherit from `Engine.WillowInventoryDefinition` (data
error otherwise). Before any definition-store hydration or attribute evaluation, the definition's class must
declare `MonetaryValue` as a scalar `AttributeInitializationData` struct property and `FormOfCurrency` as a
scalar byte property (plain byte or byte-attribute; no runtime inspection of enum entry names or entry count is
performed). Any missing or malformed declaration fails with a data error before hydration or evaluation.

**Hydration, evaluation, and truncation.** If the definition object is unloaded in the definition store, it is
hydrated so cooked package defaults are available before reading `MonetaryValue` and `FormOfCurrency`.
`MonetaryValue` is then evaluated as attribute initialization data with the inventory object (`this`) as context.
Any error or unread-resolver refusal raised by the attribute evaluator propagates unchanged, and evaluation
always runs **before** checking `FormOfCurrency` (so an attribute-evaluator refusal surfaces even when
`FormOfCurrency` is `13` or above).

The evaluated single-precision float is converted to a signed 32-bit integer by truncation toward zero under the PC
x86-32 signed 32-bit float-to-int rule: finite values from `-2,147,483,648.0` inclusive up to `2,147,483,648.0`
exclusive (the largest representable single-precision float strictly below `2,147,483,648.0` is `2,147,483,520.0`)
truncate toward zero to the matching signed 32-bit integer; NaN, positive infinity, negative infinity, finite values
at or above `2,147,483,648.0`, and finite values strictly below `-2,147,483,648.0` yield the signed 32-bit integer
indefinite sentinel **`-2,147,483,648`**. This closes the float-truncation `NotRead` site.

**Currency cap table and precedence.** After truncation, the currency byte is read from the current inventory
definition's `FormOfCurrency` scalar byte (defaulting to byte `0`, `CURRENCY_Credits`, if the inventory no longer
has a definition after evaluation). The fixed 13-entry cap rule applies directly to the raw unsigned byte without
checking enum entry names or enum length:

| `FormOfCurrency` raw byte | Cooked `ECurrencyType` enumerator | Cap / result |
|---|---|---|
| `0` | `CURRENCY_Credits` | signed minimum of truncated integer and `99,999,999` |
| `1` | `CURRENCY_Eridium` | signed minimum of truncated integer and `500` |
| `2` through `12` | `CURRENCY_SeraphCrystals`, `CURRENCY_Reserved_A` through `CURRENCY_Reserved_J` | signed minimum of truncated integer and `999` |
| `13` through `255` | `CURRENCY_MAX` (`13`) and all out-of-range bytes | **`0`** unconditionally (even when truncation produced `-2,147,483,648` or a negative integer) |

For bytes `0` through `12`, negative integers — including the indefinite sentinel `-2,147,483,648` from NaN,
infinities, or out-of-range floats — are strictly less than every positive cap and are returned unchanged
(neither raised to `0` nor clamped up to the cap). This closes both the currency-enum-shape `NotRead` site and
the `_MAX`-byte `NotRead` site.

**Companion `Engine.WillowInventory.GetCappedCurrencyAmount(FormOfCurrency, Amount)`:** takes a currency byte and
a signed 32-bit integer amount and returns `0` when the byte is `13` or above, otherwise the signed minimum of
`Amount` and the cap for bytes `0` through `12` (leaving negative amounts unchanged).

**Write-free preflight and partial-write accounting:** standalone `ComputeMonetaryValue()` writes no actor
properties and draws no random numbers; all schema and ancestry checks complete before any definition-store
hydration or attribute evaluation. On an already-resident definition it is completely write-free; on an unloaded
definition its only object-space mutation is idempotent definition-store hydration (matching existing behavior).
When called at the end of `ComputeValueOfParts`, `ComputeValueOfParts` owns its earlier writes to `RarityLevel`
and `MonetaryValueModifierTotal`.

## 4. `GetInventorySpaceRequirement`

`Engine.WillowInventory.GetInventorySpaceRequirement()` first resolves the inventory definition via
`GetInventoryDefinition()`. When `GetInventoryDefinition()` returns a null object reference (including
`Engine.WillowInventory`, `Engine.Weapon`, any non-weapon/non-item subclass, or a weapon/item with an unset
definition field), `GetInventorySpaceRequirement()` immediately returns **`1`** (not `0`, and not a refusal),
with zero hydration, zero heap writes, and zero RNG draws. This closes the missing-definition `NotRead` site.

When `GetInventoryDefinition()` returns a non-null object, that object must inherit from
`Engine.WillowInventoryDefinition` (data error otherwise), and the inventory delegates to the definition's space
rule (the same virtual rule exposed directly by `Engine.WillowInventoryDefinition.GetInventorySpaceRequirement()`).
Whole-executable inspection of all 12 native `WillowInventoryDefinition` classes (plus the 3 script-only weapon
type definitions) shows exactly three behaviors, dispatched by most-specific ancestor:

| Definition class ancestry | Requirement | Properties read | Hydration needed? |
|---|---|---|---|
| `WillowGame.MissionItemDefinition` or any descendant | **`0`** unconditionally | none | no (class header only) |
| `WillowGame.UsableItemDefinition` or any non-`MissionItemDefinition` descendant (includes `WillowGame.UsableItemDefinition`, `WillowGame.UsableCustomizationItemDefinition`, and any script-only/DLC descendant outside `MissionItemDefinition`) | **`0`** if `bPlayerUseItemOnPickup` is true or `bAIUseItemOnPickup` is true; **`1`** if both are false | `bPlayerUseItemOnPickup`, `bAIUseItemOnPickup` (scalar booleans on `UsableItemDefinition`; `bUseCoopRange` is **not** checked) | yes, if the definition is unloaded in the definition store |
| Any other `Engine.WillowInventoryDefinition` (covers `Engine.WillowInventoryDefinition`, `WeaponTypeDefinition`, `BuzzaxeWeaponTypeDefinition`, `TurretWeaponTypeDefinition`, `VehicleWeaponTypeDefinition`, `ItemDefinition`, `EquipableItemDefinition`, `ArtifactDefinition`, `ClassModDefinition`, `CrossDLCClassModDefinition`, `GrenadeModDefinition`, `ShieldDefinition`, and any script-only/DLC descendant outside `UsableItemDefinition`) | **`1`** | none | no (class header only) |

### Key behavioral details and preflight

- **Override precedence:** `WillowGame.MissionItemDefinition` extends `WillowGame.UsableItemDefinition` in
  `WillowGame.upk`, so the `MissionItemDefinition` check must run **before** the `UsableItemDefinition` check;
  a `MissionItemDefinition` always returns `0` even when both `bPlayerUseItemOnPickup` and `bAIUseItemOnPickup`
  are false.
- **Customization items:** `WillowGame.UsableCustomizationItemDefinition` extends
  `WillowGame.UsableItemDefinition` and inherits its space-requirement rule verbatim, so it follows the two-flag
  rule above (returning `0` when either `bPlayerUseItemOnPickup` or `bAIUseItemOnPickup` is true, and `1`
  otherwise).
- **Minimal synthetic class tables:** if `WillowGame.MissionItemDefinition` or `WillowGame.UsableItemDefinition`
  is absent from a minimal synthetic class table, that branch simply does not match; `Engine.WillowInventoryDefinition`
  must be present to validate non-null definitions (data error if absent).
- **Schema preflight before hydration:** on the `UsableItemDefinition` branch (non-`MissionItemDefinition`),
  validate that both `bPlayerUseItemOnPickup` and `bAIUseItemOnPickup` are declared as scalar boolean properties
  on the definition's class **before** hydrating an unloaded definition from the definition store. Missing or
  malformed declarations fail with a data error before any hydration, so no refusal or schema error ever follows
  hydration.
- **Residency / hydration:** on the `UsableItemDefinition` branch, if the definition is unloaded in the definition
  store, hydrate it before reading `bPlayerUseItemOnPickup` and `bAIUseItemOnPickup` so cooked package flag
  defaults are observed rather than unloaded zeroes. On an already-resident `UsableItemDefinition` and on all
  other branches (null definition, `MissionItemDefinition`, and all non-`UsableItemDefinition` definitions), zero
  hydration and zero heap writes occur.

This closes both the `UsableItemDefinition` flag-field `NotRead` site and the unread-definition-class `NotRead`
site (superseding the partial summary in [NATIVE_INVENTORY_EQUIP.md](NATIVE_INVENTORY_EQUIP.md), "Inventory
space").

## 5. Implementation notes for `crates/ow-inventory/src/definition.rs`

- **Zero `NotRead` stops remain in `definition.rs`.** All ten `NotRead` error sites currently in
  `crates/ow-inventory/src/definition.rs` (`origin/main` `36afe7232`) are retired: currency enum shape,
  currency `_MAX` byte, non-finite/out-of-range float truncation, missing `DefinitionData` (both
  `ComputeMonetaryValue` and `GetManufacturer`), `DefinitionData` without definition field, unread inventory class
  in `GetInventoryDefinition`, missing `DefinitionData` or definition field on a weapon/item class, null
  definition in `GetInventorySpaceRequirement`, `UsableItemDefinition` flag field, and unread definition class in
  `GetInventorySpaceRequirement`. The only `NotYet` that can still propagate out of `definition.rs` is an
  attribute-evaluator `NotYet` originating inside `ow-attr` while evaluating `MonetaryValue`.
- **Exact cooked package path for `WillowInventoryDefinition`.** In cooked `Engine.upk`, the base definition class
  path is **`Engine.WillowInventoryDefinition`** (and the currency enum is
  **`Engine.WillowInventoryDefinition.ECurrencyType`**), not `WillowGame.WillowInventoryDefinition`. Update the
  synthetic test fixtures in `crates/ow-inventory/src/definition/` (`tests.rs`, `get_definition_tests.rs`,
  `space_requirement_tests.rs`) from `WillowGame.WillowInventoryDefinition` / `WillowGame.ECurrencyType` to
  `Engine.WillowInventoryDefinition` / `Engine.WillowInventoryDefinition.ECurrencyType` so synthetic worlds match
  the real cooked package layout.
- **Shared helpers and callers.**
  - `inventory_definition_of` is also called by `crates/ow-inventory/src/attach_mesh/pickup_particles.rs` and
    `pickup_rb.rs` (and `pickup_targeting.rs` holds a local copy); moving `inventory_definition_of` to the
    class-hierarchy rule makes those callers total across `Engine.Weapon` and DLC descendants as well.
  - `monetary_value_of` is called by `crates/ow-inventory/src/equip/value.rs` (`ComputeValueOfParts`).
  - `space_requirement_of` will take mutable VM access so it can hydrate an unloaded `UsableItemDefinition` from
    the definition store when needed (and remains write-free on already-loaded objects and on all non-usable
    branches).
  - If `Engine.WillowInventoryDefinition.GetInventorySpaceRequirement` is also bound in `definition::register`,
    it reuses the exact definition-side helper directly.
- **`ParityMode::Reference` stays unbound** for all five (or six) natives, as before.

## 6. Synthetic test plan (for the implementer lane)

All tests use invented objects and numbers (`AGENTS.md` rule 9), with cooked class paths
(`Engine.WillowInventory`, `Engine.Weapon`, `WillowGame.WillowWeapon`, `WillowGame.WillowItem`,
`Engine.WillowInventoryDefinition`, `WillowGame.WeaponTypeDefinition`, `WillowGame.ItemDefinition`,
`WillowGame.EquipableItemDefinition`, `WillowGame.UsableItemDefinition`,
`WillowGame.UsableCustomizationItemDefinition`, `WillowGame.MissionItemDefinition`, plus invented DLC
descendants):

1. **`GetInventoryDefinition` and `GetManufacturer` class-hierarchy coverage:**
   - `Engine.WillowInventory`, `Engine.Weapon`, and an invented non-weapon/non-item subclass of `Engine.Weapon`
     (for example `Test.CustomWeapon` extending `Engine.Weapon`) each return null for both
     `GetInventoryDefinition` and `GetManufacturer`, with zero heap writes, zero RNG draws, and empty log.
   - All weapon and item subclasses — including invented DLC descendants `Test.DlcWeapon` (extending
     `WillowGame.WillowWeapon`) and `Test.DlcItem` (extending `WillowGame.WillowEquipAbleItem`) — return their
     respective `DefinitionData` definition and manufacturer fields verbatim, including null when unset.
   - Non-`Engine.WillowInventory` receiver and a `WillowWeapon`/`WillowItem` class with missing or malformed
     `DefinitionData` / field schema fail with a data error (not `NotRead`).
2. **`ComputeMonetaryValue` totality:**
   - `Engine.WillowInventory`, `Engine.Weapon`, and a weapon/item whose definition field is null each return `0`
     with zero hydration, zero heap writes, and zero RNG draws.
   - Currency caps by raw byte: byte `0` caps at `99,999,999`; byte `1` caps at `500`; bytes `2` and `12` cap at
     `999`; byte `13` (`CURRENCY_MAX`), byte `14`, and byte `255` each return `0`; works identically even when
     `FormOfCurrency` uses a synthetic enum with non-13 entry count or different entry names (or plain byte).
   - Float-to-int edge cases: finite values (`-12.9` truncates to `-12`, `42.9` to `42`, `-2,147,483,648.0` to
     `-2,147,483,648`, `2,147,483,520.0` capped to `99,999,999` under credits); NaN, positive infinity, negative
     infinity, `2,147,483,648.0`, and `-3.0e9` each yield `-2,147,483,648` under bytes `0` through `12` and
     **`0`** under bytes `13` through `255`.
   - Ordering: an unread attribute resolver inside `MonetaryValue` still returns the evaluator's `NotYet` even when
     `FormOfCurrency` is `13` (`CURRENCY_MAX`).
   - Schema preflight: non-`Engine.WillowInventoryDefinition` definition object, missing `MonetaryValue`, or
     missing/non-byte `FormOfCurrency` fail with a data error before hydration or evaluation.
3. **`GetInventorySpaceRequirement` totality:**
   - Null definition (`Engine.WillowInventory`, `Engine.Weapon`, or weapon/item with null definition reference)
     returns `1` with zero hydration and zero heap writes.
   - `MissionItemDefinition` (and an invented subclass) returns `0` even when `bPlayerUseItemOnPickup` and
     `bAIUseItemOnPickup` are both false, with zero hydration and zero heap writes.
   - `UsableItemDefinition`, `UsableCustomizationItemDefinition`, and an invented subclass of
     `UsableItemDefinition` return `0` when `(true, false)`, `(false, true)`, or `(true, true)`, and `1` when
     `(false, false)` — and setting `bUseCoopRange` true with both use-on-pickup flags false still returns `1`.
   - Unloaded `UsableItemDefinition` in the definition store is hydrated so its cooked `bPlayerUseItemOnPickup`
     flag (set to true) yields `0` instead of default `1`; a `UsableItemDefinition` missing either boolean
     property (or declaring it non-bool) fails with a data error before hydration.
   - `Engine.WillowInventoryDefinition`, `WeaponTypeDefinition`, `BuzzaxeWeaponTypeDefinition`,
     `ItemDefinition`, `EquipableItemDefinition`, `ArtifactDefinition`, `ClassModDefinition`,
     `CrossDLCClassModDefinition`, `GrenadeModDefinition`, `ShieldDefinition`, and an invented subclass of
     `EquipableItemDefinition` each return `1` with zero hydration and zero heap writes.
   - A non-`Engine.WillowInventoryDefinition` object stored in `DefinitionData` fails with a data error.
4. **`ParityMode::Reference`:** confirms all natives remain unbound under `Reference`.

## 7. Live checks that would confirm these rules (`bl-sdk`, the RTSE way)

Every rule above is **UNVERIFIED** until confirmed in the running game:

- **Base and `Engine.Weapon` receivers:** construct or locate an `Engine.WillowInventory` and a bare
  `Engine.Weapon` instance (if constructible via `bl-sdk`); call `GetInventoryDefinition()`, `GetManufacturer()`,
  `ComputeMonetaryValue()`, and `GetInventorySpaceRequirement()`. Expect null, null, `0`, and `1` respectively
  (plus the pure-virtual log lines on the first two).
- **Weapon and item subclasses (including DLC):** on a held `WillowWeapon`, a `WillowShield`, a `WillowArtifact`,
  a `WillowClassMod`, a `WillowGrenadeMod`, a `WillowUsableItem`, a `WillowMissionItem`, and a
  `WillowUsableCustomizationItem`, compare `GetInventoryDefinition()` and `GetManufacturer()` with
  `DefinitionData`, and check `GetInventorySpaceRequirement()` against Section 4.
- **Usable item flag matrix:** on a scratch `UsableItemDefinition` (and a `UsableCustomizationItemDefinition`),
  toggle `bPlayerUseItemOnPickup`, `bAIUseItemOnPickup`, and `bUseCoopRange` independently and call
  `GetInventorySpaceRequirement()`, confirming `0` iff either use-on-pickup flag is true and `1` when only
  `bUseCoopRange` is true. On a `MissionItemDefinition` with both use-on-pickup flags false, confirm `0`.
- **Null definition space requirement:** on a scratch weapon or item whose definition field is set to null,
  confirm `GetInventorySpaceRequirement()` returns `1` and `ComputeMonetaryValue()` returns `0`.
- **Currency byte `13` (`CURRENCY_MAX`) and float overflow:** call `GetCappedCurrencyAmount(13, 100)` and
  `GetCappedCurrencyAmount(14, 100)` expecting `0`, and on a scratch definition set `FormOfCurrency` to `13`
  (`CURRENCY_MAX`) and `MonetaryValue` to an out-of-range float (for example `3.0e9`) under byte `0` vs byte `13`,
  confirming `-2,147,483,648` under byte `0` and `0` under byte `13`.
