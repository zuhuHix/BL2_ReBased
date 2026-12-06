## 2026-12-05: Close all 10 remaining `NotRead` gaps in `ow-inventory::definition` in Off

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-INVENTORY-DEFINITION-GAPS`) from
`docs/verification/NATIVE_INVENTORY_DEFINITION_GAPS.md` (decision `2026-12-05-53`, branch
`docs/native-inventory-definition-gaps` @ `3e44e5540`) alone; no decompiler, executable, or raw `local/analysis/`
output was read. No real-game session was run. **Every implemented rule remains `UNVERIFIED` in the running game.**
`ParityMode::Reference` is unchanged (all seven natives stay unbound).

### Context

On `origin/main` (`36afe7232`), `crates/ow-inventory/src/definition.rs` still carried ten distinct `NotRead` error
sites across `GetInventoryDefinition`, `GetManufacturer`, `ComputeMonetaryValue`, and
`GetInventorySpaceRequirement`: currency enum shape checks, `CURRENCY_MAX` (`13`) byte refusal, NaN/out-of-range
float truncation, missing `DefinitionData` or missing definition fields, exact-class allowlists excluding
`Engine.Weapon` and DLC subclasses, null definition in `GetInventorySpaceRequirement`, unnamed pickup-use flags on
`UsableItemDefinition`, and unread `WillowInventoryDefinition` subclasses.

### Decision

Implement all six `Engine.WillowInventory` / `Engine.WillowInventoryDefinition` contracts from
`NATIVE_INVENTORY_DEFINITION_GAPS.md` in `ParityMode::Off` (keeping `GenerateUniqueID` intact and retiring all ten
behavioral `NotRead` error sites in `crates/ow-inventory/src/definition.rs`, while guarding direct/inherited skipped
decode properties via `DefStore::is_skipped_or_inherited` and undefined receiver/definition class stubs with
`NotYet { NotRead }`, and tracking `vm.class_code_loads()` inside `write_marks`):

- **Class-hierarchy dispatch (`GetInventoryDefinition` and `GetManufacturer`):** validate receiver is a live
  `Engine.WillowInventory` (data error otherwise); dispatch by most-specific native ancestor (`WillowGame.WillowWeapon`
  descendants -> `DefinitionData.WeaponTypeDefinition` / `ManufacturerDefinition`; `WillowGame.WillowItem` descendants
  -> `DefinitionData.ItemDefinition` / `ManufacturerDefinition`; any other `Engine.WillowInventory`, including
  `Engine.WillowInventory`, `Engine.Weapon`, and non-weapon/non-item descendants -> `None` with zero writes, hydration,
  RNG draws, or diagnostics). Missing or malformed `DefinitionData` / field schemas on `WillowWeapon`/`WillowItem`
  fail with a data error (not `NotRead`).
- **`ComputeMonetaryValue` and `GetCappedCurrencyAmount`:**
  - `ComputeMonetaryValue` delegates definition lookup to `GetInventoryDefinition` (`None` -> `0` with zero
    hydration/writes/draws); validates `Engine.WillowInventoryDefinition` ancestry and scalar `MonetaryValue` /
    `FormOfCurrency` schema before hydration or evaluation; hydrates unloaded definitions and marks `EvalCx::note_writes`
    if hydration ran; evaluates `MonetaryValue` before checking `FormOfCurrency`; truncates under the x86-32 SSE2 rule
    (`[-2_147_483_648.0, 2_147_483_648.0)` toward zero, else `i32::MIN`); re-reads the current definition's raw
    `FormOfCurrency` byte (defaulting to `0` if cleared during evaluation) and applies the fixed 13-entry cap table
    (`0` -> `99_999_999`, `1` -> `500`, `2..=12` -> `999`, `13..=255` -> `0` unconditionally, leaving negative values
    unchanged for `0..=12`, independent of enum entry names or count).
  - Binds static native `Engine.WillowInventory.GetCappedCurrencyAmount(FormOfCurrency, Amount)` in Off using the
    exact same 13-entry cap table.
- **`GetInventorySpaceRequirement` (`Engine.WillowInventory` and `Engine.WillowInventoryDefinition`):**
  - Null definition returns `1` with zero hydration/writes/draws.
  - Non-null definitions must inherit from `Engine.WillowInventoryDefinition` (data error otherwise) and dispatch by
    most-specific ancestor: `WillowGame.MissionItemDefinition` (or descendant, checked before `UsableItemDefinition`)
    -> `0` with zero hydration; `WillowGame.UsableItemDefinition` (or non-`MissionItemDefinition` descendant, including
    `WillowGame.UsableCustomizationItemDefinition`) -> preflight scalar bool `bPlayerUseItemOnPickup` and
    `bAIUseItemOnPickup` before hydrating if unloaded, returning `0` iff either is true else `1` (`bUseCoopRange`
    ignored); all other `Engine.WillowInventoryDefinition` classes -> `1` with zero hydration.
  - Also binds `Engine.WillowInventoryDefinition.GetInventorySpaceRequirement` in Off reusing the definition-side rule.
- **Cooked `Engine.upk` paths in synthetic tests:** updated synthetic fixtures in
  `crates/ow-inventory/src/definition/{tests,get_definition_tests,space_requirement_tests}.rs` and
  `crates/ow-inventory/src/equip/value_tests.rs` to use `Engine.WillowInventory`, `Engine.WillowInventoryDefinition`,
  and `Engine.WillowInventoryDefinition.ECurrencyType`.

### Verification

- Automated synthetic tests & gates only (no CTest or `verify_packages.py`, Rust-only `crates/ow-inventory/` change;
  visual validation N/A; no live game session run — **UNVERIFIED** in game):
  - `cargo build --workspace` (0 warnings)
  - `cargo test --workspace` (0 failures, 0 native shadows in `definition::register`)
  - `python tests/crate_edges_test.py` (19/19 OK)
  - `python tools/decisions_index.py --check --baseline origin/main`
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`
  - `git diff --check origin/main...HEAD` and 0 CR bytes verified across all touched files.
