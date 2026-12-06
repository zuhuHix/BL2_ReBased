# `ow-attr` evaluator (`eval.rs`) remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-ATTR-EVAL-GAPS`, decision `2026-12-05-63`. The native rules were read from the game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock) alongside whole-executable class-hierarchy censuses across all nine cooked script packages (`Core`, `Engine`, `GameFramework`, `GFxUI`, `IpDrv`, `OnlineSubsystemSteamworks`, `AkAudio`, `GearboxFramework`, `WillowGame`), and property layouts were verified against the installed packages (`ow-package` and `tools/ghidra/class_layout.py`). Everything here is written in our own words as behavioral contracts: no decompiler output, pseudo-code, addresses, offsets, bit positions, vtable indices, or listing structure is reproduced here, and all raw outputs remain under ignored `local/analysis/`. **Every behavioral rule below is UNVERIFIED in the running game** until confirmed by the live `bl-sdk` session in section 6.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules in `crates/ow-attr/src/eval.rs` from this note alone, together with the base rules in [NATIVE_ATTRIBUTES.md](NATIVE_ATTRIBUTES.md).

**What this note covers.** All 13 listed `NotRead` stops in `crates/ow-attr/src/eval.rs` on `origin/main` (`36afe7232`). This branch is docs-only: runtime `NotRead` refusals remain on `main` until an implementer PR lands. Once implemented, zero `NotRead` stops remain in `eval.rs`; the only remaining `NotYet` refusals are typed `NotPorted` lazy-loading and unhydrated-stand-in residency guards (plus `LayerAbsent` when a world has no definition store).

## Summary

| Area / native | Behavioral rule (own words) | What it retires in `eval.rs` | Confidence | Status |
|---|---|---|---|---|
| `None` entry in `ValueResolverChain` on read (`GetValue`, `GetBaseValue`, `GetValueFromContext`, `GetBaseValueFromContext`, `GetValues`, `GetBaseValues`) | Every native read walk over `ValueResolverChain` skips null entries, leaving the running value unchanged and continuing to the next entry (a chain of only null entries returns `0.0`) | Retires all 4 read-path `None` `NotRead` sites (`eval.rs:684`, `713`, `891`, `1350`) and keeps `walk_set_base_value` in lockstep with `preflight_set_base_value` | high | UNVERIFIED |
| `Engine.AttributeDefinitionMultiContext.ResolveContexts` and `AttributeMultiContextResolver` subtree (all 2 cooked classes) | Only one multi-context attribute class (`Engine.AttributeDefinitionMultiContext`, extending `AttributeDefinitionBase`, not `AttributeDefinition`) and two multi-context resolver classes exist: base `Engine.AttributeMultiContextResolver` (no-op, appends nothing) and `Engine.WeaponAttributeMultiContextResolver` (resolves `Controller.Pawn` or `Pawn`, then if `Pawn.Weapon` is set appends `Weapon` and, if set, `OffHandWeapon`). If `MultiContextResolver` is absent, `ResolveContexts` returns an empty list without running `ContextResolverChain`; otherwise it runs `ContextResolverChain` first and passes the result to `MultiContextResolver` | Retires `resolve_contexts` and `SetBaseValue` `check_definition` multi-context `NotRead`s (`eval.rs:652`, `1333` when `set` is true) | high | UNVERIFIED |
| `AttributeDefinitionMultiContext` passed to single-value `GetValue` / `GetBaseValue` | `AttributeDefinitionMultiContext` extends `AttributeDefinitionBase`, not `AttributeDefinition`, and has no single-value `GetValue` or `GetBaseValue` method (its read API is multi-value `GetValues` / `GetBaseValues`) | Retires single-value multi-context `NotRead`s (`eval.rs:673`, `701`, `778`, `1333` when `set` is false) as `BadData` | high | UNVERIFIED |
| Unloaded handle, `load_free`, and slotless stand-in residency checks | Native attribute evaluation walks resident in-memory object references and performs zero lazy package loads (`NATIVE_TARGETABLE_RESOLVER.md` section 5.1) | Reclassifies all 4 residency/load-free `NotRead` sites (`eval.rs:211`, `280`, `739`, `1231`) to `NotPorted` | high | UNVERIFIED |

## 1. `None` entries in `ValueResolverChain` on reads (`eval.rs:684`, `713`, `891`, `1350`, UNVERIFIED)

### 1.1 Behavioral contract

- **Inputs:** an `AttributeDefinitionBase`, `AttributeDefinition`, or `AttributeDefinitionMultiContext` with `ValueResolverChain`, evaluated through `GetValue`, `GetBaseValue`, `GetValueFromContext`, `GetBaseValueFromContext`, `GetValues`, or `GetBaseValues`.
- **Observable results:**
  - `ValueResolverChain` is folded left to right starting from `0.0`.
  - Any null (`None`) entry in `ValueResolverChain` is **skipped** without altering the running value (`previous`), and evaluation continues with the remaining entries.
  - An empty chain or a chain containing only null entries yields `0.0`.
- **Side effects and observable ordering constraints:**
  - Note for future `effects.rs` work (outside `eval.rs`'s `NotRead` scope): native `AttributeDefinitionBase.SetAttributeBaseValue` also skips null entries in `ValueResolverChain` rather than returning false at the first null entry; however, `crates/ow-attr/src/effects.rs` (`set_base_in`) currently returns `false` on the first `None` entry. Keep the early break on `None` in `eval.rs` `check_definition` only when `set` is true (keeping `preflight_set_base_value` and `walk_set_base_value` aligned with `effects.rs` `set_base_in`), while skipping `None` entries whenever `set` is false in **both** `preflight_set_base_value` (`checks` true) and `walk_set_base_value` (`checks` false) so preload and preflight always visit the exact same objects in the exact same order.

### 1.2 Off contract

- In `fold_chain` (`eval.rs:891`): skip `None` entries in `ValueResolverChain`, keeping `previous` unchanged and continuing to the next entry.
- In `preflight_read` (`eval.rs:684`) and `preflight_read_resident` (`eval.rs:713`): skip `None` entries in `ValueResolverChain` and continue checking subsequent entries.
- In `check_definition` (`eval.rs:1350`): when `set` is false, skip `None` entries and continue checking/visiting subsequent entries (regardless of `checks`); when `set` is true, break at the first `None` entry to match `effects.rs` `set_base_in`.

## 2. `Engine.AttributeDefinitionMultiContext` and `AttributeMultiContextResolver` (`eval.rs:652`, `673`, `701`, `778`, `1333`, UNVERIFIED)

### 2.1 Complete 9-package class census

Across all nine installed cooked script packages:

- **`AttributeDefinitionBase` subtree (7 classes):**
  - `Engine.AttributeDefinitionBase` (declares `ContextResolverChain`, `ValueResolverChain`, `ResolveContext`, `ResolveContexts`, `GetValueFromContext`, `GetBaseValueFromContext`, `AddAttributeModifier`, `RemoveAttributeModifier`, `SetAttributeBaseValue`)
  - `Engine.AttributeDefinition` (extends `AttributeDefinitionBase`; declares single-value `GetValue` and `GetBaseValue`), with subclasses `Engine.NestedAttributeDefinition`, `WillowGame.DesignerAttributeDefinition`, `WillowGame.InventoryAttributeDefinition`, and `WillowGame.ResourcePoolAttributeDefinition`
  - `Engine.AttributeDefinitionMultiContext` (extends `AttributeDefinitionBase` directly — **not** `AttributeDefinition`; zero subclasses; declares `MultiContextResolver`, `GetValues`, and `GetBaseValues`, and overrides `ResolveContexts`)
- **`AttributeMultiContextResolver` subtree (2 classes total):**
  - `Engine.AttributeMultiContextResolver` (base class, extends `Core.Object`): its `ResolveContexts` hook is an empty no-op that appends zero contexts.
  - `Engine.WeaponAttributeMultiContextResolver` (sole subclass in the game): expands a controller or pawn into its active weapons (section 2.2).

### 2.2 `AttributeDefinitionMultiContext.ResolveContexts` behavioral contract

- **Inputs:** an `Engine.AttributeDefinitionMultiContext` `attr` (`MultiContextResolver`, `ContextResolverChain`) and optional `source` object.
- **Observable results:**
  - **Absent `MultiContextResolver`:** returns an empty list immediately without running `ContextResolverChain`.
  - **Present `MultiContextResolver` (base `Engine.AttributeMultiContextResolver` or any other non-weapon subclass):** runs `ContextResolverChain` on `source` to produce an intermediate single context, then appends nothing and returns an empty list.
  - **Present `Engine.WeaponAttributeMultiContextResolver` (or any subclass):** runs `ContextResolverChain` on `source` to produce `intermediate`:
    - Resolves `pawn`: if `intermediate` derives from `Engine.Controller`, reads base `Engine.Controller.Pawn` (specifically `Pawn`, **not** `MyWillowPawn`); if `intermediate` derives from `Engine.Pawn`, uses `intermediate` itself; otherwise `pawn` is absent.
    - When `pawn` is absent or `Pawn.Weapon` is absent, returns an empty list (without inspecting `Pawn.OffHandWeapon`).
    - When `Pawn.Weapon` is present, returns `[Pawn.Weapon]` if `Pawn.OffHandWeapon` is absent, or `[Pawn.Weapon, Pawn.OffHandWeapon]` if `Pawn.OffHandWeapon` is present.
- **Side effects and observable ordering constraints:**
  - Read-only (except any inner `ContextResolverChain` entry with its own documented contract).
  - `ContextResolverChain` runs **only** when `MultiContextResolver` is non-null, and runs **even** when `MultiContextResolver` is the base `AttributeMultiContextResolver` no-op.
  - `Pawn.OffHandWeapon` is read **only** when `Pawn.Weapon` is present.
- **Off contract (`resolve_contexts` and `check_definition` when `set` is true):**
  - `MultiContextResolver` must be declared as a scalar object property (`BadData` otherwise). When present, load via `load_entry` (`NotPorted` if unloaded inside `load_free`) and verify its class chain up to 256 steps (`BadData` if it reaches `Core.Object` without hitting `Engine.AttributeMultiContextResolver`; `NotPorted` on missing layout, incomplete import chain short of `Core.Object`, or chain past 256 steps).
  - For `WeaponAttributeMultiContextResolver`, classify `intermediate` with the same complete-chain check (`NotPorted` on incomplete/capped chain), require residency of any dereferenced `Controller` or `Pawn` (`NotPorted` if unloaded/slotless without loading), and require `Controller.Pawn`, `Pawn.Weapon`, and `Pawn.OffHandWeapon` to be declared scalar object properties (`BadData` otherwise).
  - In `check_definition` when `set` is true on an `AttributeDefinitionMultiContext`: validate `MultiContextResolver` (`BadData` if undeclared/non-object); if present, visit it with the walk visitor (and validate its `AttributeMultiContextResolver` class chain when `checks` is true) and walk `ContextResolverChain`; if absent, skip `ContextResolverChain`; then walk `ValueResolverChain` (breaking at the first `None` when `set` is true to match `effects.rs` `set_base_in`).

### 2.3 Single-value reads vs. native multi-value `GetValues` / `GetBaseValues`

- **Single-value read APIs (`preflight_read`, `preflight_read_resident`, `value_context`, and `check_definition` with `set` false):** `Engine.AttributeDefinitionMultiContext` does not inherit from `Engine.AttributeDefinition` and exposes no single-value `GetValue` or `GetBaseValue` method. Passing an `AttributeDefinitionMultiContext` to any single-value read entry point is therefore a data/type error (**`AttrError::BadData`**), retiring the four single-value `multi_context_not_read` sites (`eval.rs:673`, `701`, `778`, and `1333` when `set` is false).
- **Native multi-value `GetValues` and `GetBaseValues` (recorded for completeness):**
  - **Inputs:** `AttributeDefinitionMultiContext`, `Source`, optional `OverrideContext`, and output arrays `Values` and `Contexts`.
  - **Observable results:** if `OverrideContext` is set and `ResolveContext(OverrideContext)` (running `ContextResolverChain` on `OverrideContext`) yields a non-null object `O`, `ResolveContexts` receives `O`; otherwise it receives `Source`. For each resolved context in order, evaluates `ValueResolverChain` left to right starting from `0.0` (skipping null entries, using `GetValue` for `GetValues` and `GetBaseValue` for `GetBaseValues`) and appends the float result to `Values` in parallel with `Contexts`.

## 3. Residency, `load_free`, and slotless stand-in reclassifications (`NotPorted`, zero `NotRead` left once implemented)

Native `AttributeDefinitionBase` walks resident in-memory object references and never triggers lazy disk loads (`NATIVE_TARGETABLE_RESOLVER.md` section 5.1). All four remaining `NotRead` sites in `eval.rs` are port lazy-loading / residency boundaries and are reclassified from `NotRead` to **`NotPorted`**:

1. `load_free_refusal` (`eval.rs:211`): unloaded definition handle met inside a `load_free` scope.
2. `slotless_refusal` (`eval.rs:280`): slotless `Origin::Resource` stand-in that `DefStore` leaves unloaded (such as a subobject inside a class default object) when a store is present. (Without a store, `LayerAbsent("ow-defs")` remains unchanged.)
3. `resident` (`eval.rs:739`): unloaded definition handle met in load-free `preflight_read_resident`. (`BadData` for a failed handle remains unchanged.)
4. `refuse_unloaded` (`eval.rs:1231`, `PREFLIGHT_UNLOADED`): unloaded definition handle met in load-free `preflight_set_base_value`.

### Complete accounting of all 13 listed `NotRead` sites in `crates/ow-attr/src/eval.rs`

1. `eval.rs:211` (`load_free_refusal`): **reclassified to `NotPorted`** (section 3).
2. `eval.rs:280` (`slotless_refusal`): **reclassified to `NotPorted`** (section 3).
3. `eval.rs:652` (`resolve_contexts` multi-context): **retired** via section 2.2.
4. `eval.rs:673` (`preflight_read` multi-context): **retired** via `BadData` (section 2.3).
5. `eval.rs:684` (`preflight_read` `None` in `ValueResolverChain`): **retired** — skipped (section 1).
6. `eval.rs:701` (`preflight_read_resident` multi-context): **retired** via `BadData` (section 2.3).
7. `eval.rs:713` (`preflight_read_resident` `None` in `ValueResolverChain`): **retired** — skipped (section 1).
8. `eval.rs:739` (`resident` unloaded handle): **reclassified to `NotPorted`** (section 3).
9. `eval.rs:778` (`value_context` multi-context): **retired** via `BadData` (section 2.3).
10. `eval.rs:891` (`fold_chain` `None` in `ValueResolverChain`): **retired** — skipped (section 1).
11. `eval.rs:1231` (`refuse_unloaded` `PREFLIGHT_UNLOADED`): **reclassified to `NotPorted`** (section 3).
12. `eval.rs:1333` (`check_definition` multi-context): **retired** — supported when `set` is true (section 2.2), `BadData` when `set` is false (section 2.3).
13. `eval.rs:1350` (`check_definition` `None` in `ValueResolverChain` on read): **retired** — skipped when `set` is false in both preflight and preload walks (section 1).

## 4. Write-free preflight, `after_partial_writes`, and `ParityMode::Reference` invariance

- **Write-free reads and preflights:** `resolve_contexts`, `preflight_read`, `preflight_read_resident`, `preflight_set_base_value`, and `fold_chain` (excluding any inner resolver that intentionally creates storage on read) perform zero heap property writes and zero RNG draws. `fold` continues to apply `after_partial_writes` if a later resolver refuses after an earlier resolver in the same evaluation committed writes or loads.
- **`ParityMode::Reference` invariance:** `load_entry` remains Off-only (loading nothing under `Reference`), `fold_chain` keeps the `DesignerAttributeDefinition` `BaseValue` stand-in under `Reference` unchanged, and all existing `Reference` evaluations remain unchanged.

## 5. Synthetic test plan for the implementer

All tests use synthetic classes and objects (no game data):

1. **`None` entries in `ValueResolverChain` on reads:**
   - Chains `[None]`, `[None, R1]`, `[R1, None, R2]`, and `[R1, None]` all succeed in `value_of`, `base_value_of`, `value_from_context`, `base_value_from_context`, `preflight_read`, `preflight_read_resident`, `preflight_set_base_value` (read attribute inside `InitData`), and `walk_set_base_value` (verifying preload reaches `R2` past `None` on a read attribute, while `set` destination still stops at the first `None`).
   - A chain containing only `None` entries evaluates to `0.0`.
2. **`AttributeDefinitionMultiContext.ResolveContexts`:**
   - `MultiContextResolver` absent: returns empty list without running `ContextResolverChain` (even if `ContextResolverChain` contains an unregistered resolver class).
   - `MultiContextResolver` is base `Engine.AttributeMultiContextResolver`: runs `ContextResolverChain`, then returns empty list.
   - `MultiContextResolver` is `Engine.WeaponAttributeMultiContextResolver`:
     - `intermediate` is a `Controller` whose `Pawn` has `Weapon` and `OffHandWeapon`: returns `[Weapon, OffHandWeapon]`.
     - `intermediate` is a `Pawn` with `Weapon` set and `OffHandWeapon` absent: returns `[Weapon]`.
     - `intermediate` is a `Pawn` with `Weapon` absent and `OffHandWeapon` set: returns empty list (`OffHandWeapon` is not appended when `Weapon` is absent).
     - `intermediate` is a `Controller` with `Pawn` absent, or a non-`Controller`/non-`Pawn` object, or `None`: returns empty list.
     - Verify `Controller.Pawn` (not `MyWillowPawn`) is read on a `WillowMind`-like controller.
   - `MultiContextResolver` holding a non-`AttributeMultiContextResolver` object returns `BadData`; unloaded `MultiContextResolver` inside `load_free`, unloaded `intermediate` / `pawn`, or incomplete class chain returns `NotPorted`.
   - `SetBaseValue` and `preflight_set_base_value` / `walk_set_base_value` with an `AttributeDefinitionMultiContext` destination succeed (applying the base value to both weapons when dual-wielding, and preloading/checking `MultiContextResolver`).
3. **Single-value read rejection for `AttributeDefinitionMultiContext`:**
   - `value_of`, `base_value_of`, `preflight_read`, `preflight_read_resident`, and `preflight_set_base_value` (when used as a read `BaseValueAttribute`) on an `AttributeDefinitionMultiContext` each return `BadData` (not `NotRead`).
4. **Residency reclassifications (`NotPorted`):**
   - `load_free_refusal`, `slotless_refusal` (with a store), `preflight_read_resident` (`resident`), and `preflight_set_base_value` (`PREFLIGHT_UNLOADED`) each return **`NotPorted`** with zero loads and zero writes (and `slotless_refusal` without a store still returns `LayerAbsent`).

## 6. Live `bl-sdk` confirmation checks (not yet run)

Every rule in sections 1 and 2 is **UNVERIFIED in the running game**. A dedicated maintainer-approved `bl-sdk` session can confirm them directly without altering saves:

1. **`WeaponAttributeMultiContextResolver`:** on Salvador (or Maya) with a weapon equipped (and while Gunzerking with both `Weapon` and `OffHandWeapon` populated), invoke `ResolveContexts` and `GetValues` on a weapon `AttributeDefinitionMultiContext` using both the `WillowPlayerController` and `WillowPlayerPawn` as source, confirming `[Weapon]` single-wielded and `[Weapon, OffHandWeapon]` dual-wielded.
2. **Empty / `None` `ValueResolverChain` entry:** inspect any attribute definition with a cleared slot in `ValueResolverChain` (or construct a transient runtime test attribute) and call `GetValueFromContext`, confirming null entries are skipped without zeroing prior resolver results.
