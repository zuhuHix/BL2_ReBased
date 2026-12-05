## 2026-12-05: Native rules closing all remaining `ow-inventory::definition` gaps

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-INVENTORY-DEFINITION-GAPS`, branch
`docs/native-inventory-definition-gaps`); no runtime code is edited here, and a fresh clean-room lane implements
these rules from [NATIVE_INVENTORY_DEFINITION_GAPS.md](../../verification/NATIVE_INVENTORY_DEFINITION_GAPS.md)
alone. Every rule is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules settling all ten remaining `NotRead` error sites across
`crates/ow-inventory/src/definition.rs` (`origin/main` `36afe7232`), leaving zero `NotRead` stops in that module:

1. **Whole-executable and 9-package class censuses:**
   - Zero UnrealScript overrides exist across all nine cooked script packages for `GetInventoryDefinition`,
     `GetManufacturer`, `ComputeMonetaryValue`, `GetCappedCurrencyAmount`, `GetInventorySpaceRequirement`, or
     `GenerateUniqueID`.
   - `Borderlands2.exe` contains exactly 15 native `Engine.WillowInventory` classes (`Engine.WillowInventory`,
     `Engine.Weapon`, the 4 `WillowWeapon` classes, and the 9 `WillowItem` classes) and 12 native
     `Engine.WillowInventoryDefinition` classes (plus 3 script-only weapon-type subclasses = 15 cooked definition
     classes). Any DLC or synthetic descendant is script-only and inherits its nearest native ancestor's virtual
     implementation.
2. **`Engine.WillowInventory.GetInventoryDefinition` and `GetManufacturer`:**
   - Pure read-only class-hierarchy dispatch by most-specific ancestor: `WillowGame.WillowWeapon` and any
     descendant return `DefinitionData.WeaponTypeDefinition` / `DefinitionData.ManufacturerDefinition`;
     `WillowGame.WillowItem` and any descendant return `DefinitionData.ItemDefinition` /
     `DefinitionData.ManufacturerDefinition`; any other `Engine.WillowInventory` (including
     `Engine.WillowInventory`, `Engine.Weapon`, and any non-weapon/non-item descendant) returns null with no
     diagnostic in Off.
   - Missing or malformed `DefinitionData` / field declarations on a weapon or item subclass are data errors, not
     `NotRead` refusals.
3. **`Engine.WillowInventory.ComputeMonetaryValue` (and companion `GetCappedCurrencyAmount`):**
   - Resolves the inventory definition via `GetInventoryDefinition()` first; a null definition (including
     `Engine.WillowInventory` and `Engine.Weapon`) returns `0` immediately with no hydration or attribute
     evaluation.
   - Validates `Engine.WillowInventoryDefinition` ancestry and scalar `MonetaryValue` / byte `FormOfCurrency`
     class declarations before hydrating an unloaded definition or evaluating `MonetaryValue` with `this` as
     context (attribute-evaluator errors or refusals propagate before currency capping).
   - Truncates single-precision floats toward zero via the x86-32 SSE2 signed 32-bit integer rule, mapping NaN,
     positive or negative infinity, values at or above `2,147,483,648.0`, and values strictly below
     `-2,147,483,648.0` to the indefinite sentinel `-2,147,483,648`.
   - Applies the fixed 13-entry currency cap directly to the raw `FormOfCurrency` unsigned byte without
     inspecting enum entry names (`0` caps at `99,999,999`, `1` at `500`, `2` through `12` at `999`; byte `13`
     including `CURRENCY_MAX` and every higher byte returns `0` unconditionally; negative values including
     `-2,147,483,648` are not raised under bytes `0` through `12`).
4. **`Engine.WillowInventory.GetInventorySpaceRequirement` (and companion
   `Engine.WillowInventoryDefinition.GetInventorySpaceRequirement`):**
   - Null definition from `GetInventoryDefinition()` returns `1` immediately (write-free, load-free).
   - Non-null `Engine.WillowInventoryDefinition` dispatches by most-specific ancestor:
     `WillowGame.MissionItemDefinition` (and descendants) returns `0` unconditionally (no hydration);
     `WillowGame.UsableItemDefinition` (and non-`MissionItemDefinition` descendants, including
     `WillowGame.UsableCustomizationItemDefinition`) preflights scalar bool schema, hydrates if unloaded, and
     returns `0` if `bPlayerUseItemOnPickup` or `bAIUseItemOnPickup` is true, else `1` (`bUseCoopRange` is not
     checked); all other `Engine.WillowInventoryDefinition` classes return `1` (no hydration).
   - Records that the cooked base definition class path in `Engine.upk` is `Engine.WillowInventoryDefinition`
     (with `Engine.WillowInventoryDefinition.ECurrencyType`), so synthetic test fixtures in `definition.rs` should
     align to that path.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
